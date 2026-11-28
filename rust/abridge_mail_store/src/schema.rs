//! The schema, created in one transaction and tracked by `PRAGMA user_version`. The store is a cache of the server,
//! so a file written by any other schema version is not migrated: opening it fails with
//! [`StoreError::SchemaMismatch`] and the caller deletes and rebuilds it.

use rusqlite::Connection;

use crate::error::{StoreError, StoreResult};

/// Schema version this build writes. Version 2: attachment sizes are decoded sizes. Version 3: attachments are
/// listed from `BODYSTRUCTURE` before bodies are fetched. Version 4: replies join threads by subject across 90 days,
/// threads merged away keep resolving through `thread_aliases`, and thread ids are never reused. Version 5: thread
/// counts leave out drafts whose only location is Trash.
pub const SCHEMA_VERSION: i64 = 6;

const SCHEMA: &str = r"
CREATE TABLE mailboxes (
  id INTEGER PRIMARY KEY,
  path TEXT NOT NULL UNIQUE,
  delimiter TEXT,
  role TEXT,
  attributes TEXT NOT NULL DEFAULT '',
  uidvalidity INTEGER,
  uidnext INTEGER,
  highestmodseq INTEGER,
  server_exists INTEGER,
  last_sync_utc INTEGER
);
CREATE INDEX mailboxes_role ON mailboxes(role) WHERE role IS NOT NULL;

CREATE TABLE threads (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  subject TEXT NOT NULL DEFAULT '',
  normalized_subject TEXT NOT NULL DEFAULT '',
  first_date INTEGER NOT NULL DEFAULT 0,
  last_date INTEGER NOT NULL DEFAULT 0,
  message_count INTEGER NOT NULL DEFAULT 0,
  unread_count INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX threads_subject ON threads(normalized_subject, last_date);

CREATE TABLE thread_aliases (
  alias INTEGER PRIMARY KEY,
  thread_id INTEGER NOT NULL REFERENCES threads(id) ON DELETE CASCADE
);
CREATE INDEX thread_aliases_thread ON thread_aliases(thread_id);

CREATE TABLE owner_addresses (
  address TEXT PRIMARY KEY
) WITHOUT ROWID;

CREATE TABLE thread_keys (
  key TEXT PRIMARY KEY,
  thread_id INTEGER NOT NULL REFERENCES threads(id) ON DELETE CASCADE
) WITHOUT ROWID;
CREATE INDEX thread_keys_thread ON thread_keys(thread_id);

CREATE TABLE messages (
  id INTEGER PRIMARY KEY,
  identity TEXT NOT NULL UNIQUE,
  message_id TEXT,
  in_reply_to TEXT,
  references_list TEXT NOT NULL DEFAULT '',
  subject TEXT NOT NULL DEFAULT '',
  normalized_subject TEXT NOT NULL DEFAULT '',
  date INTEGER NOT NULL,
  internal_date INTEGER,
  size INTEGER,
  snippet TEXT,
  has_attachments INTEGER NOT NULL DEFAULT 0,
  list_id TEXT,
  list_unsubscribe TEXT,
  body_state INTEGER NOT NULL DEFAULT 0,
  body_markdown TEXT,
  quoted_markdown TEXT,
  signature TEXT,
  body_source TEXT,
  thread_id INTEGER NOT NULL REFERENCES threads(id),
  orphaned_at INTEGER
);
CREATE INDEX messages_thread ON messages(thread_id, date);
CREATE INDEX messages_date ON messages(date);
CREATE INDEX messages_body_pending ON messages(date) WHERE body_state = 0 AND orphaned_at IS NULL;
CREATE INDEX messages_orphaned ON messages(orphaned_at) WHERE orphaned_at IS NOT NULL;

CREATE TABLE message_addresses (
  message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
  kind INTEGER NOT NULL,
  position INTEGER NOT NULL,
  name TEXT,
  address TEXT NOT NULL,
  PRIMARY KEY (message_id, kind, position)
) WITHOUT ROWID;

CREATE TABLE locations (
  mailbox_id INTEGER NOT NULL REFERENCES mailboxes(id) ON DELETE CASCADE,
  uid INTEGER NOT NULL,
  message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
  modseq INTEGER,
  seen INTEGER NOT NULL DEFAULT 0,
  flagged INTEGER NOT NULL DEFAULT 0,
  answered INTEGER NOT NULL DEFAULT 0,
  draft INTEGER NOT NULL DEFAULT 0,
  deleted INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (mailbox_id, uid)
) WITHOUT ROWID;
CREATE INDEX locations_message ON locations(message_id, mailbox_id);
CREATE INDEX locations_mailbox_state ON locations(mailbox_id, deleted, seen);

CREATE TABLE mailbox_threads (
  mailbox_id INTEGER NOT NULL REFERENCES mailboxes(id) ON DELETE CASCADE,
  thread_id INTEGER NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
  last_date INTEGER NOT NULL,
  message_count INTEGER NOT NULL,
  unread_count INTEGER NOT NULL,
  flagged_count INTEGER NOT NULL,
  PRIMARY KEY (mailbox_id, thread_id)
) WITHOUT ROWID;
CREATE INDEX mailbox_threads_recent ON mailbox_threads(mailbox_id, last_date DESC, thread_id DESC);
CREATE INDEX mailbox_threads_unread ON mailbox_threads(mailbox_id, last_date DESC, thread_id DESC)
  WHERE unread_count > 0;
CREATE INDEX mailbox_threads_thread ON mailbox_threads(thread_id);

CREATE TABLE attachments (
  id INTEGER PRIMARY KEY,
  message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
  part_path TEXT NOT NULL,
  filename TEXT,
  mime_type TEXT NOT NULL,
  size INTEGER,
  content_id TEXT,
  inline INTEGER NOT NULL DEFAULT 0,
  bytes BLOB,
  extracted_text TEXT,
  UNIQUE (message_id, part_path)
);

CREATE TABLE sync_state (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE pending_operations (
  id INTEGER PRIMARY KEY,
  kind TEXT NOT NULL,
  payload BLOB NOT NULL,
  created_at INTEGER NOT NULL,
  attempts INTEGER NOT NULL DEFAULT 0,
  last_error TEXT,
  next_attempt_at INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX pending_operations_due ON pending_operations(next_attempt_at, id);

CREATE VIRTUAL TABLE message_fts USING fts5(
  subject, sender, recipients, body, attachments,
  content = '',
  contentless_delete = 1,
  tokenize = 'unicode61 remove_diacritics 2',
  prefix = '2 3'
);
INSERT INTO message_fts(message_fts, rank) VALUES ('rank', 'bm25(8.0, 4.0, 2.0, 1.0, 1.5)');
";

/// Creates the schema in a new file; refuses a file of any other version.
pub(crate) fn migrate(conn: &mut Connection) -> StoreResult<()> {
  let found: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
  if found == SCHEMA_VERSION {
    return Ok(());
  }
  if found != 0 {
    return Err(StoreError::SchemaMismatch {
      found,
      supported: SCHEMA_VERSION,
    });
  }
  let tx = conn.transaction()?;
  tx.execute_batch(SCHEMA)?;
  tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
  tx.commit()?;
  tracing::debug!(version = SCHEMA_VERSION, "created mail store schema");
  Ok(())
}
