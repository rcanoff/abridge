//! Transaction-scoped writes. Each call is one transaction that also updates thread rows and the FTS index.

use std::collections::{BTreeSet, HashSet};
use std::fmt::Write as _;

use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::error::{StoreError, StoreResult};
use crate::fts;
use crate::model::{
  AttachmentInput, BodyState, DeltaOutcome, FlagChange, FlagEdit, Flags, KnownLocation, Location, Mailbox,
  MailboxInput, NewMessage, SyncDelta,
};
use crate::rows::{self, load_mailbox, to_db_u64};
use crate::store::{Store, now_utc};
use crate::subject::{message_id_key, normalize_subject};
use crate::threading;

/// Rows a transaction touched; [`Dirty::flush`] brings orphan marks, the FTS index, and thread rows up to date.
#[derive(Debug, Default)]
pub(crate) struct Dirty {
  /// Messages whose locations changed.
  pub(crate) messages: BTreeSet<i64>,
  /// Messages whose indexed text changed.
  pub(crate) fts: BTreeSet<i64>,
  /// Threads whose rows must be recomputed.
  pub(crate) threads: BTreeSet<i64>,
}

impl Dirty {
  pub(crate) fn flush(self, conn: &Connection) -> StoreResult<()> {
    let Self {
      messages,
      fts,
      mut threads,
    } = self;
    let now = now_utc();
    let mut orphan = conn.prepare_cached(
      "UPDATE messages SET orphaned_at = CASE \
         WHEN EXISTS (SELECT 1 FROM locations WHERE message_id = ?1) THEN NULL \
         ELSE coalesce(orphaned_at, ?2) END \
       WHERE id = ?1 RETURNING thread_id",
    )?;
    for message in messages {
      if let Some(thread) = orphan
        .query_row(params![message, now], |row| row.get::<_, i64>(0))
        .optional()?
      {
        threads.insert(thread);
      }
    }
    for message in fts {
      fts::reindex(conn, message)?;
    }
    for thread in threads {
      threading::refresh(conn, thread)?;
    }
    Ok(())
  }
}

/// One location move: the UID in the source mailbox and, when the server reported it (`UIDPLUS`), the UID in the
/// destination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocationMove {
  /// UID in the source mailbox.
  pub uid: u32,
  /// UID in the destination, when known. Without it the message keeps its row (orphaned until the destination's
  /// next sync finds it by identity).
  pub new_uid: Option<u32>,
}

/// Result of reserving a live draft before attempting SMTP submission.
pub enum DraftClaim {
  /// Restore the previous value only on a definite SMTP rejection.
  Reserved {
    key: String,
    previous: Option<String>,
  },
  Changed,
  Sent,
  Unconfirmed,
}

/// Digest of a draft with its final line endings counted as one: iCloud stores an appended message with another
/// CRLF after it.
fn draft_digest(bytes: &[u8]) -> String {
  let end = bytes
    .iter()
    .rposition(|byte| !matches!(byte, b'\r' | b'\n'))
    .map_or(0, |last| last + 1);
  let content = bytes.get(..end).unwrap_or_default();
  let mut digest = String::with_capacity(64);
  for byte in Sha256::new().chain_update(content).chain_update(b"\r\n").finalize() {
    let _ = write!(digest, "{byte:02x}");
  }
  digest
}

impl Store {
  /// Upserts a full `LIST` result and removes mailboxes the server no longer has (their messages keep their rows
  /// as orphans until [`Store::purge_orphans`], so a message seen again elsewhere keeps its identifier).
  ///
  /// # Errors
  /// Database errors.
  pub fn sync_mailboxes(&mut self, mailboxes: &[MailboxInput]) -> StoreResult<Vec<Mailbox>> {
    let tx = self.conn.transaction()?;
    let mut dirty = Dirty::default();
    let keep: HashSet<&str> = mailboxes.iter().map(|mailbox| mailbox.path.as_str()).collect();
    let stale = tx
      .prepare("SELECT id, path FROM mailboxes")?
      .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))?
      .collect::<rusqlite::Result<Vec<_>>>()?
      .into_iter()
      .filter(|(_, path)| !keep.contains(path.as_str()))
      .map(|(id, _)| id)
      .collect::<Vec<_>>();
    for id in stale {
      remove_all_locations(&tx, &mut dirty, id)?;
      tx.execute("DELETE FROM mailboxes WHERE id = ?1", params![id])?;
    }
    let mut ids = Vec::with_capacity(mailboxes.len());
    for mailbox in mailboxes {
      ids.push(upsert_mailbox_row(&tx, mailbox)?);
    }
    dirty.flush(&tx)?;
    let mut stored = Vec::with_capacity(ids.len());
    for id in ids {
      stored.extend(load_mailbox(&tx, id)?);
    }
    tx.commit()?;
    Ok(stored)
  }

  /// Inserts or updates one mailbox (for example after creating Drafts).
  ///
  /// # Errors
  /// Database errors.
  pub fn upsert_mailbox(&mut self, mailbox: &MailboxInput) -> StoreResult<Mailbox> {
    let tx = self.conn.transaction()?;
    let id = upsert_mailbox_row(&tx, mailbox)?;
    let stored = load_mailbox(&tx, id)?.ok_or(StoreError::NotFound { kind: "mailbox", id })?;
    tx.commit()?;
    Ok(stored)
  }

  /// Applies one mailbox's sync delta in one transaction: a `UIDVALIDITY` change drops every location first, then
  /// vanished UIDs, reconciliation against `all_uids`, flag changes, and new messages are applied, and the
  /// mailbox's `UIDVALIDITY`/`UIDNEXT`/`HIGHESTMODSEQ`/`EXISTS` are stored.
  ///
  /// A new message matching a known message by identity (`Message-ID`, else a content hash) reuses its row, so a
  /// moved message keeps its identifier.
  ///
  /// # Errors
  /// [`StoreError::NotFound`] for an unknown mailbox; database errors.
  pub fn apply_delta(&mut self, mailbox_id: i64, delta: &SyncDelta) -> StoreResult<DeltaOutcome> {
    let tx = self.conn.transaction()?;
    let mut dirty = Dirty::default();
    let stored = tx
      .prepare_cached("SELECT uidvalidity, role IS 'drafts' FROM mailboxes WHERE id = ?1")?
      .query_row(params![mailbox_id], |row| {
        Ok((row.get::<_, Option<i64>>(0)?, row.get::<_, bool>(1)?))
      })
      .optional()?;
    let Some((stored_validity, drafts)) = stored else {
      return Err(StoreError::NotFound {
        kind: "mailbox",
        id: mailbox_id,
      });
    };
    let mut outcome = DeltaOutcome::default();
    if stored_validity.is_some_and(|stored| stored != i64::from(delta.uidvalidity)) {
      outcome.uidvalidity_reset = true;
      outcome.removed += remove_all_locations(&tx, &mut dirty, mailbox_id)?;
      tx.execute(
        "UPDATE mailboxes SET highestmodseq = NULL WHERE id = ?1",
        params![mailbox_id],
      )?;
      tracing::info!(
        mailbox_id,
        "UIDVALIDITY changed; dropped the mailbox's cached locations"
      );
    }
    outcome.removed += remove_locations_in(&tx, &mut dirty, mailbox_id, &delta.vanished)?;
    if let Some(all) = &delta.all_uids {
      let present: HashSet<u32> = all.iter().copied().collect();
      let gone: Vec<u32> = known_uids(&tx, mailbox_id)?
        .into_iter()
        .filter(|uid| !present.contains(uid))
        .collect();
      outcome.removed += remove_locations_in(&tx, &mut dirty, mailbox_id, &gone)?;
    }
    outcome.flags_updated += set_flags_in(&tx, &mut dirty, mailbox_id, &delta.flag_changes)?;
    for message in &delta.new_messages {
      let (id, created) = add_location(&tx, &mut dirty, mailbox_id, message)?;
      if drafts {
        // An IMAP edit is a new UID, even if the client kept the same Message-ID and byte count.
        // Keep the first version bound to the cached review; never refresh it on a replacement.
        // A pre-guard cache row reused for a different UID has no trustworthy review of this copy.
        // Gmail's immutable X-GM-MSGID, unlike a Message-ID header, identifies the same bytes across labels.
        let version = if created || message.gm_msgid.is_some() {
          format!("uid:{mailbox_id}:{}:{}", delta.uidvalidity, message.uid)
        } else {
          "changed".to_owned()
        };
        tx.prepare_cached(
          "INSERT INTO sync_state (key, value) SELECT 'draft:' || identity, ?2 FROM messages WHERE id = ?1 \
           ON CONFLICT(key) DO NOTHING",
        )?
        .execute(params![id, version])?;
      }
      outcome.created += usize::from(created);
      outcome.messages.push((message.uid, id));
    }
    tx.prepare_cached(
      "UPDATE mailboxes SET uidvalidity = ?2, uidnext = coalesce(?3, uidnext), \
         highestmodseq = coalesce(?4, highestmodseq), server_exists = coalesce(?5, server_exists), \
         last_sync_utc = ?6 WHERE id = ?1",
    )?
    .execute(params![
      mailbox_id,
      delta.uidvalidity,
      delta.uidnext,
      to_db_u64(delta.highestmodseq),
      delta.exists,
      now_utc()
    ])?;
    dirty.flush(&tx)?;
    tx.commit()?;
    Ok(outcome)
  }

  /// Lists a message's attachments from its `BODYSTRUCTURE` before the body is fetched, so file names are searchable
  /// and kind filters work from metadata. Only for messages whose body is not cached (a cached body already lists
  /// them); existing rows are kept. Reindexes the message.
  ///
  /// # Errors
  /// Database errors.
  pub fn plan_attachments(&mut self, message_id: i64, attachments: &[AttachmentInput]) -> StoreResult<()> {
    if attachments.is_empty() {
      return Ok(());
    }
    let tx = self.conn.transaction()?;
    let missing = tx
      .prepare_cached("SELECT 1 FROM messages WHERE id = ?1 AND body_state = ?2")?
      .query_row(params![message_id, BodyState::Missing.to_db()], |_| Ok(()))
      .optional()?
      .is_some();
    if !missing {
      return Ok(());
    }
    {
      let mut insert = tx.prepare_cached(
        "INSERT INTO attachments (message_id, part_path, filename, mime_type, size, content_id, inline) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT (message_id, part_path) DO NOTHING",
      )?;
      for attachment in attachments {
        insert.execute(params![
          message_id,
          attachment.part_path,
          attachment.filename,
          attachment.mime_type,
          to_db_u64(attachment.size),
          attachment.content_id.as_deref().and_then(message_id_key),
          attachment.inline,
        ])?;
      }
    }
    let mut dirty = Dirty::default();
    dirty.fts.insert(message_id);
    dirty.flush(&tx)?;
    tx.commit()?;
    Ok(())
  }

  /// Marks a message's body as failed so [`Store::messages_needing_body`] skips it.
  ///
  /// # Errors
  /// [`StoreError::NotFound`]; database errors.
  pub fn mark_body_failed(&mut self, message_id: i64) -> StoreResult<()> {
    let updated = self.conn.execute(
      "UPDATE messages SET body_state = ?2 WHERE id = ?1 AND body_state = ?3",
      params![message_id, BodyState::Failed.to_db(), BodyState::Missing.to_db()],
    )?;
    if updated == 0 && !self.message_exists(message_id)? {
      return Err(StoreError::NotFound {
        kind: "message",
        id: message_id,
      });
    }
    Ok(())
  }

  /// Caches an attachment's decoded bytes; its size becomes their exact length.
  ///
  /// # Errors
  /// [`StoreError::NotFound`]; database errors.
  pub fn set_attachment_bytes(&mut self, attachment_id: i64, bytes: &[u8]) -> StoreResult<()> {
    let updated = self.conn.execute(
      "UPDATE attachments SET bytes = ?2, size = ?3 WHERE id = ?1",
      params![attachment_id, bytes, i64::try_from(bytes.len()).unwrap_or(i64::MAX)],
    )?;
    if updated == 0 {
      return Err(StoreError::NotFound {
        kind: "attachment",
        id: attachment_id,
      });
    }
    Ok(())
  }

  /// Caches an attachment's extracted text and reindexes its message.
  ///
  /// # Errors
  /// [`StoreError::NotFound`]; database errors.
  pub fn set_attachment_text(&mut self, attachment_id: i64, text: &str) -> StoreResult<()> {
    let tx = self.conn.transaction()?;
    let message: Option<i64> = tx
      .prepare_cached("UPDATE attachments SET extracted_text = ?2 WHERE id = ?1 RETURNING message_id")?
      .query_row(params![attachment_id, text], |row| row.get(0))
      .optional()?;
    let Some(message) = message else {
      return Err(StoreError::NotFound {
        kind: "attachment",
        id: attachment_id,
      });
    };
    fts::reindex(&tx, message)?;
    tx.commit()?;
    Ok(())
  }

  /// Replaces the flags of known UIDs (unknown UIDs are ignored). Returns how many locations matched.
  ///
  /// # Errors
  /// Database errors.
  pub fn set_flags(&mut self, mailbox_id: i64, changes: &[FlagChange]) -> StoreResult<usize> {
    let tx = self.conn.transaction()?;
    let mut dirty = Dirty::default();
    let updated = set_flags_in(&tx, &mut dirty, mailbox_id, changes)?;
    dirty.flush(&tx)?;
    tx.commit()?;
    Ok(updated)
  }

  /// Applies a partial flag edit to known UIDs (after the server accepted the `STORE`). Returns how many matched.
  ///
  /// # Errors
  /// Database errors.
  pub fn edit_flags(&mut self, mailbox_id: i64, uids: &[u32], edit: FlagEdit) -> StoreResult<usize> {
    let tx = self.conn.transaction()?;
    let mut dirty = Dirty::default();
    let mut changes = Vec::with_capacity(uids.len());
    {
      let mut current = tx.prepare_cached(
        "SELECT seen, flagged, answered, draft, deleted FROM locations WHERE mailbox_id = ?1 AND uid = ?2",
      )?;
      for &uid in uids {
        if let Some(flags) = current
          .query_row(params![mailbox_id, uid], |row| rows::flags_at(row, 0))
          .optional()?
        {
          changes.push(FlagChange {
            uid,
            modseq: None,
            flags: edit.apply(flags),
          });
        }
      }
    }
    let updated = set_flags_in(&tx, &mut dirty, mailbox_id, &changes)?;
    dirty.flush(&tx)?;
    tx.commit()?;
    Ok(updated)
  }

  /// Moves locations between mailboxes after the server's `MOVE`; the message rows (and identifiers) stay.
  /// Returns how many source locations were found.
  ///
  /// # Errors
  /// [`StoreError::NotFound`] for an unknown destination; database errors.
  pub fn move_locations(&mut self, from_mailbox: i64, to_mailbox: i64, moves: &[LocationMove]) -> StoreResult<usize> {
    let tx = self.conn.transaction()?;
    if load_mailbox(&tx, to_mailbox)?.is_none() {
      return Err(StoreError::NotFound {
        kind: "mailbox",
        id: to_mailbox,
      });
    }
    let mut dirty = Dirty::default();
    let mut moved = 0;
    {
      let mut take = tx.prepare_cached(
        "DELETE FROM locations WHERE mailbox_id = ?1 AND uid = ?2 \
         RETURNING message_id, seen, flagged, answered, draft, deleted",
      )?;
      let mut put = tx.prepare_cached(
        "INSERT OR REPLACE INTO locations (mailbox_id, uid, message_id, modseq, seen, flagged, answered, draft, \
           deleted) VALUES (?1, ?2, ?3, NULL, ?4, ?5, ?6, ?7, ?8)",
      )?;
      for entry in moves {
        let Some((message, flags)) = take
          .query_row(params![from_mailbox, entry.uid], |row| {
            Ok((row.get::<_, i64>(0)?, rows::flags_at(row, 1)?))
          })
          .optional()?
        else {
          continue;
        };
        moved += 1;
        dirty.messages.insert(message);
        if let Some(new_uid) = entry.new_uid {
          put.execute(params![
            to_mailbox,
            new_uid,
            message,
            flags.seen,
            flags.flagged,
            flags.answered,
            flags.draft,
            flags.deleted
          ])?;
        }
      }
    }
    dirty.flush(&tx)?;
    tx.commit()?;
    Ok(moved)
  }

  /// Removes locations (after `EXPUNGE`). Returns how many were removed.
  ///
  /// # Errors
  /// Database errors.
  pub fn remove_locations(&mut self, mailbox_id: i64, uids: &[u32]) -> StoreResult<usize> {
    let tx = self.conn.transaction()?;
    let mut dirty = Dirty::default();
    let removed = remove_locations_in(&tx, &mut dirty, mailbox_id, uids)?;
    dirty.flush(&tx)?;
    tx.commit()?;
    Ok(removed)
  }

  /// Adds locations in `mailbox_id` for messages already cached under their Gmail id (`X-GM-MSGID`): a label's light
  /// sync. A UID already located here only takes the new flags. Returns the UIDs whose Gmail id is not cached yet;
  /// fetch their full metadata and apply them as new messages.
  ///
  /// # Errors
  /// Database errors.
  pub fn attach_known(&mut self, mailbox_id: i64, items: &[KnownLocation]) -> StoreResult<Vec<u32>> {
    let tx = self.conn.transaction()?;
    let mut dirty = Dirty::default();
    let mut unknown = Vec::new();
    for item in items {
      let changed = FlagChange {
        uid: item.uid,
        modseq: item.modseq,
        flags: item.flags,
      };
      let located: Option<i64> = tx
        .prepare_cached("SELECT message_id FROM locations WHERE mailbox_id = ?1 AND uid = ?2")?
        .query_row(params![mailbox_id, item.uid], |row| row.get(0))
        .optional()?;
      if located.is_some() {
        set_flags_in(&tx, &mut dirty, mailbox_id, &[changed])?;
        continue;
      }
      let known: Option<i64> = tx
        .prepare_cached("SELECT id FROM messages WHERE identity = ?1")?
        .query_row(params![gmail_identity(item.gm_msgid)], |row| row.get(0))
        .optional()?;
      let Some(message_id) = known else {
        unknown.push(item.uid);
        continue;
      };
      insert_location(&tx, mailbox_id, item.uid, message_id, item.modseq, item.flags)?;
      dirty.messages.insert(message_id);
    }
    dirty.flush(&tx)?;
    tx.commit()?;
    Ok(unknown)
  }

  /// Which of `message_ids` (raw `Message-ID` values) are cached messages already, so a mailbox sync can skip
  /// their `BODYSTRUCTURE`: their bodies come from the row that is already there.
  ///
  /// # Errors
  /// Database errors.
  pub fn known_message_ids(&self, message_ids: &[String]) -> StoreResult<HashSet<String>> {
    let mut lookup = self.conn.prepare_cached("SELECT 1 FROM messages WHERE identity = ?1")?;
    let mut known = HashSet::new();
    for raw in message_ids {
      if let Some(key) = message_id_key(raw)
        && lookup.exists(params![format!("mid:{key}")])?
      {
        known.insert(raw.clone());
      }
    }
    Ok(known)
  }

  /// Deletes messages that have had no location since before `orphaned_before` (Unix seconds), with their
  /// addresses, attachments, and index rows. Run it after a complete sync pass. Returns how many were deleted.
  ///
  /// # Errors
  /// Database errors.
  pub fn purge_orphans(&mut self, orphaned_before: i64) -> StoreResult<usize> {
    let tx = self.conn.transaction()?;
    let doomed = tx
      .prepare_cached(
        "SELECT id, thread_id FROM messages WHERE orphaned_at IS NOT NULL AND orphaned_at < ?1 \
         AND NOT EXISTS (SELECT 1 FROM locations WHERE message_id = messages.id)",
      )?
      .query_map(params![orphaned_before], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
      })?
      .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut dirty = Dirty::default();
    for &(message, thread) in &doomed {
      tx.prepare_cached("DELETE FROM message_fts WHERE rowid = ?1")?
        .execute(params![message])?;
      tx.prepare_cached("DELETE FROM messages WHERE id = ?1")?
        .execute(params![message])?;
      dirty.threads.insert(thread);
    }
    dirty.flush(&tx)?;
    tx.commit()?;
    Ok(doomed.len())
  }

  /// Replaces the account owner's own addresses. Threading never treats them as the participant two threads share,
  /// so replies with a common subject from different correspondents stay apart. Set them each time the store opens.
  ///
  /// # Errors
  /// Database errors.
  pub fn set_owner_addresses(&mut self, addresses: &[String]) -> StoreResult<()> {
    let tx = self.conn.transaction()?;
    threading::set_owner_addresses(&tx, addresses)?;
    tx.commit()?;
    Ok(())
  }

  /// Bind a newly saved draft to its reviewed bytes. An IMAP replacement can reuse the Message-ID.
  ///
  /// # Errors
  /// Database errors.
  pub fn remember_draft(&mut self, message_id: i64, bytes: &[u8]) -> StoreResult<()> {
    self.conn.execute(
      "INSERT INTO sync_state (key, value) SELECT 'draft:' || identity, ?2 FROM messages WHERE id = ?1 \
       ON CONFLICT(key) DO UPDATE SET value = excluded.value WHERE sync_state.value LIKE 'uid:%'",
      params![message_id, draft_digest(bytes)],
    )?;
    Ok(())
  }

  /// Check the exact cached location and durably reserve the message's identity, not its reusable row ID.
  /// A crash or cancellation after this commit must look like an uncertain submission on restart.
  ///
  /// # Errors
  /// Database errors.
  pub fn claim_draft(&mut self, message_id: i64, location: &Location, bytes: &[u8]) -> StoreResult<DraftClaim> {
    let tx = self
      .conn
      .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let found = tx
      .query_row(
        "SELECT 'draft:' || m.identity, s.value, m.size FROM messages m \
       JOIN locations l ON l.message_id = m.id JOIN mailboxes b ON b.id = l.mailbox_id \
       LEFT JOIN sync_state s ON s.key = 'draft:' || m.identity \
       WHERE m.id = ?1 AND b.id = ?2 AND b.path = ?3 AND b.uidvalidity = ?4 AND l.uid = ?5 \
         AND b.role = 'drafts' AND l.deleted = 0",
        params![
          message_id,
          location.mailbox_id,
          location.mailbox_path,
          location.uidvalidity,
          location.uid
        ],
        |row| {
          Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, Option<i64>>(2)?,
          ))
        },
      )
      .optional()?;
    let Some((key, previous, size)) = found else {
      return Ok(DraftClaim::Changed);
    };
    let resized = size.is_some_and(|size| u64::try_from(size) != Ok(bytes.len() as u64));
    match previous.as_deref() {
      // Without a digest of the bytes, the size the server reported stands in for one.
      None if resized => return Ok(DraftClaim::Changed),
      Some("sent") => return Ok(DraftClaim::Sent),
      Some("unconfirmed") => return Ok(DraftClaim::Unconfirmed),
      Some("changed") => return Ok(DraftClaim::Changed),
      Some(version) if version.starts_with("uid:") => {
        let current = format!(
          "uid:{}:{}:{}",
          location.mailbox_id,
          location.uidvalidity.unwrap_or_default(),
          location.uid
        );
        if resized || current != version {
          return Ok(DraftClaim::Changed);
        }
      }
      Some(digest) if digest != draft_digest(bytes) => return Ok(DraftClaim::Changed),
      _ => {}
    }
    tx.execute(
      "INSERT OR REPLACE INTO sync_state (key, value) VALUES (?1, 'unconfirmed')",
      params![key],
    )?;
    tx.commit()?;
    Ok(DraftClaim::Reserved { key, previous })
  }

  /// Stores a sync-state value under `key`.
  ///
  /// # Errors
  /// Database errors.
  pub fn set_sync_value(&mut self, key: &str, value: &str) -> StoreResult<()> {
    self.conn.execute(
      "INSERT OR REPLACE INTO sync_state (key, value) VALUES (?1, ?2)",
      params![key, value],
    )?;
    Ok(())
  }

  /// Removes a sync-state value.
  ///
  /// # Errors
  /// Database errors.
  pub fn delete_sync_value(&mut self, key: &str) -> StoreResult<()> {
    self
      .conn
      .execute("DELETE FROM sync_state WHERE key = ?1", params![key])?;
    Ok(())
  }

  /// Queues a local operation for the sync engine. Returns its row id.
  ///
  /// # Errors
  /// Database errors.
  pub fn enqueue_operation(&mut self, kind: &str, payload: &[u8]) -> StoreResult<i64> {
    self.conn.execute(
      "INSERT INTO pending_operations (kind, payload, created_at) VALUES (?1, ?2, ?3)",
      params![kind, payload, now_utc()],
    )?;
    Ok(self.conn.last_insert_rowid())
  }

  /// Records a failed attempt and when to retry.
  ///
  /// # Errors
  /// [`StoreError::NotFound`]; database errors.
  pub fn record_operation_failure(&mut self, id: i64, error: &str, retry_at: i64) -> StoreResult<()> {
    let updated = self.conn.execute(
      "UPDATE pending_operations SET attempts = attempts + 1, last_error = ?2, next_attempt_at = ?3 WHERE id = ?1",
      params![id, error, retry_at],
    )?;
    if updated == 0 {
      return Err(StoreError::NotFound { kind: "operation", id });
    }
    Ok(())
  }

  /// Removes a finished (or abandoned) operation.
  ///
  /// # Errors
  /// Database errors.
  pub fn complete_operation(&mut self, id: i64) -> StoreResult<()> {
    self
      .conn
      .execute("DELETE FROM pending_operations WHERE id = ?1", params![id])?;
    Ok(())
  }

  pub(crate) fn message_exists(&self, id: i64) -> StoreResult<bool> {
    Ok(
      self
        .conn
        .prepare_cached("SELECT 1 FROM messages WHERE id = ?1")?
        .query_row(params![id], |_| Ok(()))
        .optional()?
        .is_some(),
    )
  }
}

fn upsert_mailbox_row(conn: &Connection, mailbox: &MailboxInput) -> StoreResult<i64> {
  if mailbox.path.is_empty() {
    return Err(StoreError::InvalidInput("a mailbox path cannot be empty".to_owned()));
  }
  let id = conn
    .prepare_cached(
      "INSERT INTO mailboxes (path, delimiter, role, attributes) VALUES (?1, ?2, ?3, ?4) \
       ON CONFLICT (path) DO UPDATE SET delimiter = excluded.delimiter, role = excluded.role, \
         attributes = excluded.attributes RETURNING id",
    )?
    .query_row(
      params![
        mailbox.path,
        mailbox.delimiter,
        mailbox.role.map(|role| role.as_str()),
        mailbox.attributes.join(" ")
      ],
      |row| row.get(0),
    )?;
  Ok(id)
}

pub(crate) fn known_uids(conn: &Connection, mailbox_id: i64) -> StoreResult<Vec<u32>> {
  let uids = conn
    .prepare_cached("SELECT uid FROM locations WHERE mailbox_id = ?1 ORDER BY uid")?
    .query_map(params![mailbox_id], |row| row.get::<_, u32>(0))?
    .collect::<rusqlite::Result<Vec<_>>>()?;
  Ok(uids)
}

fn remove_all_locations(conn: &Connection, dirty: &mut Dirty, mailbox_id: i64) -> StoreResult<usize> {
  let messages = conn
    .prepare_cached("DELETE FROM locations WHERE mailbox_id = ?1 RETURNING message_id")?
    .query_map(params![mailbox_id], |row| row.get::<_, i64>(0))?
    .collect::<rusqlite::Result<Vec<_>>>()?;
  let removed = messages.len();
  dirty.messages.extend(messages);
  Ok(removed)
}

fn remove_locations_in(conn: &Connection, dirty: &mut Dirty, mailbox_id: i64, uids: &[u32]) -> StoreResult<usize> {
  let mut delete =
    conn.prepare_cached("DELETE FROM locations WHERE mailbox_id = ?1 AND uid = ?2 RETURNING message_id")?;
  let mut removed = 0;
  for &uid in uids {
    if let Some(message) = delete
      .query_row(params![mailbox_id, uid], |row| row.get::<_, i64>(0))
      .optional()?
    {
      removed += 1;
      dirty.messages.insert(message);
    }
  }
  Ok(removed)
}

fn set_flags_in(conn: &Connection, dirty: &mut Dirty, mailbox_id: i64, changes: &[FlagChange]) -> StoreResult<usize> {
  let mut update = conn.prepare_cached(
    "UPDATE locations SET seen = ?3, flagged = ?4, answered = ?5, draft = ?6, deleted = ?7, \
       modseq = coalesce(?8, modseq) WHERE mailbox_id = ?1 AND uid = ?2 RETURNING message_id",
  )?;
  let mut updated = 0;
  for change in changes {
    let Flags {
      seen,
      flagged,
      answered,
      draft,
      deleted,
    } = change.flags;
    let message = update
      .query_row(
        params![
          mailbox_id,
          change.uid,
          seen,
          flagged,
          answered,
          draft,
          deleted,
          to_db_u64(change.modseq)
        ],
        |row| row.get::<_, i64>(0),
      )
      .optional()?;
    if let Some(message) = message {
      updated += 1;
      dirty.messages.insert(message);
    }
  }
  Ok(updated)
}

/// Adds a location for a reported message, creating the message row when its identity is new.
fn add_location(
  conn: &Connection,
  dirty: &mut Dirty,
  mailbox_id: i64,
  message: &NewMessage,
) -> StoreResult<(i64, bool)> {
  let existing: Option<i64> = conn
    .prepare_cached("SELECT message_id FROM locations WHERE mailbox_id = ?1 AND uid = ?2")?
    .query_row(params![mailbox_id, message.uid], |row| row.get(0))
    .optional()?;
  if let Some(id) = existing {
    set_flags_in(
      conn,
      dirty,
      mailbox_id,
      &[FlagChange {
        uid: message.uid,
        modseq: message.modseq,
        flags: message.flags,
      }],
    )?;
    return Ok((id, false));
  }
  let identity = identity(message);
  let known: Option<i64> = conn
    .prepare_cached("SELECT id FROM messages WHERE identity = ?1")?
    .query_row(params![identity], |row| row.get(0))
    .optional()?;
  let (id, created) = match known {
    Some(id) => (id, false),
    None => (insert_message(conn, dirty, message, &identity)?, true),
  };
  insert_location(conn, mailbox_id, message.uid, id, message.modseq, message.flags)?;
  dirty.messages.insert(id);
  Ok((id, created))
}

fn insert_location(
  conn: &Connection,
  mailbox_id: i64,
  uid: u32,
  message_id: i64,
  modseq: Option<u64>,
  flags: Flags,
) -> StoreResult<()> {
  let Flags {
    seen,
    flagged,
    answered,
    draft,
    deleted,
  } = flags;
  conn
    .prepare_cached(
      "INSERT INTO locations (mailbox_id, uid, message_id, modseq, seen, flagged, answered, draft, deleted) \
       VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    )?
    .execute(params![
      mailbox_id,
      uid,
      message_id,
      to_db_u64(modseq),
      seen,
      flagged,
      answered,
      draft,
      deleted
    ])?;
  Ok(())
}

/// The identity of a Gmail message: its `X-GM-MSGID`.
fn gmail_identity(gm_msgid: u64) -> String {
  format!("gm:{gm_msgid}")
}

fn insert_message(conn: &Connection, dirty: &mut Dirty, message: &NewMessage, identity: &str) -> StoreResult<i64> {
  let envelope = &message.envelope;
  let subject = normalize_subject(&envelope.subject);
  let thread_id = match message.gm_thrid {
    Some(gm_thrid) => threading::assign_gmail(conn, dirty, envelope, &subject, gm_thrid)?,
    None => threading::assign(conn, dirty, envelope, &subject)?,
  };
  let references = envelope
    .references
    .iter()
    .filter_map(|reference| message_id_key(reference))
    .collect::<Vec<_>>()
    .join("\n");
  conn
    .prepare_cached(
      "INSERT INTO messages (identity, message_id, in_reply_to, references_list, subject, normalized_subject, date, \
         internal_date, size, has_attachments, list_id, list_unsubscribe, thread_id) \
       VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
    )?
    .execute(params![
      identity,
      envelope.message_id.as_deref().and_then(message_id_key),
      envelope.in_reply_to.as_deref().and_then(message_id_key),
      references,
      envelope.subject,
      subject.text,
      envelope.date,
      message.internal_date,
      to_db_u64(message.size),
      envelope.has_attachments,
      envelope.list_id,
      envelope.list_unsubscribe,
      thread_id
    ])?;
  let id = conn.last_insert_rowid();
  rows::save_addresses(conn, id, envelope)?;
  dirty.fts.insert(id);
  dirty.threads.insert(thread_id);
  Ok(id)
}

/// `gm:<X-GM-MSGID>` on Gmail, else `mid:<Message-ID>`, else `hash:<sha256 of date, participants, subject, size>`.
fn identity(message: &NewMessage) -> String {
  if let Some(gm_msgid) = message.gm_msgid {
    return gmail_identity(gm_msgid);
  }
  let (envelope, size) = (&message.envelope, message.size);
  if let Some(id) = envelope.message_id.as_deref().and_then(message_id_key) {
    return format!("mid:{id}");
  }
  let mut hasher = Sha256::new();
  hasher.update(envelope.date.to_le_bytes());
  for address in envelope.from.iter().chain(&envelope.to).chain(&envelope.cc) {
    hasher.update(address.address.trim().to_lowercase().as_bytes());
    hasher.update([0]);
  }
  hasher.update([1]);
  hasher.update(envelope.subject.as_bytes());
  hasher.update([1]);
  hasher.update(size.unwrap_or(0).to_le_bytes());
  let mut text = String::from("hash:");
  for byte in hasher.finalize() {
    let _ = write!(text, "{byte:02x}");
  }
  text
}
