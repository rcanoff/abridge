//! Integration-test seam (`test-sync` feature): routes the accounts of one mail data directory to an in-process
//! [`FakeMailServer`] instead of the network, so `tests/` can drive the mail tools through the MCP HTTP surface.
//! Keyed by data directory so tests running in parallel each keep their own fake.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use super::fake::{FakeMailbox, FakeServer, FakeTransport, PASSWORD};
use super::transport::MailTransport;

static ROUTES: LazyLock<Mutex<HashMap<String, Arc<dyn MailTransport>>>> = LazyLock::new(Mutex::default);

/// A fake IMAP server (INBOX, Sent, Archive, Trash, plus mailboxes tests add) and a recording SMTP stand-in.
#[derive(Clone)]
pub struct FakeMailServer {
  server: Arc<FakeServer>,
}

/// One message the fake SMTP stand-in accepted.
#[derive(Debug, Clone)]
pub struct SentMessage {
  pub envelope_from: String,
  pub recipients: Vec<String>,
  pub bytes: Vec<u8>,
}

impl Default for FakeMailServer {
  fn default() -> Self {
    Self::new()
  }
}

impl FakeMailServer {
  /// A server offering CONDSTORE/QRESYNC.
  #[must_use]
  pub fn new() -> Self {
    Self {
      server: FakeServer::new(true),
    }
  }

  /// The only password the fake accepts.
  #[must_use]
  pub fn password() -> &'static str {
    PASSWORD
  }

  /// Adds an empty mailbox with IMAP attributes such as `\Drafts`.
  pub fn add_mailbox(&self, name: &str, attributes: &[&str], uidvalidity: u32) {
    self.server.change(|state| {
      state.mailboxes.push(FakeMailbox {
        name: name.to_owned(),
        attributes: attributes.iter().map(|attribute| (*attribute).to_owned()).collect(),
        uidvalidity,
        uidnext: 1,
        highestmodseq: 1,
        messages: Vec::new(),
        expunged: Vec::new(),
      });
    });
  }

  /// Adds a message (`\n` line ends are fine) with flags such as `\Seen`; returns its UID.
  pub fn add_message(&self, mailbox: &str, raw: &str, flags: &[&str]) -> u32 {
    self.server.add(mailbox, raw, flags)
  }

  /// Adds a message with an explicit BODYSTRUCTURE and encoded part bytes by part path.
  pub fn add_message_with_parts(
    &self,
    mailbox: &str,
    raw: &str,
    flags: &[&str],
    structure: &str,
    parts: Vec<(&str, &str)>,
  ) -> u32 {
    self.server.add_with(mailbox, raw, flags, Some(structure), parts)
  }

  #[must_use]
  pub fn flags_of(&self, mailbox: &str, uid: u32) -> Option<Vec<String>> {
    self.server.flags_of(mailbox, uid)
  }

  #[must_use]
  pub fn uids(&self, mailbox: &str) -> Vec<u32> {
    self.server.uids(mailbox)
  }

  /// Raw source of every message in `mailbox`, by UID.
  #[must_use]
  pub fn messages(&self, mailbox: &str) -> Vec<(u32, Vec<u8>)> {
    let state = self.server.state();
    state
      .mailboxes
      .iter()
      .find(|candidate| candidate.name == mailbox)
      .map(|found| {
        found
          .messages
          .iter()
          .map(|message| (message.uid, message.raw.clone()))
          .collect()
      })
      .unwrap_or_default()
  }

  /// Every message submitted over SMTP, oldest first.
  #[must_use]
  pub fn sent(&self) -> Vec<SentMessage> {
    self
      .server
      .state()
      .sent
      .iter()
      .map(|mail| SentMessage {
        envelope_from: mail.from.clone(),
        recipients: mail.recipients.clone(),
        bytes: mail.bytes.clone(),
      })
      .collect()
  }

  /// Routes accounts whose `mail_data_dir` is `data_dir` to this fake until [`unroute_mail_dir`].
  pub fn route_mail_dir(&self, data_dir: &str) {
    let transport: Arc<dyn MailTransport> = Arc::new(FakeTransport {
      server: self.server.clone(),
    });
    lock().insert(data_dir.to_owned(), transport);
  }
}

/// Removes a route set by [`FakeMailServer::route_mail_dir`].
pub fn unroute_mail_dir(data_dir: &str) {
  lock().remove(data_dir);
}

/// The fake transport routed for `data_dir`, if any.
pub(crate) fn transport_for(data_dir: &str) -> Option<Arc<dyn MailTransport>> {
  lock().get(data_dir).cloned()
}

fn lock() -> std::sync::MutexGuard<'static, HashMap<String, Arc<dyn MailTransport>>> {
  ROUTES.lock().unwrap_or_else(PoisonError::into_inner)
}
