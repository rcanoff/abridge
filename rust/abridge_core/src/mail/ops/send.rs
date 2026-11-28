//! Sending: a composed message or a saved draft goes out over SMTP, then its copy is filed in Sent unless the
//! server already did it. A failure after the server accepted the message never reports the send as failed.

use std::sync::Arc;

use abridge_mail_content::{self as content, Limits};
use abridge_mail_net::MailNetError;
use abridge_mail_net::imap::Flag;
use abridge_mail_store::MailboxRole;

use super::compose::SavedMessage;
use super::locate::location_with_role;
use super::{select_location, session};
use crate::mail::account::MailAccount;
use crate::mail::error::{MailError, MailResult};

/// Where the sent copy went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Filed {
  /// The server filed it in Sent itself.
  ByServer(SavedMessage),
  /// ABridge appended it to Sent.
  Appended(SavedMessage),
  /// The message was sent but filing the copy failed.
  Failed(MailError),
}

/// A successful submission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SendOutcome {
  /// Recipients the server accepted.
  pub(crate) accepted: Vec<String>,
  /// The server's final reply (`250 2.0.0 Ok: queued as …`).
  pub(crate) response: String,
  pub(crate) sent_copy: Filed,
  /// For a sent draft: whether it was removed from Drafts.
  pub(crate) draft_removed: Option<MailResult<()>>,
}
impl MailAccount {
  /// Submits a composed message (`Purpose::Send` bytes) to `recipients`, then files the copy in Sent.
  pub(crate) fn send_message(self: &Arc<Self>, message: &[u8], recipients: &[String]) -> MailResult<SendOutcome> {
    self.require_send()?;
    self.block_on(async {
      let receipt = self
        .transport
        .send(&self.settings, &self.settings.address, recipients, message)
        .await
        .map_err(|error| MailError::net_write(&error))?;
      let sent_copy = self.file_sent(message).await;
      Ok(SendOutcome {
        accepted: receipt.accepted,
        response: receipt.response,
        sent_copy,
        draft_removed: None,
      })
    })
  }

  /// Sends a saved draft exactly as saved (Bcc removed from the headers), files it in Sent, and removes it from
  /// Drafts.
  pub(crate) fn send_draft(self: &Arc<Self>, message_id: i64) -> MailResult<SendOutcome> {
    self.require_send()?;
    let detail = self.message_detail(message_id)?;
    let location = location_with_role(&detail, MailboxRole::Drafts)?.clone();
    let limits = Limits::default();
    self.block_on(async {
      let sendable = {
        let mut guard = self.connected_session().await?;
        let session = session(&mut guard)?;
        select_location(session, &location).await?;
        let raw = session
          .fetch_full(location.uid, limits.max_outgoing_bytes)
          .await
          .map_err(|error| match error {
            MailNetError::MessageNotFound { .. } => MailError::not_on_server(),
            other => MailError::net(&other),
          })?;
        content::prepare_draft_for_sending(&raw, &limits).map_err(|error| MailError::content(&error))?
      };
      let from = sendable
        .from
        .as_ref()
        .map_or(self.settings.address.as_str(), |from| from.address.as_str());
      let receipt = self
        .transport
        .send(&self.settings, from, &sendable.recipients, &sendable.bytes)
        .await
        .map_err(|error| MailError::net_write(&error))?;
      let sent_copy = self.file_sent(&sendable.bytes).await;
      let draft_removed = async {
        let mut guard = self.connected_session().await?;
        let session = session(&mut guard)?;
        select_location(session, &location).await?;
        self.remove_draft(session, location.mailbox_id, location.uid).await
      }
      .await;
      Ok(SendOutcome {
        accepted: receipt.accepted,
        response: receipt.response,
        sent_copy,
        draft_removed: Some(draft_removed),
      })
    })
  }

  async fn file_sent(&self, message: &[u8]) -> Filed {
    if self.is_gmail() {
      return self.gmail_sent_copy(message).await;
    }
    let filed = async {
      let mut guard = self.connected_session().await?;
      let session = session(&mut guard)?;
      let sent = self.role_mailbox(session, MailboxRole::Sent).await?;
      self.file_message(session, &sent, message, &[Flag::Seen], true).await
    }
    .await;
    match filed {
      Ok((saved, true)) => Filed::ByServer(saved),
      Ok((saved, false)) => Filed::Appended(saved),
      Err(error) => {
        tracing::warn!(code = error.code, "message sent but its copy was not filed in Sent");
        Filed::Failed(error)
      }
    }
  }

  /// Gmail files the Sent copy itself: never append one. Waits up to [`GMAIL_SENT_WAIT`] for it to appear (by
  /// Message-ID) so the answer can name it; reports `ByServer` either way.
  async fn gmail_sent_copy(&self, message: &[u8]) -> Filed {
    let limits = Limits::default();
    let message_id = content::parse_headers(message, &limits)
      .ok()
      .and_then(|(headers, _)| headers.message_id);
    let found = async {
      let mut guard = self.connected_session().await?;
      let session = session(&mut guard)?;
      let sent = self.role_mailbox(session, MailboxRole::Sent).await?;
      let unnamed = SavedMessage {
        message_id: None,
        mailbox_path: sent.path.clone(),
        uid: None,
      };
      let Some(message_id) = message_id else {
        return Ok(unnamed);
      };
      let deadline = tokio::time::Instant::now() + GMAIL_SENT_WAIT;
      loop {
        session
          .select(&sent.path, None)
          .await
          .map_err(|error| MailError::net(&error))?;
        let present = !session
          .find_by_message_id(&message_id)
          .await
          .map_err(|error| MailError::net(&error))?
          .is_empty();
        if present {
          return self
            .file_message(session, &sent, message, &[Flag::Seen], true)
            .await
            .map(|(saved, _)| saved);
        }
        if tokio::time::Instant::now() >= deadline {
          return Ok(unnamed);
        }
        tokio::time::sleep(GMAIL_SENT_POLL).await;
      }
    }
    .await;
    match found {
      Ok(saved) => Filed::ByServer(saved),
      Err(error) => {
        tracing::debug!(code = error.code, "Gmail's sent copy could not be looked up");
        Filed::ByServer(SavedMessage {
          message_id: None,
          mailbox_path: String::new(),
          uid: None,
        })
      }
    }
  }
}

/// Longest wait after SMTP acceptance for Gmail's own Sent copy to appear.
pub(crate) const GMAIL_SENT_WAIT: std::time::Duration = std::time::Duration::from_secs(4);
/// Interval between looks for it.
const GMAIL_SENT_POLL: std::time::Duration = std::time::Duration::from_millis(500);
