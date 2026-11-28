//! Cheap freshness: one probe of every mailbox's counters (`LIST-STATUS`, else `STATUS` each), then the
//! incremental sync only of mailboxes whose counters moved, plus mailboxes that appeared or disappeared. The sync
//! task probes every `probe_interval`; a tool read of one mailbox refreshes that mailbox first when its last check
//! is older than `read_freshness`, within `read_refresh_budget`.

use std::collections::HashSet;
use std::sync::Arc;

use abridge_mail_net::imap::{MailboxStatus, ProbedMailbox};
use abridge_mail_store::Mailbox;

use super::{SyncError, blocking, sync_mailbox};
use crate::mail::account::MailAccount;
use crate::mail::convert;
use crate::mail::ops::locate::primary_location;
use crate::mail::status::now_utc;
use crate::mail::transport::Session;

/// What one probe did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct ProbeOutcome {
  /// Mailboxes synced because their counters moved (or they are new).
  pub(crate) synced: Vec<String>,
  /// Whether the mailbox list itself changed.
  pub(crate) list_changed: bool,
}

/// Whether the server's `probe` says `stored` changed since it was last synced. `seen` are the counters recorded at
/// the last check, when that check had them; without them the stored UIDVALIDITY, UIDNEXT, HIGHESTMODSEQ, EXISTS,
/// and unread count stand in.
pub(crate) fn changed(stored: &Mailbox, seen: Option<&MailboxStatus>, probe: &MailboxStatus) -> bool {
  if let Some(seen) = seen {
    return seen != probe;
  }
  if stored.uidvalidity.is_none() || probe.uidvalidity != stored.uidvalidity {
    return true;
  }
  if probe.uidnext.is_some() && probe.uidnext != stored.uidnext {
    return true;
  }
  if let (Some(server), Some(cached)) = (probe.highestmodseq, stored.highestmodseq) {
    return server != cached;
  }
  if probe.messages.is_some() && probe.messages != stored.server_exists {
    return true;
  }
  probe.unseen.is_some_and(|unseen| u64::from(unseen) != stored.unread)
}

/// Probes every mailbox on `session` and syncs the ones that changed.
pub(crate) async fn probe_pass(account: &Arc<MailAccount>, session: &mut Session) -> Result<ProbeOutcome, SyncError> {
  let gmail = session.capabilities().gmail();
  let (probed, method) = session.probe_mailboxes().await?;
  let probed: Vec<ProbedMailbox> = probed
    .into_iter()
    .filter(|p| convert::is_listed(&p.mailbox, gmail))
    .collect();
  let mut outcome = ProbeOutcome::default();
  let mut stored = blocking(account, |a| a.cache.read(|s| s.mailboxes())).await??;
  let listed: HashSet<&str> = probed.iter().map(|p| p.mailbox.name.as_str()).collect();
  let known: HashSet<&str> = stored.iter().map(|m| m.path.as_str()).collect();
  if listed != known {
    outcome.list_changed = true;
    // Roles and views come from a plain LIST: an extended LIST may leave special-use attributes out.
    let inputs: Vec<_> = session
      .list_mailboxes()
      .await?
      .iter()
      .filter(|mailbox| convert::is_listed(mailbox, gmail))
      .map(convert::mailbox_input)
      .collect();
    let keep: HashSet<String> = inputs.iter().map(|input| input.path.clone()).collect();
    stored = blocking(account, move |a| a.cache.write(|s| s.sync_mailboxes(&inputs))).await??;
    account.fresh.retain(&keep);
  }
  for ProbedMailbox { mailbox, status } in &probed {
    let Some(status) = status else {
      continue;
    };
    let Some(row) = stored.iter().find(|m| m.path == mailbox.name) else {
      continue;
    };
    let seen = account.fresh.counters(&row.path);
    if changed(row, seen.as_ref(), status) {
      sync_mailbox(account, session, row).await?;
      outcome.synced.push(row.path.clone());
    }
    account.fresh.checked(&row.path, Some(*status));
  }
  account.fresh.probed();
  let stats = blocking(account, |a| a.cache.write(|s| s.stats())).await??;
  account.status.set_synced(stats, now_utc());
  tracing::debug!(
    ?method,
    synced = outcome.synced.len(),
    list_changed = outcome.list_changed,
    "mailbox probe done"
  );
  Ok(outcome)
}

impl MailAccount {
  /// Before a read of the mailbox at `path`: when its last check is older than `read_freshness`, probes it on the
  /// on-demand session and syncs it when its counters moved, waiting at most `read_refresh_budget`. A refresh that
  /// runs out of budget keeps going in the background; the read answers from the cache either way.
  pub(crate) fn refresh_for_read(self: &Arc<Self>, path: &str) {
    if self.is_cancelled() || self.auth_failed() || self.fresh.is_fresh(path, self.tuning.read_freshness) {
      return;
    }
    if !self.fresh.begin_refresh(path) {
      return;
    }
    let account = self.clone();
    let owned = path.to_owned();
    let task = self.runtime.spawn(async move {
      if let Err(error) = refresh_one(&account, &owned).await {
        tracing::debug!(error = ?error, "mailbox refresh before a read failed; answering from the cache");
      }
      account.fresh.end_refresh(&owned);
    });
    let budget = self.tuning.read_refresh_budget;
    let waited = self
      .runtime
      .block_on(async move { tokio::time::timeout(budget, task).await });
    if waited.is_err() {
      tracing::debug!("mailbox refresh ran past its budget; it continues in the background");
    }
  }

  /// Before a read spanning several mailboxes: asks the sync task for a background probe when the last one is
  /// older than `read_freshness`. Never blocks.
  pub(crate) fn request_probe(&self) {
    self.fresh.request_probe(self.tuning.read_freshness);
  }

  /// [`Self::refresh_for_read`] for the mailbox a cached message is read from.
  pub(crate) fn refresh_for_message(self: &Arc<Self>, message_id: i64) {
    let Ok(detail) = self.message_detail(message_id) else {
      return;
    };
    if let Ok(location) = primary_location(&detail) {
      let path = location.mailbox_path.clone();
      self.refresh_for_read(&path);
    }
  }

  /// [`Self::refresh_for_read`] for the mailbox of a thread's newest message.
  pub(crate) fn refresh_for_thread(self: &Arc<Self>, thread_id: i64) {
    let Ok(Some(thread)) = self.read(|store| store.thread(thread_id)) else {
      return;
    };
    let path = thread
      .messages
      .iter()
      .max_by_key(|message| message.envelope.date)
      .and_then(|message| primary_location(message).ok())
      .map(|location| location.mailbox_path.clone());
    if let Some(path) = path {
      self.refresh_for_read(&path);
    }
  }
}

async fn refresh_one(account: &Arc<MailAccount>, path: &str) -> Result<(), SyncError> {
  let mut guard = match account.connected_session().await {
    Ok(guard) => guard,
    Err(error) => {
      tracing::debug!(code = error.code, "no on-demand connection for a mailbox refresh");
      return Ok(());
    }
  };
  let Some(session) = guard.as_mut() else {
    return Ok(());
  };
  let status = session.status(path).await?;
  let owned = path.to_owned();
  let Some(stored) = blocking(account, move |a| a.cache.read(|s| s.mailbox_by_path(&owned))).await?? else {
    return Ok(());
  };
  let seen = account.fresh.counters(path);
  if changed(&stored, seen.as_ref(), &status) {
    sync_mailbox(account, session, &stored).await?;
    let stats = blocking(account, |a| a.cache.write(|s| s.stats())).await??;
    account.status.set_counts(stats);
  }
  account.fresh.checked(path, Some(status));
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  fn stored() -> Mailbox {
    Mailbox {
      id: 1,
      path: "Archive".into(),
      delimiter: Some("/".into()),
      role: None,
      attributes: Vec::new(),
      uidvalidity: Some(7),
      uidnext: Some(10),
      highestmodseq: Some(50),
      server_exists: Some(9),
      last_sync_utc: None,
      total: 9,
      unread: 2,
    }
  }

  fn probe(highestmodseq: Option<u64>, unseen: u32) -> MailboxStatus {
    MailboxStatus {
      messages: Some(9),
      unseen: Some(unseen),
      uidnext: Some(10),
      uidvalidity: Some(7),
      highestmodseq,
    }
  }

  #[test]
  fn compares_against_the_cache_without_seen_counters() {
    assert!(!changed(&stored(), None, &probe(Some(50), 2)));
    assert!(changed(&stored(), None, &probe(Some(51), 2)));
    // HIGHESTMODSEQ decides when both sides have it.
    assert!(!changed(&stored(), None, &probe(Some(50), 5)));
    // Without it, UNSEEN and MESSAGES do.
    let mut plain = stored();
    plain.highestmodseq = None;
    assert!(!changed(&plain, None, &probe(None, 2)));
    assert!(changed(&plain, None, &probe(None, 3)));
    assert!(changed(
      &stored(),
      None,
      &MailboxStatus {
        uidnext: Some(11),
        ..probe(Some(50), 2)
      }
    ));
    assert!(changed(
      &stored(),
      None,
      &MailboxStatus {
        uidvalidity: Some(8),
        ..probe(Some(50), 2)
      }
    ));
  }

  #[test]
  fn seen_counters_win() {
    let seen = probe(None, 4);
    assert!(!changed(&stored(), Some(&seen), &probe(None, 4)));
    assert!(changed(&stored(), Some(&seen), &probe(None, 3)));
  }
}
