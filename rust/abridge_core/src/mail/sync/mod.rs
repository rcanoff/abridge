//! One supervised task per account: open the cache, connect, run a full pass (mailboxes, metadata newest first,
//! bodies newest first), then IDLE on the inbox, with a cheap probe of every mailbox's counters every
//! `probe_interval` (syncing only mailboxes that changed) and a full pass every `full_resync`. Tool reads of one
//! mailbox refresh it first when its last check is older than `read_freshness` (`probe`, `fresh`). Failures
//! reconnect with exponential backoff; a rejected password stops retrying; an unreadable cache is rebuilt from the
//! server.

mod body;
pub(crate) mod fresh;
mod mailbox;
mod pass;
mod probe;
mod worker;

use std::sync::Arc;
use std::time::Duration;

use abridge_mail_net::MailNetError;
use tokio::sync::watch;

pub(crate) use body::{BodyLoad, load_bodies, load_body};
#[cfg(test)]
pub(crate) use mailbox::MailboxOutcome;
pub(crate) use mailbox::sync_mailbox;
#[cfg(test)]
pub(crate) use pass::{body_pass, full_pass, metadata_pass};
#[cfg(test)]
pub(crate) use probe::probe_pass;
pub(crate) use worker::run_account;

use super::account::MailAccount;
use super::store_cell::CacheError;

/// Timing and batch sizes of the sync engine.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SyncTuning {
  /// Time between full passes over every mailbox while idling on the inbox.
  pub(crate) full_resync: Duration,
  /// First reconnect delay; doubles per failure.
  pub(crate) backoff_min: Duration,
  /// Longest reconnect delay.
  pub(crate) backoff_max: Duration,
  /// Most messages one body fetch command names.
  pub(crate) body_batch: usize,
  /// Cumulative RFC822.SIZE one body fetch command stays under.
  pub(crate) body_batch_bytes: u64,
  /// Connections fetching bodies in parallel during a backlog, the sync session included. The on-demand session
  /// of tool calls is separate; extra body connections are dropped for the rest of a pass when the server limits.
  pub(crate) body_connections: usize,
  /// Messages up to this size are fetched whole; larger ones text parts only.
  pub(crate) full_body_max: usize,
  /// Largest text part fetched for a body.
  pub(crate) text_part_max: usize,
  /// Largest attachment fetched on demand.
  pub(crate) attachment_max: usize,
  /// Messages per metadata fetch.
  pub(crate) metadata_chunk: usize,
  /// While bodies are syncing, the inbox is checked this often.
  pub(crate) inbox_check: Duration,
  /// Orphaned messages older than this are purged after a full pass.
  pub(crate) orphan_margin_secs: i64,
  /// Time between probes of every mailbox's counters on the sync session.
  pub(crate) probe_interval: Duration,
  /// A mailbox checked longer ago than this is refreshed before a read of it; a read spanning several mailboxes
  /// asks for a background probe when the last one is older.
  pub(crate) read_freshness: Duration,
  /// Longest a read waits for that refresh before answering from the cache.
  pub(crate) read_refresh_budget: Duration,
}

impl Default for SyncTuning {
  fn default() -> Self {
    Self {
      full_resync: Duration::from_secs(15 * 60),
      backoff_min: Duration::from_secs(2),
      backoff_max: Duration::from_secs(5 * 60),
      body_batch: abridge_mail_net::imap::BODY_BATCH_MESSAGES,
      body_batch_bytes: abridge_mail_net::imap::BODY_BATCH_BYTES,
      body_connections: BODY_CONNECTIONS,
      full_body_max: 2 * 1024 * 1024,
      text_part_max: 4 * 1024 * 1024,
      attachment_max: 32 * 1024 * 1024,
      metadata_chunk: 250,
      inbox_check: Duration::from_secs(60),
      orphan_margin_secs: 24 * 60 * 60,
      probe_interval: PROBE_INTERVAL,
      read_freshness: READ_FRESHNESS,
      read_refresh_budget: READ_REFRESH_BUDGET,
    }
  }
}

/// Body-fetch connections per account during a backlog (the sync session plus two). iCloud caps concurrent
/// connections per account, so this stays small and leaves room for the on-demand session.
pub(crate) const BODY_CONNECTIONS: usize = 3;

/// Probe of every mailbox's counters on the sync session.
pub(crate) const PROBE_INTERVAL: Duration = Duration::from_secs(2 * 60);
/// Age after which a mailbox is refreshed before a read of it.
pub(crate) const READ_FRESHNESS: Duration = Duration::from_secs(60);
/// Longest a read waits for that refresh.
pub(crate) const READ_REFRESH_BUDGET: Duration = Duration::from_secs(2);

/// Why a sync step stopped.
#[derive(Debug)]
pub(crate) enum SyncError {
  Net(MailNetError),
  Cache(CacheError),
  /// A blocking task panicked or was cancelled.
  Task,
}

impl From<MailNetError> for SyncError {
  fn from(error: MailNetError) -> Self {
    Self::Net(error)
  }
}

impl From<CacheError> for SyncError {
  fn from(error: CacheError) -> Self {
    Self::Cache(error)
  }
}

/// Runs blocking cache or content work off the async workers.
pub(crate) async fn blocking<T, F>(account: &Arc<MailAccount>, work: F) -> Result<T, SyncError>
where
  T: Send + 'static,
  F: FnOnce(&MailAccount) -> T + Send + 'static,
{
  let account = account.clone();
  tokio::task::spawn_blocking(move || work(&account))
    .await
    .map_err(|_| SyncError::Task)
}

/// Completes once shutdown is requested (or the runtime that owns the sender is gone).
pub(crate) async fn cancelled(mut cancel: watch::Receiver<bool>) {
  let _ = cancel.wait_for(|stop| *stop).await;
}
