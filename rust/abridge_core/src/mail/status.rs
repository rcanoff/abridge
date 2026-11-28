//! Live per-account status for `ServerHandle::mail_account_statuses`.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use abridge_mail_store::StoreStats;

/// What an account's sync is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MailAccountState {
  /// Logging in.
  Connecting,
  /// Fetching mailboxes, messages, or bodies.
  Syncing,
  /// Up to date and waiting for changes.
  Idle,
  /// The server is unreachable (or the server is stopped); retrying with backoff.
  Offline,
  /// The server rejected the password; no retries until the configuration changes.
  AuthFailed,
  /// Another failure; retrying with backoff.
  Error,
}

/// One account's sync status.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MailAccountStatus {
  pub identifier: String,
  pub state: MailAccountState,
  /// Cached messages with at least one location.
  pub message_count: u64,
  /// Of those, messages whose body is cached and indexed for search.
  pub indexed_count: u64,
  /// RFC 3339 UTC time of the last complete sync pass.
  pub last_sync_utc: Option<String>,
  /// The last failure, without credentials or message content.
  pub last_error: Option<String>,
}

impl MailAccountStatus {
  pub(crate) fn offline(identifier: &str) -> Self {
    Self {
      identifier: identifier.to_owned(),
      state: MailAccountState::Offline,
      message_count: 0,
      indexed_count: 0,
      last_sync_utc: None,
      last_error: None,
    }
  }
}

/// The FFI status plus whether the first pass over every mailbox's message list has finished.
pub(crate) struct StatusCell(Mutex<MailAccountStatus>, AtomicBool);

impl StatusCell {
  pub(crate) fn new(identifier: &str) -> Self {
    let mut status = MailAccountStatus::offline(identifier);
    status.state = MailAccountState::Connecting;
    Self(Mutex::new(status), AtomicBool::new(false))
  }

  /// Whether every mailbox's message list has been loaded once since the account started.
  pub(crate) fn headers_loaded(&self) -> bool {
    self.1.load(Ordering::Acquire)
  }

  pub(crate) fn set_headers_loaded(&self) {
    self.1.store(true, Ordering::Release);
  }

  fn update(&self, change: impl FnOnce(&mut MailAccountStatus)) {
    match self.0.lock() {
      Ok(mut status) => change(&mut status),
      Err(poisoned) => change(&mut poisoned.into_inner()),
    }
  }

  pub(crate) fn snapshot(&self) -> MailAccountStatus {
    match self.0.lock() {
      Ok(status) => status.clone(),
      Err(poisoned) => poisoned.into_inner().clone(),
    }
  }

  pub(crate) fn state(&self) -> MailAccountState {
    self.snapshot().state
  }

  pub(crate) fn set_state(&self, state: MailAccountState) {
    self.update(|status| status.state = state);
  }

  /// Records a failure and the state it leaves the account in.
  pub(crate) fn set_failure(&self, state: MailAccountState, message: &str) {
    self.update(|status| {
      status.state = state;
      status.last_error = Some(message.to_owned());
    });
  }

  /// Records a complete sync pass.
  pub(crate) fn set_synced(&self, stats: StoreStats, now: i64) {
    self.update(|status| {
      status.message_count = stats.message_count;
      status.indexed_count = stats.indexed_count;
      status.last_sync_utc = utc_text(now);
      status.last_error = None;
    });
  }

  pub(crate) fn set_counts(&self, stats: StoreStats) {
    self.update(|status| {
      status.message_count = stats.message_count;
      status.indexed_count = stats.indexed_count;
    });
  }
}

fn utc_text(seconds: i64) -> Option<String> {
  jiff::Timestamp::from_second(seconds).ok().map(|ts| ts.to_string())
}

pub(crate) fn now_utc() -> i64 {
  jiff::Timestamp::now().as_second()
}
