//! Candidate search for a fuzzy re-ranker: FTS5 match (bm25 rank, then date) or structured filters alone (date).

use std::collections::HashSet;

use rusqlite::types::Value;
use rusqlite::{Connection, params, params_from_iter};

use crate::error::StoreResult;
use crate::fts::{Party, match_expression, query_terms};
use crate::model::{CandidateAttachment, SearchCandidate, SearchQuery, TermMatch};
use crate::rows::{flags_at, load_addresses, load_attachment_infos, merge_flags, part_order, u64_from_db};
use crate::store::{Store, sql_limit};

impl Store {
  /// Returns up to `query.limit` candidates with every indexed text field, ordered by FTS rank then date (newest
  /// first); with no text, `from`, or `to`, ordered by date alone. Only messages with a location that is not
  /// `\Deleted` and satisfies the mailbox/unread/flagged filters are returned.
  ///
  /// # Errors
  /// Database errors (an FTS5 syntax error cannot happen: every term is quoted).
  pub fn search(&self, query: &SearchQuery) -> StoreResult<Vec<SearchCandidate>> {
    let tx = self.conn.unchecked_transaction()?;
    let (sql, values) = build_sql(query, false);
    let hits = tx
      .prepare(&sql)?
      .query_map(params_from_iter(values), |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, Option<f64>>(1)?))
      })?
      .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut candidates = Vec::with_capacity(hits.len());
    for (id, rank) in hits {
      candidates.push(load_candidate(&tx, id, rank)?);
    }
    tx.finish()?;
    Ok(candidates)
  }

  /// Stream the rows of one account's merge window and count all matches in the same snapshot. The window
  /// can span several store pages, but only one candidate's indexed text needs to be loaded at a time.
  ///
  /// # Errors
  /// Database errors.
  pub fn search_window(&self, query: &SearchQuery, mut visit: impl FnMut(SearchCandidate)) -> StoreResult<u64> {
    let tx = self.conn.unchecked_transaction()?;
    let total = self.search_count(query)?;
    if (query.offset as u64) < total {
      let (sql, values) = page_sql(query, i64::try_from(query.limit).unwrap_or(i64::MAX));
      let mut statement = tx.prepare(&sql)?;
      let mut rows = statement.query(params_from_iter(values))?;
      while let Some(row) = rows.next()? {
        visit(load_candidate(&tx, row.get(0)?, row.get(1)?)?);
      }
    }
    tx.finish()?;
    Ok(total)
  }

  /// Walk every match in one snapshot for a re-ranker. `limit` bounds each batch, not the result set;
  /// `offset` is ignored because a ranked page can depend on the very last candidate.
  ///
  /// # Errors
  /// Database errors.
  pub fn search_batches(&self, query: &SearchQuery, mut visit: impl FnMut(Vec<SearchCandidate>)) -> StoreResult<()> {
    let size = query.limit.clamp(1, crate::MAX_PAGE_LIMIT);
    let tx = self.conn.unchecked_transaction()?;
    let (sql, values) = ordered_sql(query);
    {
      let mut statement = tx.prepare(&sql)?;
      let mut rows = statement.query(params_from_iter(values))?;
      let mut batch = Vec::new();
      while let Some(row) = rows.next()? {
        batch.push(load_candidate(&tx, row.get(0)?, row.get(1)?)?);
        if batch.len() == size {
          visit(std::mem::take(&mut batch));
        }
      }
      if !batch.is_empty() {
        visit(batch);
      }
    }
    tx.finish()?;
    Ok(())
  }

  /// How many messages match `query` in all (`limit` is ignored).
  ///
  /// # Errors
  /// Database errors.
  pub fn search_count(&self, query: &SearchQuery) -> StoreResult<u64> {
    let (sql, values) = build_sql(query, true);
    let total: i64 = self
      .conn
      .prepare(&sql)?
      .query_row(params_from_iter(values), |row| row.get(0))?;
    Ok(u64::try_from(total).unwrap_or(0))
  }
}

/// Match a thread once, without loading bodies or restricting the search to one page of messages.
pub(crate) fn matching_thread_ids(
  conn: &Connection,
  query: &SearchQuery,
  keep_attachment: impl Fn(&str, Option<&str>) -> bool,
) -> StoreResult<HashSet<i64>> {
  let (sql, values, _) = selection_sql(query, "m.thread_id, m.id");
  let mut statement = conn.prepare(&sql)?;
  let mut rows = statement.query(params_from_iter(values))?;
  let mut ids = HashSet::new();
  while let Some(row) = rows.next()? {
    let thread_id = row.get(0)?;
    if query.attachment_like.is_some()
      && !ids.contains(&thread_id)
      && !load_attachment_infos(conn, row.get(1)?)?
        .iter()
        .any(|file| !file.inline && keep_attachment(&file.mime_type, file.filename.as_deref()))
    {
      continue;
    }
    ids.insert(thread_id);
  }
  Ok(ids)
}

fn selection_sql(query: &SearchQuery, columns: &str) -> (String, Vec<Value>, bool) {
  let mut values = Vec::new();
  let from = query.from.as_deref().and_then(Party::parse);
  let to = query.to.as_deref().and_then(Party::parse);
  let expression = match_expression(
    &query.text,
    query.term_match == TermMatch::Any,
    from.as_ref(),
    to.as_ref(),
    query.subject.as_deref(),
  );
  // Ranked by full-text relevance only when there is query text; filters alone (sender, subject) list newest first.
  let ranked = expression.is_some() && !query_terms(&query.text).is_empty();
  let mut sql = if let Some(expression) = expression {
    values.push(Value::Text(expression));
    format!(
      "SELECT {columns}, f.rank FROM message_fts f JOIN messages m ON m.id = f.rowid \
       WHERE message_fts MATCH ?1 AND m.orphaned_at IS NULL",
    )
  } else {
    format!("SELECT {columns}, NULL FROM messages m WHERE m.orphaned_at IS NULL")
  };
  let mut push = |sql: &mut String, clause: &str, value: Value| {
    values.push(value);
    sql.push_str(&clause.replace('?', &format!("?{}", values.len())));
  };
  for (party, kinds) in [(&from, "0"), (&to, "1, 2, 3")] {
    match party {
      Some(Party::Address(address)) => push(
        &mut sql,
        &format!(
          " AND EXISTS (SELECT 1 FROM message_addresses pa WHERE pa.message_id = m.id AND pa.kind IN ({kinds}) \
           AND lower(pa.address) = ?)"
        ),
        Value::Text(address.clone()),
      ),
      Some(Party::Domain(domain)) => {
        push(
          &mut sql,
          &format!(
            " AND EXISTS (SELECT 1 FROM message_addresses pa WHERE pa.message_id = m.id AND pa.kind IN ({kinds}) \
             AND (lower(pa.address) LIKE ? ESCAPE '\\'"
          ),
          Value::Text(format!("%@{}", escape_like(domain))),
        );
        push(
          &mut sql,
          " OR lower(pa.address) LIKE ? ESCAPE '\\'))",
          Value::Text(format!("%.{}", escape_like(domain))),
        );
      }
      _ => {}
    }
  }
  if let Some(after) = query.after {
    push(&mut sql, " AND m.date >= ?", Value::Integer(after));
  }
  if let Some(before) = query.before {
    push(&mut sql, " AND m.date < ?", Value::Integer(before));
  }
  if let Some(has_attachment) = query.has_attachment {
    push(
      &mut sql,
      " AND m.has_attachments = ?",
      Value::Integer(i64::from(has_attachment)),
    );
  }
  if let Some(like) = &query.attachment_like {
    sql.push_str(" AND EXISTS (SELECT 1 FROM attachments a WHERE a.message_id = m.id AND a.inline = 0");
    let patterns: Vec<(&str, String)> = like
      .mime_prefixes
      .iter()
      .map(|prefix| ("lower(a.mime_type)", format!("{}%", escape_like(prefix))))
      .chain(
        like
          .extensions
          .iter()
          .map(|extension| ("lower(a.filename)", format!("%.{}", escape_like(extension)))),
      )
      .collect();
    for (index, (column, pattern)) in patterns.into_iter().enumerate() {
      sql.push_str(if index == 0 { " AND (" } else { " OR " });
      push(&mut sql, &format!("{column} LIKE ? ESCAPE '\\'"), Value::Text(pattern));
    }
    if !like.mime_prefixes.is_empty() || !like.extensions.is_empty() {
      sql.push(')');
    }
    sql.push(')');
  }
  // Pin the per-message index: without statistics the planner may pick the mailbox index and scan every location
  // of the mailbox for each candidate.
  sql.push_str(
    " AND EXISTS (SELECT 1 FROM locations l INDEXED BY locations_message WHERE l.message_id = m.id AND l.deleted = 0",
  );
  for (ids, operator) in [(&query.mailbox_ids, "IN"), (&query.exclude_mailbox_ids, "NOT IN")] {
    if ids.is_empty() {
      continue;
    }
    sql.push_str(&format!(" AND l.mailbox_id {operator} ("));
    for (index, id) in ids.iter().enumerate() {
      if index > 0 {
        sql.push_str(", ");
      }
      push(&mut sql, "?", Value::Integer(*id));
    }
    sql.push(')');
  }
  if let Some(unread) = query.unread {
    push(&mut sql, " AND l.seen = ?", Value::Integer(i64::from(!unread)));
  }
  if let Some(flagged) = query.flagged {
    push(&mut sql, " AND l.flagged = ?", Value::Integer(i64::from(flagged)));
  }
  sql.push(')');
  if !query.absent_from_mailbox_ids.is_empty() {
    sql.push_str(
      " AND NOT EXISTS (SELECT 1 FROM locations la INDEXED BY locations_message WHERE la.message_id = m.id \
       AND la.deleted = 0 AND la.mailbox_id IN (",
    );
    for (index, id) in query.absent_from_mailbox_ids.iter().enumerate() {
      if index > 0 {
        sql.push_str(", ");
      }
      push(&mut sql, "?", Value::Integer(*id));
    }
    sql.push_str("))");
  }
  (sql, values, ranked)
}

fn ordered_sql(query: &SearchQuery) -> (String, Vec<Value>) {
  let (mut sql, values, ranked) = selection_sql(query, "m.id");
  sql.push_str(if ranked && !query.newest_first {
    " ORDER BY f.rank, m.date DESC, m.id DESC"
  } else {
    " ORDER BY m.date DESC, m.id DESC"
  });
  (sql, values)
}

pub(crate) fn build_sql(query: &SearchQuery, count_only: bool) -> (String, Vec<Value>) {
  if count_only {
    let (sql, values, _) = selection_sql(query, "m.id");
    return (format!("SELECT COUNT(*) FROM ({sql})"), values);
  }
  page_sql(query, sql_limit(query.limit))
}

fn page_sql(query: &SearchQuery, limit: i64) -> (String, Vec<Value>) {
  let (mut sql, mut values) = ordered_sql(query);
  values.push(Value::Integer(limit));
  values.push(Value::Integer(crate::store::sql_offset(query.offset)));
  sql.push_str(&format!(" LIMIT ?{} OFFSET ?{}", values.len() - 1, values.len()));
  (sql, values)
}

fn escape_like(text: &str) -> String {
  text.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

fn load_candidate(conn: &Connection, id: i64, rank: Option<f64>) -> StoreResult<SearchCandidate> {
  let (thread_id, date, subject, snippet, body_markdown, has_attachments) = conn
    .prepare_cached(
      "SELECT thread_id, date, subject, snippet, body_markdown, has_attachments FROM messages WHERE id = ?1",
    )?
    .query_row(params![id], |row| {
      Ok((
        row.get::<_, i64>(0)?,
        row.get::<_, i64>(1)?,
        row.get::<_, String>(2)?,
        row.get::<_, Option<String>>(3)?,
        row.get::<_, Option<String>>(4)?,
        row.get::<_, bool>(5)?,
      ))
    })?;
  let lists = load_addresses(conn, id)?;
  let mut attachments = conn
    .prepare_cached(
      "SELECT id, part_path, filename, mime_type, size, inline, extracted_text FROM attachments WHERE message_id = ?1",
    )?
    .query_map(params![id], |row| {
      Ok(CandidateAttachment {
        id: row.get(0)?,
        part_path: row.get(1)?,
        filename: row.get(2)?,
        mime_type: row.get(3)?,
        size: u64_from_db(row.get(4)?),
        inline: row.get(5)?,
        extracted_text: row.get(6)?,
      })
    })?
    .collect::<rusqlite::Result<Vec<_>>>()?;
  attachments.sort_by(|left, right| {
    part_order(&left.part_path)
      .cmp(&part_order(&right.part_path))
      .then(left.id.cmp(&right.id))
  });
  let mut flags = Vec::new();
  let mut mailbox_ids = Vec::new();
  {
    let mut statement = conn.prepare_cached(
      "SELECT mailbox_id, seen, flagged, answered, draft, deleted FROM locations WHERE message_id = ?1 \
       ORDER BY mailbox_id",
    )?;
    let mut rows = statement.query(params![id])?;
    while let Some(row) = rows.next()? {
      let mailbox: i64 = row.get(0)?;
      if mailbox_ids.last() != Some(&mailbox) {
        mailbox_ids.push(mailbox);
      }
      flags.push(flags_at(row, 1)?);
    }
  }
  Ok(SearchCandidate {
    message_id: id,
    thread_id,
    rank,
    date,
    subject,
    from: lists.from,
    to: lists.to,
    cc: lists.cc,
    bcc: lists.bcc,
    snippet,
    body_markdown,
    attachments,
    flags: merge_flags(flags),
    has_attachments,
    mailbox_ids,
  })
}
