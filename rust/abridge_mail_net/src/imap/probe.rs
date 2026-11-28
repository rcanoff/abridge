//! A cheap change probe over every mailbox: `LIST ... RETURN (STATUS (...))` (RFC 5819) in one command when the
//! server offers `LIST-STATUS`, otherwise `LIST` plus one `STATUS` per selectable mailbox. Nothing is selected, so
//! the probe can run between other commands without disturbing a selection.

use imap_proto::{MailboxDatum, Response};
use tokio::io::{AsyncRead, AsyncWrite};

use super::conn::MAX_RESPONSE_BYTES;
use super::ops::{mailbox_from_list, status_from, status_items};
use super::role::assign_roles;
use super::session::{ImapSession, Untagged};
use super::types::{Mailbox, MailboxStatus};
use super::utf7;
use crate::error::{MailNetError, Result};

/// Most mailboxes one probe accepts; more is treated as a broken server.
pub const MAX_PROBED_MAILBOXES: usize = 10_000;

/// One mailbox and its counters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbedMailbox {
  /// The mailbox as `list_mailboxes` reports it (role assigned).
  pub mailbox: Mailbox,
  /// Its counters; `None` for a `\Noselect` container or a mailbox that vanished between LIST and STATUS.
  /// `highestmodseq` is present only when the server has CONDSTORE.
  pub status: Option<MailboxStatus>,
}

/// How the probe got its counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeMethod {
  /// One `LIST ... RETURN (STATUS ...)`.
  ListStatus,
  /// `LIST` plus one `STATUS` per mailbox.
  StatusEach,
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send> ImapSession<S> {
  /// Every mailbox with its counters (MESSAGES, UIDNEXT, UIDVALIDITY, UNSEEN, and HIGHESTMODSEQ with
  /// CONDSTORE).
  ///
  /// # Errors
  /// `throttled`, `command_rejected`, `connection_closed`, `command_timeout`, `protocol_error` (more than
  /// [`MAX_PROBED_MAILBOXES`]).
  pub async fn probe_mailboxes(&mut self) -> Result<(Vec<ProbedMailbox>, ProbeMethod)> {
    if self.capabilities.has("LIST-STATUS") {
      Ok((self.probe_list_status().await?, ProbeMethod::ListStatus))
    } else {
      Ok((self.probe_status_each().await?, ProbeMethod::StatusEach))
    }
  }

  async fn probe_list_status(&mut self) -> Result<Vec<ProbedMailbox>> {
    // An extended LIST returns special-use attributes (`\All`, `\Sent`, Gmail's `\Flagged`/`\Important` views)
    // only when asked with RETURN (SPECIAL-USE) (RFC 6154 §5); Gmail leaves them out otherwise.
    let special_use = if self.capabilities.special_use() {
      "SPECIAL-USE "
    } else {
      ""
    };
    let command = format!(
      "LIST \"\" \"*\" RETURN ({special_use}STATUS ({}))",
      status_items(self.capabilities.condstore())
    );
    let mut mailboxes: Vec<Mailbox> = Vec::new();
    let mut statuses: Vec<(String, MailboxStatus)> = Vec::new();
    let mut overflow = false;
    self
      .run(
        &command,
        "LIST",
        self.timeouts.command,
        MAX_RESPONSE_BYTES,
        |untagged| match untagged {
          Untagged::Parsed(Response::MailboxData(MailboxDatum::List(data))) => {
            if mailboxes.len() >= MAX_PROBED_MAILBOXES {
              overflow = true;
            } else {
              mailboxes.push(mailbox_from_list(data));
            }
            true
          }
          Untagged::Parsed(Response::MailboxData(MailboxDatum::Status { mailbox, status })) => {
            if statuses.len() < MAX_PROBED_MAILBOXES {
              let name = utf7::decode(mailbox).unwrap_or_else(|| mailbox.to_string());
              statuses.push((name, status_from(status)));
            }
            true
          }
          _ => false,
        },
      )
      .await?
      .require_ok("LIST")?;
    if overflow {
      return Err(too_many());
    }
    assign_roles(&mut mailboxes);
    Ok(
      mailboxes
        .into_iter()
        .map(|mailbox| {
          let status = if mailbox.selectable {
            statuses
              .iter()
              .find(|(name, _)| *name == mailbox.name)
              .map(|(_, status)| *status)
          } else {
            None
          };
          ProbedMailbox { mailbox, status }
        })
        .collect(),
    )
  }

  async fn probe_status_each(&mut self) -> Result<Vec<ProbedMailbox>> {
    let mailboxes = self.list_mailboxes().await?;
    if mailboxes.len() > MAX_PROBED_MAILBOXES {
      return Err(too_many());
    }
    let mut probed = Vec::with_capacity(mailboxes.len());
    for mailbox in mailboxes {
      let status = if mailbox.selectable {
        match self.status(&mailbox.name).await {
          Ok(status) => Some(status),
          Err(MailNetError::MailboxNotFound { .. }) => None,
          Err(error) => return Err(error),
        }
      } else {
        None
      };
      probed.push(ProbedMailbox { mailbox, status });
    }
    Ok(probed)
  }
}

fn too_many() -> MailNetError {
  MailNetError::protocol(format!("the server listed more than {MAX_PROBED_MAILBOXES} mailboxes"))
}
