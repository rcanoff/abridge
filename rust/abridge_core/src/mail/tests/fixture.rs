//! Test harness: an account wired to a [`FakeServer`], its cache in a temporary directory, and a runtime to drive
//! the async sync functions from plain tests (the on-demand API blocks, so tests are not async).

use std::sync::Arc;
use std::time::{Duration, Instant};

use abridge_mail_store::{Mailbox, MailboxRole, Store, StoreError};
use tokio::sync::watch;

use crate::mail::account::{AccountSettings, MailAccount};
use crate::mail::config::{MailAccountConfig, MailSecret, MailSmtpSecurity};
use crate::mail::fake::{FakeServer, FakeTransport, PASSWORD};
use crate::mail::sync::{SyncTuning, sync_mailbox};
use crate::mail::transport::{MailTransport, Session};

pub(crate) const KEY_HEX: &str = "8f1c2b3a4d5e6f708192a3b4c5d6e7f80112233445566778899aabbccddeeff0";
pub(crate) const OTHER_KEY_HEX: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
pub(crate) const RILEY: &str = "Riley Brooks <rbrooks@example.com>";
pub(crate) const JORDAN: &str = "Jordan Park <jpark@example.com>";

pub(crate) fn account_config(identifier: &str, password: &str, key: &str) -> MailAccountConfig {
  MailAccountConfig {
    identifier: identifier.to_owned(),
    address: "jpark@example.com".to_owned(),
    display_name: "Jordan Park".to_owned(),
    sender_name: String::new(),
    aliases: Vec::new(),
    imap_host: "imap.example.com".to_owned(),
    imap_port: 993,
    smtp_host: "smtp.example.com".to_owned(),
    smtp_port: 587,
    smtp_security: MailSmtpSecurity::StartTls,
    username: "jpark@example.com".to_owned(),
    password: MailSecret::new(password.to_owned()),
    database_key: MailSecret::new(key.to_owned()),
    allow_write: true,
    allow_send: true,
  }
}

/// A plain-text message from `from` to Jordan Park.
pub(crate) fn message(id: &str, from: &str, subject: &str, body: &str, day: u32) -> String {
  format!(
    "Message-ID: <{id}@example.com>\nDate: {day:02} Nov 2026 10:00:00 +0000\nFrom: {from}\nTo: {JORDAN}\nSubject: {subject}\nMIME-Version: 1.0\nContent-Type: text/plain; charset=utf-8\n\n{body}\n"
  )
}

pub(crate) fn tuning() -> SyncTuning {
  SyncTuning {
    backoff_min: Duration::from_millis(20),
    backoff_max: Duration::from_millis(200),
    ..SyncTuning::default()
  }
}

pub(crate) fn runtime() -> tokio::runtime::Runtime {
  tokio::runtime::Builder::new_multi_thread()
    .worker_threads(2)
    .enable_all()
    .build()
    .unwrap()
}

pub(crate) struct Harness {
  pub(crate) rt: tokio::runtime::Runtime,
  pub(crate) dir: tempfile::TempDir,
  pub(crate) server: Arc<FakeServer>,
  pub(crate) account: Arc<MailAccount>,
  cancel: watch::Sender<bool>,
}

impl Harness {
  pub(crate) fn cancel_signal(&self) -> watch::Sender<bool> {
    self.cancel.clone()
  }

  pub(crate) fn new(server: Arc<FakeServer>, tuning: SyncTuning) -> Self {
    Self::with_key(server, tuning, KEY_HEX)
  }

  pub(crate) fn with_key(server: Arc<FakeServer>, tuning: SyncTuning, key: &str) -> Self {
    let dir = tempfile::tempdir().unwrap();
    let harness = Self::in_dir(server, tuning, key, dir);
    harness.account.cache.open().unwrap();
    harness
  }

  pub(crate) fn in_dir(server: Arc<FakeServer>, tuning: SyncTuning, key: &str, dir: tempfile::TempDir) -> Self {
    let rt = runtime();
    let settings = AccountSettings::from_config(account_config("acct0001", PASSWORD, key), dir.path()).unwrap();
    let (cancel, receiver) = watch::channel(false);
    let transport: Arc<dyn MailTransport> = Arc::new(FakeTransport { server: server.clone() });
    let account = Arc::new(MailAccount::new(
      settings,
      transport,
      rt.handle().clone(),
      receiver,
      tuning,
    ));
    Self {
      rt,
      dir,
      server,
      account,
      cancel,
    }
  }

  pub(crate) fn session(&self) -> Session {
    self
      .rt
      .block_on(self.account.transport.connect(&self.account.settings))
      .unwrap()
  }

  pub(crate) fn read<T>(&self, read: impl FnOnce(&Store) -> Result<T, StoreError>) -> T {
    self.account.cache.read(read).unwrap()
  }

  pub(crate) fn mailbox(&self, role: MailboxRole) -> Mailbox {
    self.read(|s| s.mailbox_by_role(role)).unwrap()
  }

  /// Message row id at `uid` in the mailbox with `role`.
  pub(crate) fn row(&self, role: MailboxRole, uid: u32) -> Option<i64> {
    let mailbox = self.mailbox(role);
    self.read(|s| s.message_at(mailbox.id, uid))
  }

  pub(crate) fn full_pass(&self, session: &mut Session) {
    self
      .rt
      .block_on(crate::mail::sync::full_pass(&self.account, session))
      .unwrap();
  }

  /// Lists and syncs every mailbox's metadata without fetching bodies.
  pub(crate) fn full_pass_metadata_only(&self, session: &mut Session) -> Option<i64> {
    let inbox = self
      .rt
      .block_on(crate::mail::sync::metadata_pass(&self.account, session))
      .unwrap();
    self.account.status.set_headers_loaded();
    inbox
  }

  /// Runs the background body backlog to the end.
  pub(crate) fn body_pass(&self, session: &mut Session) {
    let inbox = self.read(|s| s.mailbox_by_role(MailboxRole::Inbox)).map(|m| m.id);
    self
      .rt
      .block_on(crate::mail::sync::body_pass(&self.account, session, inbox))
      .unwrap();
  }

  pub(crate) fn sync(&self, session: &mut Session, role: MailboxRole) -> crate::mail::sync::MailboxOutcome {
    let mailbox = self.mailbox(role);
    self
      .rt
      .block_on(sync_mailbox(&self.account, session, &mailbox))
      .unwrap()
  }
}

/// Polls `check` until it holds or `limit` passes.
pub(crate) fn eventually(limit: Duration, mut check: impl FnMut() -> bool) -> bool {
  let start = Instant::now();
  while start.elapsed() < limit {
    if check() {
      return true;
    }
    std::thread::sleep(Duration::from_millis(20));
  }
  check()
}
