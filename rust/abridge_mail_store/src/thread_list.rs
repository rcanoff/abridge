//! Thread lists: threads with messages in one or more mailboxes, newest first by their newest message there, with
//! unread, date, and size filters. One mailbox reads `mailbox_threads` rows in index order; several are grouped.

use rusqlite::params_from_iter;
use rusqlite::types::Value;

use crate::error::StoreResult;
use crate::model::{ThreadListQuery, ThreadPage};
use crate::read::{MailboxThreadRow, thread_summary};
use crate::rows::count;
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
      .query_map(params_from_iter(&values), |row| {
        Ok(MailboxThreadRow {
          thread_id: row.get(0)?,
          last_date: row.get(1)?,
          message_count: count(row.get(2)?),
          unread_count: count(row.get(3)?),
          flagged_count: count(row.get(4)?),
        })
      })?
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
  let unread = if query.unread_only {
    " AND mt.unread_count > 0"
  } else {
    ""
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
  let unread = format!("{unread}{absent}");
  let sql = if let [mailbox] = query.mailbox_ids.as_slice() {
    let mut sql = format!(
      "SELECT mt.thread_id, mt.last_date AS newest, mt.message_count, mt.unread_count, mt.flagged_count \
       FROM mailbox_threads mt{join} WHERE mt.mailbox_id = {}{unread}",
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
       SUM(mt.flagged_count) FROM mailbox_threads mt{join} WHERE mt.mailbox_id IN ({ids}){unread} \
       GROUP BY mt.thread_id{having}"
    )
  };
  (sql, values)
}
