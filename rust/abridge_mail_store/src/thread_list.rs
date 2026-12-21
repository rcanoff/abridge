//! Thread lists: threads with messages in one or more mailboxes, newest first by their newest message there, with
//! unread, date, and size filters. One mailbox reads `mailbox_threads` rows in index order; several are grouped.

use rusqlite::types::Value;
use rusqlite::{Connection, Row, params_from_iter};

use crate::error::StoreResult;
use crate::model::{Location, SearchQuery, ThreadListQuery, ThreadPage, ThreadSummary};
use crate::read::{MailboxThreadRow, thread_message_ids, thread_summary};
use crate::rows::{count, load_locations};
use crate::store::{Store, sql_limit, sql_offset};

impl Store {
  /// Threads with messages in any of `query.mailbox_ids`, newest first (by their newest message there), paged.
  /// Counts are summed over those mailboxes; `total` counts distinct matching threads.
  ///
  /// # Errors
  /// Database errors.
  pub fn list_threads(&self, query: &ThreadListQuery) -> StoreResult<ThreadPage> {
    if query.mailbox_ids.is_empty() {
      return Ok(ThreadPage {
        threads: Vec::new(),
        total: 0,
      });
    }
    let tx = self.conn.unchecked_transaction()?;
    let (page_sql, mut values) = thread_page_sql(query);
    let total_sql = format!("SELECT COUNT(*) FROM ({page_sql})");
    let total = count(
      tx.prepare_cached(&total_sql)?
        .query_row(params_from_iter(&values), |row| row.get(0))?,
    );
    values.push(Value::Integer(sql_limit(query.limit)));
    values.push(Value::Integer(sql_offset(query.offset)));
    let page = tx
      .prepare_cached(&format!(
        "{page_sql} ORDER BY newest DESC, thread_id DESC LIMIT ?{} OFFSET ?{}",
        values.len() - 1,
        values.len()
      ))?
      .query_map(params_from_iter(&values), thread_row)?
      .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut threads = Vec::with_capacity(page.len());
    for row in page {
      if let Some(summary) = thread_summary(&tx, row)? {
        threads.push(summary);
      }
    }
    tx.finish()?;
    Ok(ThreadPage { threads, total })
  }

  /// Stream one account's merge window and count all matches in the same snapshot. Unlike a single page,
  /// the window can span several pages. Apply attachment and unread refinements before skipping rows.
  ///
  /// # Errors
  /// Database errors.
  pub fn thread_window(
    &self,
    query: &ThreadListQuery,
    messages: Option<&SearchQuery>,
    keep_attachment: impl Fn(&str, Option<&str>) -> bool,
    unread: impl Fn(&[Location]) -> bool,
    mut visit: impl FnMut(ThreadSummary),
  ) -> StoreResult<u64> {
    let tx = self.conn.unchecked_transaction()?;
    let mut matched = messages
      .map(|search| crate::search::matching_thread_ids(&tx, search, keep_attachment))
      .transpose()?;
    let end = query.offset.saturating_add(query.limit);
    let mut total = 0_usize;
    if !query.mailbox_ids.is_empty() {
      let (sql, values) = thread_page_sql(query);
      let mut statement = tx.prepare(&format!("{sql} ORDER BY newest DESC, thread_id DESC"))?;
      let mut rows = statement.query(params_from_iter(values))?;
      while matched.as_ref().is_none_or(|ids| !ids.is_empty()) {
        let Some(row) = rows.next()? else {
          break;
        };
        let id = row.get(0)?;
        if matched.as_mut().is_some_and(|ids| !ids.remove(&id)) || (query.unread_only && !has_unread(&tx, id, &unread)?)
        {
          continue;
        }
        if total >= query.offset
          && total < end
          && let Some(summary) = thread_summary(&tx, thread_row(row)?)?
        {
          visit(summary);
        }
        total += 1;
      }
    }
    tx.finish()?;
    Ok(total as u64)
  }
}

fn has_unread(conn: &Connection, thread: i64, unread: &impl Fn(&[Location]) -> bool) -> StoreResult<bool> {
  for id in thread_message_ids(conn, thread)? {
    if unread(&load_locations(conn, id)?) {
      return Ok(true);
    }
  }
  Ok(false)
}

fn thread_row(row: &Row<'_>) -> rusqlite::Result<MailboxThreadRow> {
  Ok(MailboxThreadRow {
    thread_id: row.get(0)?,
    last_date: row.get(1)?,
    message_count: count(row.get(2)?),
    unread_count: count(row.get(3)?),
    flagged_count: count(row.get(4)?),
  })
}

/// The unordered, unpaged selection for `query` (columns: thread_id, newest, message_count, unread_count,
/// flagged_count) and its parameters.
pub(crate) fn thread_page_sql(query: &ThreadListQuery) -> (String, Vec<Value>) {
  let mut values: Vec<Value> = Vec::new();
  let mut param = |value: i64| {
    values.push(Value::Integer(value));
    format!("?{}", values.len())
  };
  let join = match query.min_message_count {
    Some(min) => format!(
      " JOIN threads t ON t.id = mt.thread_id AND t.message_count >= {}",
      param(i64::try_from(min).unwrap_or(i64::MAX))
    ),
    None => String::new(),
  };
  // A thread with any message in these mailboxes is left out (mailbox_threads_thread keeps it index-backed).
  let absent = if query.absent_from_mailbox_ids.is_empty() {
    String::new()
  } else {
    let ids = query
      .absent_from_mailbox_ids
      .iter()
      .map(|id| param(*id))
      .collect::<Vec<_>>()
      .join(", ");
    format!(
      " AND NOT EXISTS (SELECT 1 FROM mailbox_threads ax WHERE ax.thread_id = mt.thread_id AND ax.mailbox_id IN \
       ({ids}) AND ax.message_count > 0)"
    )
  };
  let sql = if let [mailbox] = query.mailbox_ids.as_slice() {
    let unread = if query.unread_only {
      " AND mt.unread_count > 0"
    } else {
      ""
    };
    let mut sql = format!(
      "SELECT mt.thread_id, mt.last_date AS newest, mt.message_count, mt.unread_count, mt.flagged_count \
       FROM mailbox_threads mt{join} WHERE mt.mailbox_id = {}{unread}{absent}",
      param(*mailbox)
    );
    if let Some(after) = query.after {
      sql.push_str(&format!(" AND mt.last_date >= {}", param(after)));
    }
    if let Some(before) = query.before {
      sql.push_str(&format!(" AND mt.last_date < {}", param(before)));
    }
    sql
  } else {
    let ids = query
      .mailbox_ids
      .iter()
      .map(|id| param(*id))
      .collect::<Vec<_>>()
      .join(", ");
    let mut having = Vec::new();
    // A read reply in another mailbox still determines the thread's date and position.
    if query.unread_only {
      having.push("SUM(mt.unread_count) > 0".to_owned());
    }
    if let Some(after) = query.after {
      having.push(format!("MAX(mt.last_date) >= {}", param(after)));
    }
    if let Some(before) = query.before {
      having.push(format!("MAX(mt.last_date) < {}", param(before)));
    }
    let having = if having.is_empty() {
      String::new()
    } else {
      format!(" HAVING {}", having.join(" AND "))
    };
    format!(
      "SELECT mt.thread_id, MAX(mt.last_date) AS newest, SUM(mt.message_count), SUM(mt.unread_count), \
       SUM(mt.flagged_count) FROM mailbox_threads mt{join} WHERE mt.mailbox_id IN ({ids}){absent} \
       GROUP BY mt.thread_id{having}"
    )
  };
  (sql, values)
}
