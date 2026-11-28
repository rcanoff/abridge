//! Internal checks: the hot queries never scan a table without an index, and open applies the security pragmas.

use rusqlite::params_from_iter;

use crate::model::{SearchQuery, ThreadListQuery};
use crate::read::BODY_PENDING_SQL;
use crate::search::build_sql;
use crate::{DatabaseKey, Store};

fn plan(store: &Store, sql: &str, values: Vec<rusqlite::types::Value>) -> Vec<String> {
  let mut statement = store.conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
  statement
    .query_map(params_from_iter(values), |row| row.get::<_, String>(3))
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

fn assert_indexed(lines: &[String], sql: &str) {
  for line in lines {
    if line.starts_with("SCAN") {
      assert!(
        line.contains("USING INDEX") || line.contains("USING COVERING INDEX") || line.contains("VIRTUAL TABLE"),
        "unindexed scan `{line}` in {sql}"
      );
    }
    assert!(
      !line.contains("USE TEMP B-TREE FOR ORDER BY") || sql.contains("f.rank"),
      "sort without index `{line}`"
    );
  }
}

#[test]
fn hot_queries_use_indexes() {
  use rusqlite::types::Value::Integer;
  let dir = tempfile::tempdir().unwrap();
  let store = Store::open(dir.path().join("plan.db"), &DatabaseKey::from_bytes([3; 32])).unwrap();
  let lists = [
    ThreadListQuery {
      mailbox_ids: vec![1],
      ..ThreadListQuery::default()
    },
    ThreadListQuery {
      mailbox_ids: vec![1],
      unread_only: true,
      after: Some(0),
      min_message_count: Some(2),
      ..ThreadListQuery::default()
    },
  ];
  for query in &lists {
    let (sql, values) = crate::thread_list::thread_page_sql(query);
    let sql = format!("{sql} ORDER BY newest DESC, thread_id DESC LIMIT 50");
    assert_indexed(&plan(&store, &sql, values), &sql);
  }
  assert_indexed(&plan(&store, BODY_PENDING_SQL, vec![Integer(50)]), BODY_PENDING_SQL);
  let queries = [
    SearchQuery {
      limit: 50,
      mailbox_ids: vec![1],
      unread: Some(true),
      ..SearchQuery::default()
    },
    SearchQuery {
      text: "plan".to_owned(),
      limit: 50,
      mailbox_ids: vec![1],
      ..SearchQuery::default()
    },
    SearchQuery {
      from: Some("riley".to_owned()),
      after: Some(0),
      limit: 50,
      ..SearchQuery::default()
    },
  ];
  for query in &queries {
    let (sql, values) = build_sql(query, false);
    let lines = plan(&store, &sql, values);
    assert_indexed(&lines, &sql);
    assert!(
      lines.iter().any(|line| line.contains("locations_message")),
      "location filter not per message: {lines:?}"
    );
  }
}

#[test]
fn open_applies_security_pragmas() {
  let dir = tempfile::tempdir().unwrap();
  let store = Store::open(dir.path().join("pragmas.db"), &DatabaseKey::from_bytes([4; 32])).unwrap();
  let text = |sql: &str| store.conn.query_row(sql, [], |row| row.get::<_, String>(0)).unwrap();
  let number = |sql: &str| store.conn.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
  assert!(!text("PRAGMA cipher_version").is_empty());
  assert_eq!(text("PRAGMA cipher_memory_security"), "1");
  assert_eq!(number("PRAGMA secure_delete"), 1);
  assert_eq!(text("PRAGMA journal_mode"), "wal");
  assert_eq!(number("PRAGMA foreign_keys"), 1);
  assert_eq!(number("PRAGMA temp_store"), 2);
  assert_eq!(number("SELECT sqlite_compileoption_used('ENABLE_FTS5')"), 1);
}
