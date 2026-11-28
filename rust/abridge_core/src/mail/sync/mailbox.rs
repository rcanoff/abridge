//! Syncs one mailbox into the cache: QRESYNC when the server enabled it and the cache holds a complete previous
//! pass, otherwise UID/flag reconciliation. New messages are fetched newest first in chunks, each its own
//! transaction; HIGHESTMODSEQ and UIDNEXT are stored only by the last delta, so an interrupted pass is redone.

use std::collections::HashSet;
use std::sync::Arc;

use abridge_mail_content::Limits;
use abridge_mail_net::imap::{QresyncState, UidSet};
use abridge_mail_store::{Mailbox, SyncDelta};

use super::{SyncError, blocking};
use crate::mail::account::MailAccount;
use crate::mail::convert;
use crate::mail::transport::Session;

/// What a mailbox sync found.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct MailboxOutcome {
  /// Messages added.
  pub(crate) added: usize,
  /// Locations removed (expunged or moved away).
  pub(crate) removed: usize,
  /// Whether the server's UIDVALIDITY changed and the mailbox was refilled.
  pub(crate) reset: bool,
  /// Whether QRESYNC answered the delta.
  pub(crate) resynced: bool,
}

/// Syncs one mailbox (one mailbox of the account at a time, whichever session asks) and records it as checked.
pub(crate) async fn sync_mailbox(
  account: &Arc<MailAccount>,
  session: &mut Session,
  mailbox: &Mailbox,
) -> Result<MailboxOutcome, SyncError> {
  let _gate = account.fresh.gate.lock().await;
  let outcome = sync_mailbox_now(account, session, mailbox).await?;
  account.fresh.checked(&mailbox.path, None);
  Ok(outcome)
}

async fn sync_mailbox_now(
  account: &Arc<MailAccount>,
  session: &mut Session,
  mailbox: &Mailbox,
) -> Result<MailboxOutcome, SyncError> {
  let qresync = match (mailbox.uidvalidity, mailbox.highestmodseq, mailbox.uidnext) {
    (Some(uidvalidity), Some(highestmodseq), Some(_)) if session.qresync_enabled() => Some(QresyncState {
      uidvalidity,
      highestmodseq,
      known_uids: None,
    }),
    _ => None,
  };
  let selected = session.select(&mailbox.path, qresync.as_ref()).await?;
  let same_validity = mailbox.uidvalidity == Some(selected.uidvalidity);
  let mut first = SyncDelta {
    uidvalidity: selected.uidvalidity,
    ..SyncDelta::default()
  };
  let mut new_uids: Vec<u32>;
  if selected.resynced {
    first.vanished = selected.vanished.iter().collect();
    first.flag_changes = selected.changed_flags.iter().map(convert::flag_change).collect();
    let from = mailbox.uidnext.unwrap_or(1).max(1);
    new_uids = if selected.uidnext.is_some_and(|next| next <= from) {
      Vec::new()
    } else {
      session.uid_list().await?.iter().filter(|uid| *uid >= from).collect()
    };
    let mailbox_id = mailbox.id;
    let known: HashSet<u32> = blocking(account, move |a| a.cache.write(|s| s.known_uids(mailbox_id)))
      .await??
      .into_iter()
      .collect();
    new_uids.retain(|uid| !known.contains(uid));
  } else {
    let all: Vec<u32> = session.uid_list().await?.iter().collect();
    let mailbox_id = mailbox.id;
    let known: HashSet<u32> = if same_validity {
      blocking(account, move |a| a.cache.write(|s| s.known_uids(mailbox_id)))
        .await??
        .into_iter()
        .collect()
    } else {
      HashSet::new()
    };
    new_uids = all.iter().copied().filter(|uid| !known.contains(uid)).collect();
    let present: Vec<u32> = all.iter().copied().filter(|uid| known.contains(uid)).collect();
    if !present.is_empty() {
      let since = mailbox.highestmodseq.filter(|_| same_validity);
      let changes = session.fetch_flags(&UidSet::from_uids(present), since).await?;
      first.flag_changes = changes.updates.iter().map(convert::flag_change).collect();
      first.vanished = changes.vanished.iter().collect();
    }
    first.all_uids = Some(all);
  }

  let mailbox_id = mailbox.id;
  let applied = blocking(account, move |a| a.cache.write(|s| s.apply_delta(mailbox_id, &first))).await??;
  let mut outcome = MailboxOutcome {
    removed: applied.removed,
    reset: applied.uidvalidity_reset,
    resynced: selected.resynced,
    ..MailboxOutcome::default()
  };

  new_uids.sort_unstable_by(|a, b| b.cmp(a));
  let chunk = account.tuning.metadata_chunk.max(1);
  for uids in new_uids.chunks(chunk) {
    let metadata = session
      .fetch_metadata(&UidSet::from_uids(uids.iter().copied()), None)
      .await?;
    let uidvalidity = selected.uidvalidity;
    let added = blocking(account, move |a| {
      let limits = Limits::default();
      let delta = SyncDelta {
        uidvalidity,
        new_messages: metadata
          .iter()
          .map(|meta| convert::new_message(meta, &limits))
          .collect(),
        ..SyncDelta::default()
      };
      a.cache.write(|s| {
        let applied = s.apply_delta(mailbox_id, &delta)?;
        // File names and types are searchable and filterable before bodies are fetched.
        for (uid, message_id) in &applied.messages {
          if let Some(structure) = metadata
            .iter()
            .find(|meta| meta.uid == *uid)
            .and_then(|meta| meta.structure.as_ref())
          {
            s.plan_attachments(*message_id, &convert::planned_attachments(structure, &limits))?;
          }
        }
        Ok(applied)
      })
    })
    .await??;
    outcome.added += added.messages.len();
  }

  let last = SyncDelta {
    uidvalidity: selected.uidvalidity,
    uidnext: selected.uidnext,
    highestmodseq: selected.highestmodseq,
    exists: Some(selected.exists),
    ..SyncDelta::default()
  };
  blocking(account, move |a| a.cache.write(|s| s.apply_delta(mailbox_id, &last))).await??;
  tracing::debug!(
    added = outcome.added,
    removed = outcome.removed,
    reset = outcome.reset,
    resynced = outcome.resynced,
    "mailbox synced"
  );
  Ok(outcome)
}
