//! Thread assignment: `References`/`In-Reply-To` chains first, then normalized subject plus a shared participant
//! within [`SUBJECT_THREAD_WINDOW_SECS`] for replies.
//!
//! Every message id a message names (its own, `In-Reply-To`, `References`) is a key in `thread_keys`. A message
//! whose keys reach several threads merges them into the oldest one (lowest row id), so a reply that arrives before
//! its parent (newest-first sync) still joins the parent's thread.
//!
//! A reply (a `Re:`-style prefix, or `In-Reply-To`/`References` naming no stored message) also joins the newest
//! other thread with the same normalized subject and a shared participant: ticketing systems restart the chain
//! under the same subject, and replies often cite messages this cache never saw. A message that is not a reply never
//! joins by subject, so monthly notices with one subject stay separate threads.
//!
//! A thread merged away leaves an alias in `thread_aliases`, so an identifier an agent already holds resolves to the
//! surviving thread ([`resolve`]). Thread row ids are never reused.

use std::collections::BTreeSet;

use rusqlite::{Connection, OptionalExtension, params};

use crate::error::StoreResult;
use crate::model::Envelope;
use crate::subject::{NormalizedSubject, message_id_key};
use crate::write::Dirty;

/// Subject fallback only joins threads whose newest message is within this many seconds.
pub const SUBJECT_THREAD_WINDOW_SECS: i64 = 90 * 24 * 60 * 60;

/// Most subject-matching threads examined for a shared participant.
const SUBJECT_CANDIDATES: i64 = 20;

/// SQL condition on `m` (a `messages` row): it is not a draft whose only live locations are in Trash. A thread's
/// reads and whole-thread counts leave such drafts out (a discarded draft beside its sent copy); listing the Trash
/// mailbox still shows them.
macro_rules! not_trashed_draft {
  () => {
    "NOT (EXISTS (SELECT 1 FROM locations tl WHERE tl.message_id = m.id AND tl.deleted = 0) \
     AND NOT EXISTS (SELECT 1 FROM locations tl JOIN mailboxes tb ON tb.id = tl.mailbox_id \
       WHERE tl.message_id = m.id AND tl.deleted = 0 AND (tl.draft = 0 OR tb.role IS NULL OR tb.role <> 'trash')))"
  };
}
pub(crate) use not_trashed_draft;

/// The thread of a Gmail message: Gmail's own conversation (`X-GM-THRID`), registered as key `gmthr:<id>`. Header
/// threading is not used on Gmail, so the conversations match what Gmail shows.
pub(crate) fn assign_gmail(
  conn: &Connection,
  dirty: &mut Dirty,
  envelope: &Envelope,
  subject: &NormalizedSubject,
  gm_thrid: u64,
) -> StoreResult<i64> {
  let key = format!("gmthr:{gm_thrid}");
  let found: Option<i64> = conn
    .prepare_cached("SELECT thread_id FROM thread_keys WHERE key = ?1")?
    .query_row(params![key], |row| row.get(0))
    .optional()?;
  let thread_id = match found {
    Some(thread_id) => resolve(conn, thread_id)?,
    None => {
      conn
        .prepare_cached(
          "INSERT INTO threads (subject, normalized_subject, first_date, last_date) VALUES (?1, ?2, ?3, ?3)",
        )?
        .execute(params![envelope.subject, subject.text, envelope.date])?;
      let thread_id = conn.last_insert_rowid();
      conn
        .prepare_cached("INSERT OR REPLACE INTO thread_keys (key, thread_id) VALUES (?1, ?2)")?
        .execute(params![key, thread_id])?;
      thread_id
    }
  };
  dirty.threads.insert(thread_id);
  Ok(thread_id)
}

/// Message-id keys of an envelope: references, in-reply-to, and its own id.
pub(crate) fn thread_keys(envelope: &Envelope) -> Vec<String> {
  let mut keys = BTreeSet::new();
  for raw in envelope
    .references
    .iter()
    .chain(&envelope.in_reply_to)
    .chain(&envelope.message_id)
  {
    if let Some(key) = message_id_key(raw) {
      keys.insert(key);
    }
  }
  keys.into_iter().collect()
}

/// Finds or creates the thread for a new message and registers its keys there.
pub(crate) fn assign(
  conn: &Connection,
  dirty: &mut Dirty,
  envelope: &Envelope,
  subject: &NormalizedSubject,
) -> StoreResult<i64> {
  let keys = thread_keys(envelope);
  let mut found = BTreeSet::new();
  {
    let mut lookup = conn.prepare_cached("SELECT thread_id FROM thread_keys WHERE key = ?1")?;
    for key in &keys {
      let mut rows = lookup.query(params![key])?;
      while let Some(row) = rows.next()? {
        found.insert(row.get::<_, i64>(0)?);
      }
    }
  }
  let replied_keys: Vec<String> = envelope
    .references
    .iter()
    .chain(&envelope.in_reply_to)
    .filter_map(|raw| message_id_key(raw))
    .collect();
  let cites_stored = cites_stored_message(conn, &replied_keys)?;
  let is_reply = subject.had_prefix || !replied_keys.is_empty();
  if is_reply
    && (subject.had_prefix || !cites_stored)
    && !subject.text.is_empty()
    && let Some(thread) = subject_match(conn, envelope, &subject.text, &found)?
  {
    found.insert(thread);
  }
  let mut ids = found.into_iter();
  let thread_id = match ids.next() {
    Some(target) => {
      for other in ids {
        merge(conn, dirty, target, other)?;
      }
      target
    }
    None => {
      conn
        .prepare_cached(
          "INSERT INTO threads (subject, normalized_subject, first_date, last_date) VALUES (?1, ?2, ?3, ?3)",
        )?
        .execute(params![envelope.subject, subject.text, envelope.date])?;
      conn.last_insert_rowid()
    }
  };
  let mut register = conn.prepare_cached("INSERT OR REPLACE INTO thread_keys (key, thread_id) VALUES (?1, ?2)")?;
  for key in &keys {
    register.execute(params![key, thread_id])?;
  }
  dirty.threads.insert(thread_id);
  Ok(thread_id)
}

/// Whether any of `keys` is the `Message-ID` of a message in the cache.
fn cites_stored_message(conn: &Connection, keys: &[String]) -> StoreResult<bool> {
  let mut lookup = conn.prepare_cached("SELECT 1 FROM messages WHERE identity = 'mid:' || ?1")?;
  for key in keys {
    if lookup.exists(params![key])? {
      return Ok(true);
    }
  }
  Ok(false)
}

/// The newest thread not in `exclude` with the same normalized subject and a shared participant within the window.
/// The account owner's own addresses ([`crate::Store::set_owner_addresses`]) never count as shared: the owner is in
/// nearly every thread.
fn subject_match(
  conn: &Connection,
  envelope: &Envelope,
  normalized: &str,
  exclude: &BTreeSet<i64>,
) -> StoreResult<Option<i64>> {
  let owner = owner_addresses(conn)?;
  let participants: BTreeSet<String> = envelope
    .from
    .iter()
    .chain(&envelope.to)
    .chain(&envelope.cc)
    .map(|address| address.address.trim().to_lowercase())
    .filter(|address| !address.is_empty() && !owner.contains(address))
    .collect();
  if participants.is_empty() {
    return Ok(None);
  }
  let mut candidates = conn.prepare_cached(
    "SELECT id FROM threads WHERE normalized_subject = ?1 AND last_date BETWEEN ?2 AND ?3 \
     ORDER BY last_date DESC LIMIT ?4",
  )?;
  let threads = candidates
    .query_map(
      params![
        normalized,
        envelope.date.saturating_sub(SUBJECT_THREAD_WINDOW_SECS),
        envelope.date.saturating_add(SUBJECT_THREAD_WINDOW_SECS),
        SUBJECT_CANDIDATES
      ],
      |row| row.get::<_, i64>(0),
    )?
    .collect::<rusqlite::Result<Vec<_>>>()?;
  let mut addresses = conn.prepare_cached(
    "SELECT DISTINCT lower(a.address) FROM messages m JOIN message_addresses a ON a.message_id = m.id \
     WHERE m.thread_id = ?1 AND a.kind IN (0, 1, 2)",
  )?;
  for thread in threads.into_iter().filter(|thread| !exclude.contains(thread)) {
    let mut rows = addresses.query(params![thread])?;
    while let Some(row) = rows.next()? {
      let address: String = row.get(0)?;
      if participants.contains(address.trim()) {
        return Ok(Some(thread));
      }
    }
  }
  Ok(None)
}

fn owner_addresses(conn: &Connection) -> StoreResult<BTreeSet<String>> {
  Ok(
    conn
      .prepare_cached("SELECT address FROM owner_addresses")?
      .query_map([], |row| row.get::<_, String>(0))?
      .collect::<rusqlite::Result<_>>()?,
  )
}

/// Replaces the account owner's addresses (stored lowercased).
pub(crate) fn set_owner_addresses(conn: &Connection, addresses: &[String]) -> StoreResult<()> {
  conn.execute("DELETE FROM owner_addresses", [])?;
  let mut insert = conn.prepare_cached("INSERT OR IGNORE INTO owner_addresses (address) VALUES (?1)")?;
  for address in addresses {
    let address = address.trim().to_lowercase();
    if !address.is_empty() {
      insert.execute(params![address])?;
    }
  }
  Ok(())
}

/// Moves every message and key of `other` into `target`, drops `other`, and leaves an alias from it (and from
/// everything that aliased it) to `target`.
fn merge(conn: &Connection, dirty: &mut Dirty, target: i64, other: i64) -> StoreResult<()> {
  conn
    .prepare_cached("UPDATE messages SET thread_id = ?1 WHERE thread_id = ?2")?
    .execute(params![target, other])?;
  conn
    .prepare_cached("UPDATE thread_keys SET thread_id = ?1 WHERE thread_id = ?2")?
    .execute(params![target, other])?;
  conn
    .prepare_cached("DELETE FROM mailbox_threads WHERE thread_id = ?1")?
    .execute(params![other])?;
  conn
    .prepare_cached("UPDATE thread_aliases SET thread_id = ?1 WHERE thread_id = ?2")?
    .execute(params![target, other])?;
  conn
    .prepare_cached("INSERT OR REPLACE INTO thread_aliases (alias, thread_id) VALUES (?1, ?2)")?
    .execute(params![other, target])?;
  conn
    .prepare_cached("DELETE FROM threads WHERE id = ?1")?
    .execute(params![other])?;
  dirty.threads.remove(&other);
  dirty.threads.insert(target);
  tracing::trace!(target, other, "merged mail threads");
  Ok(())
}

/// The live thread `thread_id` names: itself, or the thread it was merged into.
pub(crate) fn resolve(conn: &Connection, thread_id: i64) -> StoreResult<i64> {
  Ok(
    conn
      .prepare_cached("SELECT thread_id FROM thread_aliases WHERE alias = ?1")?
      .query_row(params![thread_id], |row| row.get(0))
      .optional()?
      .unwrap_or(thread_id),
  )
}

/// Recomputes a thread's per-mailbox rows and totals; deletes it when no message remains.
pub(crate) fn refresh(conn: &Connection, thread_id: i64) -> StoreResult<()> {
  conn
    .prepare_cached("DELETE FROM mailbox_threads WHERE thread_id = ?1")?
    .execute(params![thread_id])?;
  let remaining: i64 = conn
    .prepare_cached("SELECT COUNT(*) FROM messages WHERE thread_id = ?1")?
    .query_row(params![thread_id], |row| row.get(0))?;
  if remaining == 0 {
    conn
      .prepare_cached("DELETE FROM threads WHERE id = ?1")?
      .execute(params![thread_id])?;
    return Ok(());
  }
  conn
    .prepare_cached(
      "INSERT INTO mailbox_threads (mailbox_id, thread_id, last_date, message_count, unread_count, flagged_count) \
       SELECT l.mailbox_id, ?1, MAX(m.date), COUNT(DISTINCT m.id), \
         COUNT(DISTINCT CASE WHEN l.seen = 0 THEN m.id END), COUNT(DISTINCT CASE WHEN l.flagged = 1 THEN m.id END) \
       FROM messages m JOIN locations l ON l.message_id = m.id \
       WHERE m.thread_id = ?1 AND l.deleted = 0 GROUP BY l.mailbox_id",
    )?
    .execute(params![thread_id])?;
  conn
    .prepare_cached(concat!(
      "UPDATE threads SET \
         message_count = (SELECT COUNT(*) FROM messages m WHERE m.thread_id = ?1 AND m.orphaned_at IS NULL AND ",
      not_trashed_draft!(),
      "), unread_count = (SELECT COUNT(*) FROM messages m WHERE m.thread_id = ?1 AND m.orphaned_at IS NULL \
           AND EXISTS (SELECT 1 FROM locations l WHERE l.message_id = m.id AND l.deleted = 0 AND l.seen = 0) AND ",
      not_trashed_draft!(),
      "), \
         first_date = coalesce((SELECT MIN(date) FROM messages WHERE thread_id = ?1), first_date), \
         last_date = coalesce((SELECT MAX(date) FROM messages WHERE thread_id = ?1 AND orphaned_at IS NULL), \
           (SELECT MAX(date) FROM messages WHERE thread_id = ?1)), \
         subject = (SELECT subject FROM messages WHERE thread_id = ?1 ORDER BY date, id LIMIT 1), \
         normalized_subject = (SELECT normalized_subject FROM messages WHERE thread_id = ?1 ORDER BY date, id LIMIT 1) \
       WHERE id = ?1"
    ))?
    .execute(params![thread_id])?;
  Ok(())
}
