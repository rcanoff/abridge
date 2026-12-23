//! The sync loop of a connected session: full passes, IDLE on the inbox between them, and the body backlog.

use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use abridge_mail_net::MailNetError;
use abridge_mail_net::imap::{IdleOutcome, size_batches};
use abridge_mail_store::{BodyFetchTarget, Mailbox, MailboxRole};
use tokio::task::JoinSet;
use tokio::time::Instant;

use super::body::{BatchReport, load_bodies};
use super::probe::probe_pass;
use super::{SyncError, blocking, cancelled, sync_mailbox};
use crate::mail::account::MailAccount;
use crate::mail::convert;
use crate::mail::status::{MailAccountState, now_utc};
use crate::mail::transport::Session;

/// Why the sync loop returned.
pub(super) enum Exit {
  Cancelled,
  Failed(SyncError),
}

pub(super) async fn sync_loop(account: &Arc<MailAccount>, session: &mut Session, delay: &mut Duration) -> Exit {
  loop {
    let inbox = match full_pass(account, session).await {
      Ok(inbox) => inbox,
      Err(error) => return Exit::Failed(error),
    };
    *delay = account.tuning.backoff_min;
    let next_pass = Instant::now() + account.tuning.full_resync;
    loop {
      // An on-demand login was rejected while this session kept working: stop using it.
      if account.auth_failed() {
        return Exit::Cancelled;
      }
      let now = Instant::now();
      if now >= next_pass {
        break;
      }
      if account.fresh.take_probe_request() || account.fresh.probe_due(account.tuning.probe_interval) {
        if let Err(error) = probe_and_fetch(account, session).await {
          return Exit::Failed(error);
        }
        continue;
      }
      let wake = next_pass.min(now + account.fresh.probe_wait(account.tuning.probe_interval));
      let woken = async {
        tokio::select! {
          () = cancelled(account.cancel.clone()) => {}
          () = account.fresh.probe_requested() => {}
        }
      };
      let Some(inbox) = inbox.as_ref() else {
        tokio::select! {
          () = tokio::time::sleep_until(wake) => {}
          () = woken => {}
        }
        if account.is_cancelled() {
          return Exit::Cancelled;
        }
        continue;
      };
      if session.selected_mailbox() != Some(inbox.path.as_str())
        && let Err(error) = session.select(&inbox.path, None).await
      {
        return Exit::Failed(error.into());
      }
      account.fresh.watch(Some(&inbox.path));
      let outcome = session.idle(wake - now, woken).await;
      account.fresh.watch(None);
      match outcome {
        Ok(IdleOutcome::Interrupted) => {
          if account.is_cancelled() {
            return Exit::Cancelled;
          }
        }
        Ok(IdleOutcome::Timeout) => {}
        Ok(IdleOutcome::Changed) => {
          account.status.set_state(MailAccountState::Syncing);
          let refreshed = async {
            let inbox = reload_mailbox(account, inbox.id).await?;
            if let Some(inbox) = inbox {
              sync_mailbox(account, session, &inbox).await?;
            }
            body_pass(account, session, None).await?;
            update_counts(account).await
          };
          if let Err(error) = refreshed.await {
            return Exit::Failed(error);
          }
          account.status.set_state(MailAccountState::Idle);
        }
        Err(error) => return Exit::Failed(error.into()),
      }
    }
  }
}

/// Probes every mailbox, syncs the ones that changed, and fetches the bodies of what that found. Success is a
/// completed pass, whether or not anything changed.
async fn probe_and_fetch(account: &Arc<MailAccount>, session: &mut Session) -> Result<(), SyncError> {
  account.status.set_state(MailAccountState::Syncing);
  let outcome = probe_pass(account, session).await?;
  if !outcome.synced.is_empty() {
    body_pass(account, session, None).await?;
  }
  let stats = blocking(account, |a| a.cache.write(|s| s.stats())).await??;
  account.status.set_synced(stats, now_utc());
  Ok(())
}

/// Lists mailboxes, syncs each (inbox first), fetches bodies, and purges orphans. Returns the inbox. Bodies start as
/// soon as the inbox's message list is in: the extra body connections fetch them while the sync connection lists
/// the other mailboxes, then every connection drains the rest.
pub(crate) async fn full_pass(account: &Arc<MailAccount>, session: &mut Session) -> Result<Option<Mailbox>, SyncError> {
  account.status.set_state(MailAccountState::Syncing);
  let mut early = EarlyBodies::idle();
  let inbox = metadata_pass_with(account, session, Some(&mut early)).await;
  early.stop().await;
  let inbox = inbox?;
  // Every mailbox was just synced: that counts as a probe.
  account.fresh.probed();
  account.status.set_headers_loaded();
  body_pass(account, session, inbox).await?;
  let before = now_utc() - account.tuning.orphan_margin_secs;
  let (stats, mailbox) = blocking(account, move |a| {
    a.cache.write(|s| {
      s.purge_orphans(before)?;
      let mailbox = match inbox {
        Some(id) => s.mailbox(id)?,
        None => None,
      };
      Ok((s.stats()?, mailbox))
    })
  })
  .await??;
  account.status.set_synced(stats, now_utc());
  Ok(mailbox)
}

/// Lists mailboxes and syncs each one's metadata, inbox first. Returns the inbox row id.
#[cfg(test)]
pub(crate) async fn metadata_pass(account: &Arc<MailAccount>, session: &mut Session) -> Result<Option<i64>, SyncError> {
  metadata_pass_with(account, session, None).await
}

/// The order mailboxes load in: INBOX, then Gmail's All Mail (so every label after it maps onto known messages),
/// then the rest by path.
fn load_order(mailbox: &Mailbox) -> (u8, String) {
  let rank = match mailbox.role {
    Some(MailboxRole::Inbox) => 0,
    Some(MailboxRole::AllMail) => 1,
    _ => 2,
  };
  (rank, mailbox.path.clone())
}

async fn metadata_pass_with(
  account: &Arc<MailAccount>,
  session: &mut Session,
  mut early: Option<&mut EarlyBodies>,
) -> Result<Option<i64>, SyncError> {
  let gmail = session.capabilities().gmail();
  note_server(account, gmail).await;
  let listed = session.list_mailboxes().await?;
  // Containers (`\Noselect`) and Gmail's Starred/Important views are neither cached nor listed.
  let inputs: Vec<_> = listed
    .iter()
    .filter(|mailbox| convert::is_listed(mailbox, gmail))
    .map(convert::mailbox_input)
    .collect();
  let mut stored = blocking(account, move |a| a.cache.write(|s| s.sync_mailboxes(&inputs))).await??;
  stored.sort_by_key(load_order);
  for mailbox in &stored {
    sync_mailbox(account, session, mailbox).await?;
    if mailbox.role == Some(MailboxRole::Inbox)
      && let Some(early) = early.as_deref_mut()
    {
      early.start(account);
    }
  }
  Ok(stored.iter().find(|m| m.role == Some(MailboxRole::Inbox)).map(|m| m.id))
}

/// Records whether the server is Gmail, from a fresh session's capabilities.
pub(crate) async fn note_server(account: &Arc<MailAccount>, gmail: bool) {
  if account.note_gmail(gmail) {
    let _ = blocking(account, |a| a.save_server_kind()).await;
  }
}

/// Body fetching on the extra connections while the sync connection is still loading message lists.
struct EarlyBodies {
  task: Option<(tokio::task::JoinHandle<()>, tokio::sync::watch::Sender<bool>)>,
}

impl EarlyBodies {
  const fn idle() -> Self {
    Self { task: None }
  }

  fn start(&mut self, account: &Arc<MailAccount>) {
    if self.task.is_some() || account.tuning.body_connections < 2 {
      return;
    }
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let task = tokio::spawn(early_bodies(account.clone(), stopped));
    self.task = Some((task, stop));
  }

  /// Lets the running batches finish and waits for the task.
  async fn stop(&mut self) {
    if let Some((task, stop)) = self.task.take() {
      let _ = stop.send(true);
      let _ = task.await;
    }
  }
}

impl Drop for EarlyBodies {
  fn drop(&mut self) {
    if let Some((task, _)) = self.task.take() {
      task.abort();
    }
  }
}

/// Fetches missing bodies newest first on `body_connections - 1` extra connections until stopped. A server limit
/// ends it; the full pass's body pass picks up whatever is left.
async fn early_bodies(account: Arc<MailAccount>, mut stop: tokio::sync::watch::Receiver<bool>) {
  let workers = account.tuning.body_connections.saturating_sub(1);
  let round = account.tuning.body_batch.max(1) * workers.max(1) * 4;
  let mut attempted = HashSet::new();
  let mut idle: Vec<Session> = Vec::new();
  'outer: while !*stop.borrow() {
    let targets = match blocking(&account, move |a| a.cache.write(|s| s.messages_needing_body(round))).await {
      Ok(Ok(targets)) => targets,
      _ => break,
    };
    let fresh: Vec<_> = targets
      .into_iter()
      .filter(|target| attempted.insert(target.message_id))
      .collect();
    if fresh.is_empty() {
      tokio::select! {
        () = tokio::time::sleep(Duration::from_millis(200)) => {}
        _ = stop.changed() => {}
      }
      continue;
    }
    let queue = Arc::new(BatchQueue::new(batches(fresh, &account.tuning)));
    let mut extras = JoinSet::new();
    for _ in 0..workers {
      extras.spawn(extra_worker(account.clone(), queue.clone(), idle.pop()));
    }
    while let Some(joined) = extras.join_next().await {
      match joined {
        Ok(ExtraEnd::Drained(session)) => idle.push(session),
        Ok(ExtraEnd::Broken) => {}
        Ok(ExtraEnd::Throttled | ExtraEnd::Cache(_)) | Err(_) => {
          extras.abort_all();
          break 'outer;
        }
      }
    }
  }
  for session in idle {
    let _ = tokio::time::timeout(Duration::from_secs(2), session.logout()).await;
  }
}

async fn reload_mailbox(account: &Arc<MailAccount>, id: i64) -> Result<Option<Mailbox>, SyncError> {
  Ok(blocking(account, move |a| a.cache.write(|s| s.mailbox(id))).await??)
}

async fn update_counts(account: &Arc<MailAccount>) -> Result<(), SyncError> {
  let stats = blocking(account, |a| a.cache.write(|s| s.stats())).await??;
  account.status.set_counts(stats);
  Ok(())
}

/// Fetches missing bodies newest first (inbox first) until none are left; each message is tried once per pass.
///
/// Work goes out in batches of one mailbox, at most `body_batch` messages and about `body_batch_bytes`, one
/// command each. The sync session and up to `body_connections - 1` extra connections pull batches from one queue.
/// A server limit (`throttled`) puts the batch back, drops the extra connections for the rest of the pass, and
/// backs the sync session off; an extra connection that fails otherwise just stops. While the backlog runs, the
/// inbox (when given) is resynced every `inbox_check` on the sync session so new mail is not held up.
pub(crate) async fn body_pass(
  account: &Arc<MailAccount>,
  session: &mut Session,
  inbox: Option<i64>,
) -> Result<(), SyncError> {
  let mut attempted = HashSet::new();
  let mut pool = BodyPool::new(account);
  let mut last_inbox_check = Instant::now();
  let round = account.tuning.body_batch.max(1) * account.tuning.body_connections.max(1) * 4;
  let result = loop {
    let targets = match blocking(account, move |a| a.cache.write(|s| s.messages_needing_body(round))).await {
      Ok(Ok(targets)) => targets,
      Ok(Err(error)) => break Err(error.into()),
      Err(error) => break Err(error),
    };
    let fresh: Vec<_> = targets
      .into_iter()
      .filter(|target| attempted.insert(target.message_id))
      .collect();
    if fresh.is_empty() {
      break Ok(());
    }
    let queue = Arc::new(BatchQueue::new(batches(fresh, &account.tuning)));
    if let Err(error) = pool.run(session, &queue, inbox, &mut last_inbox_check).await {
      break Err(error);
    }
    if let Err(error) = update_counts(account).await {
      break Err(error);
    }
  };
  pool.close().await;
  result
}

/// Groups targets by mailbox (in order of first appearance, so the inbox's newest come first) and splits each
/// group by count and cumulative size.
fn batches(targets: Vec<BodyFetchTarget>, tuning: &super::SyncTuning) -> Vec<Vec<BodyFetchTarget>> {
  let mut groups: Vec<(String, Vec<BodyFetchTarget>)> = Vec::new();
  for target in targets {
    match groups.iter_mut().find(|(path, _)| *path == target.mailbox_path) {
      Some((_, group)) => group.push(target),
      None => groups.push((target.mailbox_path.clone(), vec![target])),
    }
  }
  let fallback = tuning.full_body_max as u64;
  groups
    .into_iter()
    .flat_map(|(_, group)| {
      size_batches(
        group,
        |t| t.size.unwrap_or(fallback).min(fallback),
        tuning.body_batch,
        tuning.body_batch_bytes,
      )
    })
    .collect()
}

/// Batches waiting for a connection, newest first.
pub(super) struct BatchQueue {
  batches: Mutex<VecDeque<Vec<BodyFetchTarget>>>,
}

impl BatchQueue {
  fn new(batches: Vec<Vec<BodyFetchTarget>>) -> Self {
    Self {
      batches: Mutex::new(batches.into()),
    }
  }

  fn pop(&self) -> Option<Vec<BodyFetchTarget>> {
    self.lock().pop_front()
  }

  /// Puts back what a failed batch did not finish, at the front.
  fn requeue(&self, batch: Vec<BodyFetchTarget>, done: &BatchReport) {
    let rest: Vec<_> = batch
      .into_iter()
      .filter(|t| {
        !done.stored.contains(&t.message_id)
          && !done.failed.contains(&t.message_id)
          && !done.gone.contains(&t.message_id)
      })
      .collect();
    if !rest.is_empty() {
      self.lock().push_front(rest);
    }
  }

  fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<Vec<BodyFetchTarget>>> {
    self.batches.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
  }
}

/// How an extra body connection stopped.
enum ExtraEnd {
  /// The queue is empty; the session can be reused next round.
  Drained(Session),
  /// Stop opening extra connections for the rest of the pass.
  Throttled,
  /// The connection failed; try a fresh one next round.
  Broken,
  /// The cache failed: the pass stops.
  Cache(SyncError),
}

/// The extra body connections of one pass.
struct BodyPool {
  account: Arc<MailAccount>,
  idle: Vec<Session>,
  extras_allowed: bool,
  backoff: Duration,
}

impl BodyPool {
  fn new(account: &Arc<MailAccount>) -> Self {
    Self {
      account: account.clone(),
      idle: Vec::new(),
      extras_allowed: account.tuning.body_connections > 1,
      backoff: account.tuning.backoff_min,
    }
  }

  /// Drains `queue` with the sync session and the extra connections.
  async fn run(
    &mut self,
    session: &mut Session,
    queue: &Arc<BatchQueue>,
    inbox: Option<i64>,
    last_inbox_check: &mut Instant,
  ) -> Result<(), SyncError> {
    let mut extras = JoinSet::new();
    if self.extras_allowed {
      for _ in 1..self.account.tuning.body_connections {
        let account = self.account.clone();
        let queue = queue.clone();
        let session = self.idle.pop();
        extras.spawn(extra_worker(account, queue, session));
      }
    }
    let main = self.main_worker(session, queue, inbox, last_inbox_check).await;
    if main.is_err() {
      extras.abort_all();
    }
    let mut cache_failure = None;
    while let Some(joined) = extras.join_next().await {
      match joined {
        Ok(ExtraEnd::Drained(session)) => self.idle.push(session),
        Ok(ExtraEnd::Throttled) => self.stop_extras(),
        Ok(ExtraEnd::Broken) => {}
        Ok(ExtraEnd::Cache(error)) => cache_failure = Some(error),
        Err(_) => cache_failure = Some(SyncError::Task),
      }
    }
    main?;
    cache_failure.map_or(Ok(()), Err)
  }

  fn stop_extras(&mut self) {
    if self.extras_allowed {
      tracing::info!("extra mail connections unavailable; body sync continues on one connection");
    }
    self.extras_allowed = false;
  }

  async fn main_worker(
    &mut self,
    session: &mut Session,
    queue: &BatchQueue,
    inbox: Option<i64>,
    last_inbox_check: &mut Instant,
  ) -> Result<(), SyncError> {
    let account = self.account.clone();
    let mut selection = None;
    while let Some(batch) = queue.pop() {
      match load_bodies(&account, session, &mut selection, &batch).await {
        Ok(report) => {
          log_gone(&report);
          self.backoff = account.tuning.backoff_min;
        }
        Err(failure) if matches!(*failure.error, SyncError::Net(MailNetError::Throttled { .. })) => {
          let report = failure.report;
          queue.requeue(batch, &report);
          self.stop_extras();
          let wait = self.backoff;
          self.backoff = (self.backoff * 2).min(account.tuning.backoff_max);
          tracing::info!(seconds = wait.as_secs(), "mail server asked to slow down; backing off");
          tokio::time::sleep(wait).await;
        }
        Err(failure) => {
          queue.requeue(batch, &failure.report);
          return Err(*failure.error);
        }
      }
      if let Some(inbox) = inbox
        && last_inbox_check.elapsed() >= account.tuning.inbox_check
      {
        if let Some(mailbox) = reload_mailbox(&account, inbox).await? {
          selection = None;
          sync_mailbox(&account, session, &mailbox).await?;
        }
        *last_inbox_check = Instant::now();
      }
      if account.fresh.take_probe_request() || account.fresh.probe_due(account.tuning.probe_interval) {
        selection = None;
        match probe_pass(&account, session).await {
          Ok(_) => {}
          Err(SyncError::Net(MailNetError::Throttled { .. })) => {
            tracing::info!("mail server limited the mailbox probe; trying again at the next interval");
            account.fresh.probed();
          }
          Err(error) => return Err(error),
        }
      }
    }
    Ok(())
  }

  /// Logs the extra connections out.
  async fn close(&mut self) {
    for session in self.idle.drain(..) {
      let _ = tokio::time::timeout(Duration::from_secs(2), session.logout()).await;
    }
  }
}

async fn extra_worker(account: Arc<MailAccount>, queue: Arc<BatchQueue>, session: Option<Session>) -> ExtraEnd {
  if queue.lock().is_empty() {
    return session.map_or(ExtraEnd::Broken, ExtraEnd::Drained);
  }
  let mut session = match session {
    Some(session) if session.is_usable() => session,
    _ if account.auth_failed() => return ExtraEnd::Throttled,
    _ => match account.transport.connect(&account.settings).await {
      Ok(session) => session,
      Err(MailNetError::Throttled { .. }) => return ExtraEnd::Throttled,
      Err(error) => {
        tracing::debug!(code = error.code(), "extra body connection could not connect");
        return if error.is_retryable() {
          ExtraEnd::Broken
        } else {
          ExtraEnd::Throttled
        };
      }
    },
  };
  let mut selection = None;
  while let Some(batch) = queue.pop() {
    match load_bodies(&account, &mut session, &mut selection, &batch).await {
      Ok(report) => log_gone(&report),
      Err(failure) => {
        queue.requeue(batch, &failure.report);
        return match *failure.error {
          SyncError::Net(MailNetError::Throttled { .. }) => ExtraEnd::Throttled,
          SyncError::Net(error) => {
            tracing::debug!(code = error.code(), "extra body connection failed");
            ExtraEnd::Broken
          }
          error => ExtraEnd::Cache(error),
        };
      }
    }
  }
  ExtraEnd::Drained(session)
}

fn log_gone(report: &BatchReport) {
  if !report.gone.is_empty() {
    tracing::debug!(
      count = report.gone.len(),
      "messages moved before their bodies were fetched"
    );
  }
}

#[cfg(test)]
mod tests {
  use abridge_mail_store::StoreStats;

  use super::*;
  use crate::mail::fake::FakeServer;
  use crate::mail::sync::SyncTuning;
  use crate::mail::tests::fixture::{Harness, RILEY, message, tuning};

  #[test]
  fn completed_probe_advances_last_sync() {
    let server = FakeServer::new(true);
    server.add("INBOX", &message("m1", RILEY, "Lunch", "Noodles?", 9), &[]);
    let h = Harness::new(server.clone(), tuning());
    let mut session = h.session();
    h.full_pass(&mut session);
    server.add("INBOX", &message("m2", RILEY, "Train times", "It is late.", 10), &[]);
    for case in ["new mail", "nothing new"] {
      h.account.status.set_synced(StoreStats::default(), 0);
      h.rt.block_on(probe_and_fetch(&h.account, &mut session)).unwrap();
      // The snapshot, not `account.status()`, which reads the counts from the cache again.
      let status = h.account.status.snapshot();
      assert_eq!(status.state, MailAccountState::Idle, "{case}");
      assert_eq!((status.message_count, status.indexed_count), (2, 2), "{case}");
      assert!(
        status.last_sync_utc.as_deref() > Some("1970-01-01T00:00:00Z"),
        "{case}: {status:?}"
      );
    }
  }

  #[test]
  fn failed_body_fetch_keeps_the_old_sync_time() {
    let server = FakeServer::new(true);
    server.add("INBOX", &message("m1", RILEY, "Lunch", "Noodles?", 9), &[]);
    let one_connection = SyncTuning {
      body_connections: 1,
      ..tuning()
    };
    let h = Harness::new(server.clone(), one_connection);
    let mut session = h.session();
    h.full_pass(&mut session);
    h.account.status.set_synced(StoreStats::default(), 0);
    server.add("INBOX", &message("m2", RILEY, "Train times", "It is late.", 10), &[]);
    server.state().reject_body_fetch = true;

    let error = h.rt.block_on(probe_and_fetch(&h.account, &mut session)).unwrap_err();
    assert!(
      matches!(error, SyncError::Net(MailNetError::CommandRejected { .. })),
      "{error:?}"
    );
    let stats = h.read(|s| s.stats());
    assert_eq!(
      (stats.message_count, stats.indexed_count),
      (2, 1),
      "listed without its body"
    );
    assert_eq!(
      h.account.status.snapshot().last_sync_utc.as_deref(),
      Some("1970-01-01T00:00:00Z")
    );
  }
}
