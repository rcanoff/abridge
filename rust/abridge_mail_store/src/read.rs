//! Read queries. Multi-statement reads run in one read transaction so they see one snapshot.

use std::collections::HashSet;

use rusqlite::{Connection, OptionalExtension, params};

use crate::error::StoreResult;
use crate::model::{
  Address, Attachment, BodyFetchTarget, BodyState, Mailbox, MailboxRole, MessageDetail, StoreStats,
  THREAD_PARTICIPANT_LIMIT, ThreadDetail, ThreadSummary,
};
use crate::rows::{
  self, ATTACHMENT_INFO_COLUMNS, MAILBOX_COLUMNS, attachment_info_row, count, load_message, mailbox_row, u32_from_db,
  u64_from_db,
};
use crate::store::{Store, sql_limit};
use crate::write;

pub(crate) const BODY_PENDING_SQL: &str = "SELECT m.id, m.size, m.date FROM messages m \
  WHERE m.body_state = 0 AND m.orphaned_at IS NULL ORDER BY m.date DESC LIMIT ?1";
/// Inbox messages with no cached body, newest first: fetched before the rest of the account.
pub(crate) const INBOX_BODY_PENDING_SQL: &str = "SELECT DISTINCT m.id, m.size, m.date FROM mailboxes mb \
  JOIN locations l ON l.mailbox_id = mb.id AND l.deleted = 0 JOIN messages m ON m.id = l.message_id \
  WHERE (mb.role = 'inbox' OR upper(mb.path) = 'INBOX') AND m.body_state = 0 AND m.orphaned_at IS NULL \
  ORDER BY m.date DESC LIMIT ?1";

/// Per-mailbox counts of a thread, before the thread-wide fields are loaded.
pub(crate) struct MailboxThreadRow {
  pub(crate) thread_id: i64,
  pub(crate) last_date: i64,
  pub(crate) message_count: u64,
  pub(crate) unread_count: u64,
  pub(crate) flagged_count: u64,
}

impl Store {
  /// Every mailbox with its local counts, ordered by path.
  ///
  /// # Errors
  /// Database errors.
  pub fn mailboxes(&self) -> StoreResult<Vec<Mailbox>> {
    let sql = format!("SELECT {MAILBOX_COLUMNS} FROM mailboxes mb ORDER BY mb.path");
    Ok(
      self
        .conn
        .prepare_cached(&sql)?
        .query_map([], mailbox_row)?
        .collect::<rusqlite::Result<_>>()?,
    )
  }

  /// One mailbox by row id.
  ///
  /// # Errors
  /// Database errors.
  pub fn mailbox(&self, id: i64) -> StoreResult<Option<Mailbox>> {
    rows::load_mailbox(&self.conn, id)
  }

  /// One mailbox by exact server path.
  ///
  /// # Errors
  /// Database errors.
  pub fn mailbox_by_path(&self, path: &str) -> StoreResult<Option<Mailbox>> {
    let sql = format!("SELECT {MAILBOX_COLUMNS} FROM mailboxes mb WHERE mb.path = ?1");
    Ok(
      self
        .conn
        .prepare_cached(&sql)?
        .query_row(params![path], mailbox_row)
        .optional()?,
    )
  }

  /// The mailbox holding a role (the first by path when several claim it).
  ///
  /// # Errors
  /// Database errors.
  pub fn mailbox_by_role(&self, role: MailboxRole) -> StoreResult<Option<Mailbox>> {
    let sql = format!("SELECT {MAILBOX_COLUMNS} FROM mailboxes mb WHERE mb.role = ?1 ORDER BY mb.path LIMIT 1");
    Ok(
      self
        .conn
        .prepare_cached(&sql)?
        .query_row(params![role.as_str()], mailbox_row)
        .optional()?,
    )
  }

  /// Resolves an agent's `mailbox` argument: an exact path first, then `INBOX` case-insensitively, then a role word.
  ///
  /// # Errors
  /// Database errors.
  pub fn resolve_mailbox(&self, reference: &str) -> StoreResult<Option<Mailbox>> {
    if let Some(mailbox) = self.mailbox_by_path(reference)? {
      return Ok(Some(mailbox));
    }
    if reference.eq_ignore_ascii_case("inbox") {
      let sql = format!("SELECT {MAILBOX_COLUMNS} FROM mailboxes mb WHERE upper(mb.path) = 'INBOX' LIMIT 1");
      if let Some(mailbox) = self.conn.prepare_cached(&sql)?.query_row([], mailbox_row).optional()? {
        return Ok(Some(mailbox));
      }
    }
    match MailboxRole::parse(reference) {
      Some(role) => self.mailbox_by_role(role),
      None => Ok(None),
    }
  }

  /// A thread with its located messages, oldest first. Its summary covers the whole thread. A thread merged into
  /// another resolves to the surviving thread (its summary carries that thread's id).
  ///
  /// # Errors
  /// Database errors.
  pub fn thread(&self, thread_id: i64) -> StoreResult<Option<ThreadDetail>> {
    let tx = self.conn.unchecked_transaction()?;
    let thread_id = crate::threading::resolve(&tx, thread_id)?;
    let totals = tx
      .prepare_cached("SELECT last_date, message_count, unread_count FROM threads WHERE id = ?1")?
      .query_row(params![thread_id], |row| {
        Ok((row.get::<_, i64>(0)?, count(row.get(1)?), count(row.get(2)?)))
      })
      .optional()?;
    let Some((last_date, message_count, unread_count)) = totals else {
      return Ok(None);
    };
    let ids = thread_message_ids(&tx, thread_id)?;
    let mut messages = Vec::with_capacity(ids.len());
    for id in ids {
      messages.extend(load_message(&tx, id)?);
    }
    let flagged_count =
      u64::try_from(messages.iter().filter(|message| message.flags.flagged).count()).unwrap_or(u64::MAX);
    let row = MailboxThreadRow {
      thread_id,
      last_date,
      message_count,
      unread_count,
      flagged_count,
    };
    let Some(summary) = thread_summary(&tx, row)? else {
      return Ok(None);
    };
    tx.finish()?;
    Ok(Some(ThreadDetail { summary, messages }))
  }

  /// One message in full (envelope, body, flags, locations, attachment metadata).
  ///
  /// # Errors
  /// Database errors.
  pub fn message(&self, message_id: i64) -> StoreResult<Option<MessageDetail>> {
    let tx = self.conn.unchecked_transaction()?;
    let message = load_message(&tx, message_id)?;
    tx.finish()?;
    Ok(message)
  }

  /// The message row at a mailbox UID.
  ///
  /// # Errors
  /// Database errors.
  pub fn message_at(&self, mailbox_id: i64, uid: u32) -> StoreResult<Option<i64>> {
    Ok(
      self
        .conn
        .prepare_cached("SELECT message_id FROM locations WHERE mailbox_id = ?1 AND uid = ?2")?
        .query_row(params![mailbox_id, uid], |row| row.get(0))
        .optional()?,
    )
  }

  /// An attachment with its cached bytes and text.
  ///
  /// # Errors
  /// Database errors.
  pub fn attachment(&self, attachment_id: i64) -> StoreResult<Option<Attachment>> {
    let sql = format!("SELECT {ATTACHMENT_INFO_COLUMNS}, bytes, extracted_text FROM attachments WHERE id = ?1");
    let attachment = self
      .conn
      .prepare_cached(&sql)?
      .query_row(params![attachment_id], |row| {
        Ok(Attachment {
          info: attachment_info_row(row)?,
          bytes: row.get(10)?,
          extracted_text: row.get(11)?,
        })
      })
      .optional()?;
    Ok(attachment)
  }

  /// Messages with no cached body, each with a location to fetch from: the inbox's newest first, then the rest of
  /// the account newest first, so recent inbox mail gets its snippet before older or filed mail.
  ///
  /// # Errors
  /// Database errors.
  pub fn messages_needing_body(&self, limit: usize) -> StoreResult<Vec<BodyFetchTarget>> {
    let tx = self.conn.unchecked_transaction()?;
    let mut pending: Vec<(i64, Option<u64>, i64)> = Vec::new();
    for sql in [INBOX_BODY_PENDING_SQL, BODY_PENDING_SQL] {
      let room = limit.saturating_sub(pending.len());
      if room == 0 {
        break;
      }
      // Ask for enough rows that the inbox ones already taken cannot crowd out the rest.
      let rows = tx
        .prepare_cached(sql)?
        .query_map(params![sql_limit(room.saturating_add(pending.len()))], |row| {
          Ok((row.get::<_, i64>(0)?, u64_from_db(row.get(1)?), row.get::<_, i64>(2)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
      for row in rows {
        if pending.len() < limit && !pending.iter().any(|known| known.0 == row.0) {
          pending.push(row);
        }
      }
    }
    let mut targets = Vec::with_capacity(pending.len());
    {
      let mut location = tx.prepare_cached(
        "SELECT l.mailbox_id, mb.path, l.uid, mb.uidvalidity FROM locations l \
         JOIN mailboxes mb ON mb.id = l.mailbox_id WHERE l.message_id = ?1 ORDER BY l.deleted, l.mailbox_id LIMIT 1",
      )?;
      for (message_id, size, date) in pending {
        let found = location
          .query_row(params![message_id], |row| {
            Ok((
              row.get::<_, i64>(0)?,
              row.get::<_, String>(1)?,
              row.get::<_, u32>(2)?,
              u32_from_db(row.get(3)?),
            ))
          })
          .optional()?;
        if let Some((mailbox_id, mailbox_path, uid, uidvalidity)) = found {
          targets.push(BodyFetchTarget {
            message_id,
            mailbox_id,
            mailbox_path,
            uid,
            uidvalidity,
            size,
            date,
          });
        }
      }
    }
    tx.finish()?;
    Ok(targets)
  }

  /// UIDs cached for a mailbox, ascending (QRESYNC `known_uids`, reconciliation).
  ///
  /// # Errors
  /// Database errors.
  pub fn known_uids(&self, mailbox_id: i64) -> StoreResult<Vec<u32>> {
    write::known_uids(&self.conn, mailbox_id)
  }

  /// A sync-state value.
  ///
  /// # Errors
  /// Database errors.
  pub fn sync_value(&self, key: &str) -> StoreResult<Option<String>> {
    Ok(
      self
        .conn
        .prepare_cached("SELECT value FROM sync_state WHERE key = ?1")?
        .query_row(params![key], |row| row.get(0))
        .optional()?,
    )
  }

  /// The name on the newest message in the Sent-role mailbox whose From is one of the owner's addresses
  /// ([`Store::set_owner_addresses`]), skipping empty names; `None` when there is none.
  ///
  /// # Errors
  /// Database errors.
  pub fn own_sender_name(&self) -> StoreResult<Option<String>> {
    Ok(
      self
        .conn
        .prepare_cached(
          "SELECT trim(a.name) FROM mailboxes mb \
           JOIN locations l ON l.mailbox_id = mb.id AND l.deleted = 0 \
           JOIN messages m ON m.id = l.message_id AND m.orphaned_at IS NULL \
           JOIN message_addresses a ON a.message_id = m.id AND a.kind = 0 \
           JOIN owner_addresses o ON o.address = lower(trim(a.address)) \
           WHERE mb.role = ?1 AND trim(coalesce(a.name, '')) <> '' \
           ORDER BY m.date DESC, m.id DESC LIMIT 1",
        )?
        .query_row(params![MailboxRole::Sent.as_str()], |row| row.get(0))
        .optional()?,
    )
  }

  /// Queued operations due at `now` (Unix seconds), oldest first.
  ///
  /// # Errors
  /// Database errors.
  pub fn due_operations(&self, now: i64, limit: usize) -> StoreResult<Vec<crate::model::PendingOperation>> {
    let operations = self
      .conn
      .prepare_cached(
        "SELECT id, kind, payload, created_at, attempts, last_error, next_attempt_at FROM pending_operations \
         WHERE next_attempt_at <= ?1 ORDER BY next_attempt_at, id LIMIT ?2",
      )?
      .query_map(params![now, sql_limit(limit)], |row| {
        Ok(crate::model::PendingOperation {
          id: row.get(0)?,
          kind: row.get(1)?,
          payload: row.get(2)?,
          created_at: row.get(3)?,
          attempts: u32_from_db(row.get(4)?).unwrap_or(u32::MAX),
          last_error: row.get(5)?,
          next_attempt_at: row.get(6)?,
        })
      })?
      .collect::<rusqlite::Result<_>>()?;
    Ok(operations)
  }

  /// Whole-store counts.
  ///
  /// # Errors
  /// Database errors.
  pub fn stats(&self) -> StoreResult<StoreStats> {
    let stats = self.conn.query_row(
      "SELECT \
         (SELECT COUNT(*) FROM messages WHERE orphaned_at IS NULL), \
         (SELECT COUNT(*) FROM messages WHERE orphaned_at IS NULL AND body_state IN (?1, ?2)), \
         (SELECT COUNT(*) FROM threads), \
         (SELECT COUNT(*) FROM attachments)",
      params![BodyState::Text.to_db(), BodyState::Full.to_db()],
      |row| {
        Ok(StoreStats {
          message_count: count(row.get(0)?),
          indexed_count: count(row.get(1)?),
          thread_count: count(row.get(2)?),
          attachment_count: count(row.get(3)?),
        })
      },
    )?;
    Ok(stats)
  }
}

/// Drafts left only in Trash are skipped, unless the thread has nothing else (it was opened from Trash).
pub(crate) fn thread_message_ids(conn: &Connection, thread_id: i64) -> StoreResult<Vec<i64>> {
  let rows = conn
    .prepare_cached(concat!(
      "SELECT m.id, ",
      crate::threading::not_trashed_draft!(),
      " FROM messages m WHERE m.thread_id = ?1 AND m.orphaned_at IS NULL ORDER BY m.date, m.id"
    ))?
    .query_map(params![thread_id], |row| {
      Ok((row.get::<_, i64>(0)?, row.get::<_, bool>(1)?))
    })?
    .collect::<rusqlite::Result<Vec<_>>>()?;
  let any_kept = rows.iter().any(|(_, keep)| *keep);
  Ok(
    rows
      .into_iter()
      .filter(|(_, keep)| *keep || !any_kept)
      .map(|(id, _)| id)
      .collect(),
  )
}

pub(crate) fn thread_summary(conn: &Connection, row: MailboxThreadRow) -> StoreResult<Option<ThreadSummary>> {
  let Some((subject, thread_message_count)) = conn
    .prepare_cached("SELECT subject, message_count FROM threads WHERE id = ?1")?
    .query_row(params![row.thread_id], |r| {
      Ok((r.get::<_, String>(0)?, count(r.get(1)?)))
    })
    .optional()?
  else {
    return Ok(None);
  };
  let latest = conn
    .prepare_cached(concat!(
      "SELECT m.id, m.snippet FROM messages m WHERE m.thread_id = ?1 AND m.orphaned_at IS NULL ORDER BY ",
      crate::threading::not_trashed_draft!(),
      " DESC, m.date DESC, m.id DESC LIMIT 1"
    ))?
    .query_row(params![row.thread_id], |r| {
      Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?))
    })
    .optional()?;
  let (latest_message_id, latest_snippet) = latest.unwrap_or((0, None));
  let has_attachments = conn
    .prepare_cached(
      "SELECT 1 FROM messages WHERE thread_id = ?1 AND orphaned_at IS NULL AND has_attachments = 1 LIMIT 1",
    )?
    .query_row(params![row.thread_id], |_| Ok(()))
    .optional()?
    .is_some();
  let mut participants = Vec::new();
  let mut seen = HashSet::new();
  {
    let mut senders = conn.prepare_cached(
      "SELECT a.name, a.address FROM messages m JOIN message_addresses a ON a.message_id = m.id AND a.kind = 0 \
       WHERE m.thread_id = ?1 AND m.orphaned_at IS NULL ORDER BY m.date DESC, m.id DESC",
    )?;
    let mut rows = senders.query(params![row.thread_id])?;
    while let Some(sender) = rows.next()? {
      let address = Address {
        name: sender.get(0)?,
        address: sender.get(1)?,
      };
      if seen.insert(address.address.to_lowercase()) {
        participants.push(address);
        if participants.len() == THREAD_PARTICIPANT_LIMIT {
          break;
        }
      }
    }
  }
  Ok(Some(ThreadSummary {
    id: row.thread_id,
    subject,
    last_date: row.last_date,
    message_count: row.message_count,
    unread_count: row.unread_count,
    flagged_count: row.flagged_count,
    thread_message_count,
    has_attachments,
    participants,
    latest_message_id,
    latest_snippet,
  }))
}
