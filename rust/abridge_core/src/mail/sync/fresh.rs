//! How fresh each mailbox of an account is in the cache: when it was last checked against the server, the counters
//! seen then, the mailbox the sync session is idling on (live, so always fresh), and requests for a background
//! probe from reads that span several mailboxes. Shared by the sync task and tool calls.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use abridge_mail_net::imap::MailboxStatus;
use tokio::sync::Notify;

#[derive(Debug, Clone, Copy)]
struct Seen {
  checked: Instant,
  counters: Option<MailboxStatus>,
}

#[derive(Debug, Default)]
struct State {
  mailboxes: HashMap<String, Seen>,
  last_probe: Option<Instant>,
  watching: Option<String>,
  refreshing: HashSet<String>,
}

#[derive(Debug, Default)]
pub(crate) struct Freshness {
  state: Mutex<State>,
  /// Held while one mailbox is synced, so the sync session and the on-demand session never sync the same account's
  /// mailboxes at the same time.
  pub(crate) gate: tokio::sync::Mutex<()>,
  probe_wanted: AtomicBool,
  probe_notify: Notify,
}

impl Freshness {
  fn lock(&self) -> MutexGuard<'_, State> {
    self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
  }

  /// Whether `path` was checked within `max_age`, or is the mailbox the sync session is idling on.
  pub(crate) fn is_fresh(&self, path: &str, max_age: Duration) -> bool {
    let state = self.lock();
    state.watching.as_deref() == Some(path)
      || state
        .mailboxes
        .get(path)
        .is_some_and(|seen| seen.checked.elapsed() < max_age)
  }

  /// Counters recorded at the last check of `path`, when that check had them.
  pub(crate) fn counters(&self, path: &str) -> Option<MailboxStatus> {
    self.lock().mailboxes.get(path).and_then(|seen| seen.counters)
  }

  /// Records that `path` matches the server now; `counters` are the server's, when known.
  pub(crate) fn checked(&self, path: &str, counters: Option<MailboxStatus>) {
    self.lock().mailboxes.insert(
      path.to_owned(),
      Seen {
        checked: Instant::now(),
        counters,
      },
    );
  }

  /// Forgets mailboxes the server no longer lists.
  pub(crate) fn retain(&self, keep: &HashSet<String>) {
    self.lock().mailboxes.retain(|path, _| keep.contains(path));
  }

  /// Records a completed probe of every mailbox.
  pub(crate) fn probed(&self) {
    self.lock().last_probe = Some(Instant::now());
  }

  /// Time until the next probe is due.
  pub(crate) fn probe_wait(&self, interval: Duration) -> Duration {
    self
      .lock()
      .last_probe
      .map_or(Duration::ZERO, |at| interval.saturating_sub(at.elapsed()))
  }

  /// Whether the last probe is older than `interval` (or there was none).
  pub(crate) fn probe_due(&self, interval: Duration) -> bool {
    self.lock().last_probe.is_none_or(|at| at.elapsed() >= interval)
  }

  /// Asks the sync task for a probe soon, when the last one is older than `max_age`.
  pub(crate) fn request_probe(&self, max_age: Duration) {
    if self.probe_due(max_age) {
      self.probe_wanted.store(true, Ordering::Release);
      self.probe_notify.notify_one();
    }
  }

  /// Takes a pending probe request.
  pub(crate) fn take_probe_request(&self) -> bool {
    self.probe_wanted.swap(false, Ordering::AcqRel)
  }

  /// Completes when a probe is requested.
  pub(crate) async fn probe_requested(&self) {
    self.probe_notify.notified().await;
  }

  /// Marks the mailbox the sync session idles on (live updates), or none.
  pub(crate) fn watch(&self, path: Option<&str>) {
    self.lock().watching = path.map(str::to_owned);
  }

  /// Claims an on-demand refresh of `path`; false when one is already running.
  pub(crate) fn begin_refresh(&self, path: &str) -> bool {
    self.lock().refreshing.insert(path.to_owned())
  }

  pub(crate) fn end_refresh(&self, path: &str) {
    self.lock().refreshing.remove(path);
  }
}
