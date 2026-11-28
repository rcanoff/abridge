//! Syncs one mailbox into the cache: QRESYNC when the server enabled it and the cache holds a complete previous
//! pass, otherwise UID/flag reconciliation. New messages are fetched newest first in chunks, each its own
//! transaction; HIGHESTMODSEQ and UIDNEXT are stored only by the last delta, so an interrupted pass is redone.

use std::collections::HashSet;
use std::sync::Arc;

use abridge_mail_content::Limits;
use abridge_mail_net::imap::{MessageMetadata, QresyncState, UidSet};
use abridge_mail_store::{KnownLocation, Mailbox, MailboxRole, SyncDelta};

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
  outcome.added += fetch_new(account, session, mailbox, selected.uidvalidity, &new_uids).await?;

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

/// New UIDs this many or more go through the two-step fetch (headers, then BODYSTRUCTURE only for unknown
/// messages); fewer are fetched whole, where the extra round trip would cost more than it saves.
const KNOWN_CHECK_MIN: usize = 20;

/// Fetches and stores the metadata of `new_uids` (newest first), in chunks. Returns how many locations were added.
///
/// - Gmail, any mailbox but All Mail, once the cache holds messages: a light fetch (`UID FLAGS X-GM-MSGID`) maps
///   each UID onto the message already known by its Gmail id; only unknown ids get full metadata.
/// - Other servers, bulk loads once the cache holds messages: headers without BODYSTRUCTURE first; messages already
///   known by Message-ID from another mailbox just gain a location, the rest get their BODYSTRUCTURE.
/// - Otherwise (first mailbox, All Mail, small deltas): full metadata in one command per chunk.
async fn fetch_new(
  account: &Arc<MailAccount>,
  session: &mut Session,
  mailbox: &Mailbox,
  uidvalidity: u32,
  new_uids: &[u32],
) -> Result<usize, SyncError> {
  if new_uids.is_empty() {
    return Ok(0);
  }
  let cached = blocking(account, |a| a.cache.read(|s| s.stats())).await??.message_count > 0;
  let gmail = session.capabilities().gmail();
  // All Mail's initial load is all new messages: full metadata. Its later deltas are mostly mail already seen in
  // INBOX or Sent, so they take the light path too.
  let light = gmail && cached && (mailbox.role != Some(MailboxRole::AllMail) || new_uids.len() < KNOWN_CHECK_MIN);
  let two_step = !gmail && cached && new_uids.len() >= KNOWN_CHECK_MIN;
  let mailbox_id = mailbox.id;
  let mut added = 0;
  for uids in new_uids.chunks(account.tuning.metadata_chunk.max(1)) {
    let set = UidSet::from_uids(uids.iter().copied());
    let metadata = if light {
      let items: Vec<KnownLocation> = session
        .fetch_gmail_ids(&set)
        .await?
        .into_iter()
        .map(|entry| KnownLocation {
          uid: entry.uid,
          modseq: entry.modseq,
          flags: convert::store_flags(&entry.flags),
          gm_msgid: entry.gm_msgid,
        })
        .collect();
      let attached = items.len();
      let unknown = blocking(account, move |a| a.cache.write(|s| s.attach_known(mailbox_id, &items))).await??;
      added += attached - unknown.len();
      if unknown.is_empty() {
        continue;
      }
      session.fetch_metadata(&UidSet::from_uids(unknown), None).await?
    } else if two_step {
      let fetched = session.fetch_metadata_with(&set, None, false).await?;
      let (mut metadata, ids) = blocking(account, move |_| {
        let limits = Limits::default();
        let ids: Vec<(u32, Option<String>)> = fetched
          .iter()
          .map(|meta| (meta.uid, convert::new_message(meta, &limits).envelope.message_id))
          .collect();
        (fetched, ids)
      })
      .await?;
      let raw: Vec<String> = ids.iter().filter_map(|(_, id)| id.clone()).collect();
      let known = blocking(account, move |a| a.cache.read(|s| s.known_message_ids(&raw))).await??;
      let needing = UidSet::from_uids(
        ids
          .iter()
          .filter(|(_, id)| id.as_ref().is_none_or(|id| !known.contains(id)))
          .map(|(uid, _)| *uid),
      );
      if !needing.is_empty() {
        let structures = session.fetch_structures(&needing).await?;
        for (uid, structure) in structures {
          if let Some(meta) = metadata.iter_mut().find(|meta| meta.uid == uid) {
            meta.structure = structure;
          }
        }
      }
      metadata
    } else {
      session.fetch_metadata(&set, None).await?
    };
    added += apply_metadata(account, mailbox_id, uidvalidity, metadata).await?;
  }
  Ok(added)
}

/// Stores fetched metadata as new messages, listing each new message's attachments from its BODYSTRUCTURE so file
/// names are searchable before bodies are fetched.
async fn apply_metadata(
  account: &Arc<MailAccount>,
  mailbox_id: i64,
  uidvalidity: u32,
  metadata: Vec<MessageMetadata>,
) -> Result<usize, SyncError> {
  let applied = blocking(account, move |a| {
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
  Ok(applied.messages.len())
}
