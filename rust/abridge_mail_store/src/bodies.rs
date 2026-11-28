//! Body writes: one message ([`Store::set_body`]) or a batch in one transaction ([`Store::set_bodies`]).

use std::collections::HashSet;

use rusqlite::{Connection, params};

use crate::error::{StoreError, StoreResult};
use crate::model::{AttachmentInfo, BodyInput, BodyState};
use crate::rows::{load_attachment_infos, to_db_u64};
use crate::store::Store;
use crate::subject::message_id_key;
use crate::write::Dirty;

/// One item of [`Store::set_bodies`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BodyWrite {
  /// A parsed body, as [`Store::set_body`] stores it.
  Stored(BodyInput),
  /// The body could not be parsed, as [`Store::mark_body_failed`] marks it (only a missing body becomes failed).
  Failed,
}

impl Store {
  /// Stores a parsed body and the message's attachment list (upserted by part path: known parts keep their row id
  /// and cached bytes/text unless the input carries new ones; parts not listed are removed), then reindexes.
  ///
  /// # Errors
  /// [`StoreError::NotFound`]; [`StoreError::InvalidInput`] for [`BodyState::Missing`]/[`BodyState::Failed`].
  pub fn set_body(&mut self, message_id: i64, body: &BodyInput) -> StoreResult<Vec<AttachmentInfo>> {
    check_state(body)?;
    let tx = self.conn.transaction()?;
    let mut dirty = Dirty::default();
    if !write_body(&tx, &mut dirty, message_id, body)? {
      return Err(StoreError::NotFound {
        kind: "message",
        id: message_id,
      });
    }
    dirty.flush(&tx)?;
    let infos = load_attachment_infos(&tx, message_id)?;
    tx.commit()?;
    Ok(infos)
  }

  /// Writes many bodies in one transaction. A message id that no longer exists (expunged meanwhile) is skipped.
  /// Returns the ids written.
  ///
  /// # Errors
  /// [`StoreError::InvalidInput`] when a stored body's state is missing or failed (nothing is written); database
  /// errors.
  pub fn set_bodies(&mut self, items: &[(i64, BodyWrite)]) -> StoreResult<Vec<i64>> {
    for (_, item) in items {
      if let BodyWrite::Stored(body) = item {
        check_state(body)?;
      }
    }
    let tx = self.conn.transaction()?;
    let mut dirty = Dirty::default();
    let mut written = Vec::with_capacity(items.len());
    for (message_id, item) in items {
      let done = match item {
        BodyWrite::Stored(body) => write_body(&tx, &mut dirty, *message_id, body)?,
        BodyWrite::Failed => mark_failed(&tx, *message_id)?,
      };
      if done {
        written.push(*message_id);
      }
    }
    dirty.flush(&tx)?;
    tx.commit()?;
    Ok(written)
  }
}

fn check_state(body: &BodyInput) -> StoreResult<()> {
  if matches!(body.state, BodyState::Text | BodyState::Full) {
    Ok(())
  } else {
    Err(StoreError::InvalidInput(
      "a stored body's state must be text or full".to_owned(),
    ))
  }
}

/// `false` when the message does not exist.
fn mark_failed(conn: &Connection, message_id: i64) -> StoreResult<bool> {
  conn
    .prepare_cached("UPDATE messages SET body_state = ?2 WHERE id = ?1 AND body_state = ?3")?
    .execute(params![
      message_id,
      BodyState::Failed.to_db(),
      BodyState::Missing.to_db()
    ])?;
  Ok(
    conn
      .prepare_cached("SELECT 1 FROM messages WHERE id = ?1")?
      .exists(params![message_id])?,
  )
}

/// Writes one body and its attachment list; `false` when the message does not exist.
fn write_body(conn: &Connection, dirty: &mut Dirty, message_id: i64, body: &BodyInput) -> StoreResult<bool> {
  let has_attachments = body.attachments.iter().any(|attachment| !attachment.inline);
  let updated = conn
    .prepare_cached(
      "UPDATE messages SET body_state = ?2, body_markdown = ?3, quoted_markdown = ?4, signature = ?5, \
         body_source = ?6, snippet = coalesce(?7, snippet), has_attachments = ?8 WHERE id = ?1",
    )?
    .execute(params![
      message_id,
      body.state.to_db(),
      body.markdown,
      body.quoted_markdown,
      body.signature,
      body.source.as_str(),
      body.snippet,
      has_attachments
    ])?;
  if updated == 0 {
    return Ok(false);
  }
  let mut upsert = conn.prepare_cached(
    "INSERT INTO attachments (message_id, part_path, filename, mime_type, size, content_id, inline, bytes, \
       extracted_text) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) \
     ON CONFLICT (message_id, part_path) DO UPDATE SET filename = excluded.filename, \
       mime_type = excluded.mime_type, content_id = excluded.content_id, inline = excluded.inline, \
       size = CASE WHEN excluded.bytes IS NULL AND attachments.bytes IS NOT NULL \
         THEN length(attachments.bytes) ELSE excluded.size END, \
       bytes = coalesce(excluded.bytes, attachments.bytes), \
       extracted_text = coalesce(excluded.extracted_text, attachments.extracted_text)",
  )?;
  for attachment in &body.attachments {
    upsert.execute(params![
      message_id,
      attachment.part_path,
      attachment.filename,
      attachment.mime_type,
      to_db_u64(attachment.size),
      attachment.content_id.as_deref().and_then(message_id_key),
      attachment.inline,
      attachment.bytes,
      attachment.extracted_text
    ])?;
  }
  drop(upsert);
  let keep: HashSet<&str> = body
    .attachments
    .iter()
    .map(|attachment| attachment.part_path.as_str())
    .collect();
  let mut delete = conn.prepare_cached("DELETE FROM attachments WHERE id = ?1")?;
  for info in load_attachment_infos(conn, message_id)? {
    if !keep.contains(info.part_path.as_str()) {
      delete.execute(params![info.id])?;
    }
  }
  dirty.fts.insert(message_id);
  Ok(true)
}
