//! Live per-account status for `ServerHandle::mail_account_statuses`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use abridge_mail_net::MailNetError;
use abridge_mail_store::StoreStats;

/// What an account's sync is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MailAccountState {
  /// Logging in.
  Connecting,
  /// Fetching mailboxes, messages, or bodies.
  Syncing,
  /// Waiting for changes after a sync. The cache can still lack message bodies.
  Idle,
  /// Sync was interrupted (network trouble, a timeout, or a provider limit) and retries with backoff, or the server
  /// is stopped.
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

  fn lock(&self) -> MutexGuard<'_, MailAccountStatus> {
    self.0.lock().unwrap_or_else(PoisonError::into_inner)
  }

  /// Applies `change` unless the login was rejected. An account's credentials never change, so that state is final
  /// until the account is replaced, even while a session that logged in earlier still works.
  fn update_unless_auth_failed(&self, change: impl FnOnce(&mut MailAccountStatus)) {
    let mut status = self.lock();
    if status.state != MailAccountState::AuthFailed {
      change(&mut status);
    }
  }

  pub(crate) fn snapshot(&self) -> MailAccountStatus {
    self.lock().clone()
  }

  pub(crate) fn state(&self) -> MailAccountState {
    self.lock().state
  }

  pub(crate) fn set_state(&self, state: MailAccountState) {
    self.update_unless_auth_failed(|status| status.state = state);
  }

  /// Records a failure and the state it leaves the account in. The message reaches the UI and agents, so it is fixed
  /// text: never server text or a formatted error.
  pub(crate) fn set_failure(&self, state: MailAccountState, message: &'static str) {
    self.update_unless_auth_failed(|status| {
      status.state = state;
      status.last_error = Some(message.to_owned());
    });
  }

  /// Records a network failure as a fixed reason and remedy.
  pub(crate) fn set_network_failure(&self, error: &MailNetError) {
    let state = match error {
      MailNetError::AuthFailed => MailAccountState::AuthFailed,
      error if error.is_retryable() => MailAccountState::Offline,
      _ => MailAccountState::Error,
    };
    self.set_failure(state, network_failure_text(error));
  }

  /// Records a complete sync pass and leaves the account idle.
  pub(crate) fn set_synced(&self, stats: StoreStats, now: i64) {
    self.update_unless_auth_failed(|status| {
      status.state = MailAccountState::Idle;
      status.message_count = stats.message_count;
      status.indexed_count = stats.indexed_count;
      status.last_sync_utc = utc_text(now);
      status.last_error = None;
    });
  }

  pub(crate) fn set_counts(&self, stats: StoreStats) {
    let mut status = self.lock();
    status.message_count = stats.message_count;
    status.indexed_count = stats.indexed_count;
  }
}

fn network_failure_text(error: &MailNetError) -> &'static str {
  match error {
    MailNetError::AuthFailed => {
      "The mail server rejected the login. Edit the account and check the username and password."
    }
    MailNetError::Throttled { .. } => "The provider is limiting requests. ABridge will retry automatically.",
    MailNetError::TlsFailed { .. } | MailNetError::StartTlsUnavailable => {
      "The secure connection failed. Check the server name and certificate."
    }
    MailNetError::ConnectTimeout { .. } | MailNetError::CommandTimeout { .. } => {
      "The mail server timed out. Check your connection."
    }
    MailNetError::ConnectionClosed | MailNetError::NetworkUnreachable { .. } => {
      "Cannot reach the mail server. Check your network and server settings."
    }
    MailNetError::ProtocolError { .. } => "Unexpected mail server response. Verify the IMAP settings.",
    MailNetError::CommandRejected { .. } => {
      "The mail server refused a sync request. Check account access with your provider."
    }
    MailNetError::AuthUnsupported { .. } | MailNetError::Unsupported { .. } => {
      "The server does not support this connection. Check the IMAP settings."
    }
    MailNetError::MailboxNotFound { .. } => "A mailbox is unavailable. Check mailbox access with your provider.",
    _ => "Mail sync failed. Check the account settings.",
  }
}

fn utc_text(seconds: i64) -> Option<String> {
  jiff::Timestamp::from_second(seconds).ok().map(|ts| ts.to_string())
}

pub(crate) fn now_utc() -> i64 {
  jiff::Timestamp::now().as_second()
}
