//! Encryption at rest, key handling, file protection, migrations.

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use abridge_mail_store::{DatabaseKey, SCHEMA_VERSION, Store, StoreError};
use common::{BASE_DATE, body, delta, envelope, jordan, key, new_message, open, riley, standard_mailboxes};
use rusqlite::{Connection, ErrorCode};

const SECRET_SUBJECT: &str = "Zebra lantern quarterly ledger";
const SECRET_BODY: &str = "Tangerine marmalade protocol for the harbor office";

fn contains(haystack: &[u8], needle: &str) -> bool {
  haystack.windows(needle.len()).any(|window| window == needle.as_bytes())
}

fn scan(path: &Path) -> Vec<(String, usize)> {
  let mut scanned = Vec::new();
  for suffix in ["", "-wal", "-shm"] {
    let file = Path::new(&format!("{}{suffix}", path.display())).to_path_buf();
    let Ok(bytes) = fs::read(&file) else { continue };
    for needle in [
      SECRET_SUBJECT,
      SECRET_BODY,
      "Tangerine",
      "jpark@example.com",
      "SQLite format 3",
    ] {
      assert!(
        !contains(&bytes, needle),
        "{needle:?} found in plaintext in {}",
        file.display()
      );
    }
    scanned.push((suffix.to_owned(), bytes.len()));
  }
  scanned
}

fn seed_secret(store: &mut Store) {
  let (inbox, _, _) = standard_mailboxes(store);
  let message = new_message(
    1,
    envelope("secret@example.com", SECRET_SUBJECT, BASE_DATE, jordan(), riley()),
  );
  let outcome = store.apply_delta(inbox.id, &delta(7, vec![message])).unwrap();
  store.set_body(outcome.messages[0].1, &body(SECRET_BODY)).unwrap();
}

#[test]
fn no_plaintext_in_database_wal_or_shm() {
  let mut fixture = open();
  seed_secret(&mut fixture.store);
  // While open, the WAL holds the recent writes.
  let scanned = scan(&fixture.path);
  let wal = scanned
    .iter()
    .find(|(suffix, _)| suffix == "-wal")
    .expect("WAL exists while open");
  assert!(wal.1 > 0, "WAL has frames");
  assert!(
    scanned.iter().any(|(suffix, _)| suffix == "-shm"),
    "SHM exists while open"
  );
  // And the search index really holds the text.
  let hits = fixture.store.search(&abridge_mail_store::SearchQuery {
    text: "tangerine".to_owned(),
    limit: 10,
    ..Default::default()
  });
  assert_eq!(hits.unwrap().len(), 1);
  drop(fixture.store);
  scan(&fixture.path);
}

#[test]
fn wrong_key_is_rejected() {
  let mut fixture = open();
  seed_secret(&mut fixture.store);
  drop(fixture.store);
  let error = Store::open(&fixture.path, &DatabaseKey::from_bytes([0x43; 32])).unwrap_err();
  assert!(matches!(error, StoreError::KeyRejected), "{error:?}");
  assert_eq!(error.code(), "key_rejected");
  // The right key still opens it with the data intact.
  let store = Store::open(&fixture.path, &key()).unwrap();
  assert_eq!(store.stats().unwrap().message_count, 1);
}

#[test]
fn plain_sqlite_cannot_read_it() {
  let mut fixture = open();
  seed_secret(&mut fixture.store);
  drop(fixture.store);
  let conn = Connection::open(&fixture.path).unwrap();
  let error = conn
    .query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get::<_, i64>(0))
    .unwrap_err();
  assert_eq!(error.sqlite_error_code(), Some(ErrorCode::NotADatabase), "{error:?}");
}

#[test]
fn files_are_private_and_excluded_from_backup() {
  let mut fixture = open();
  seed_secret(&mut fixture.store);
  let dir = fixture.path.parent().unwrap();
  assert_eq!(fs::metadata(dir).unwrap().permissions().mode() & 0o777, 0o700);
  for suffix in ["", "-wal", "-shm"] {
    let file = format!("{}{suffix}", fixture.path.display());
    assert_eq!(
      fs::metadata(&file).unwrap().permissions().mode() & 0o777,
      0o600,
      "{file}"
    );
    #[cfg(target_os = "macos")]
    {
      let value = xattr::get(&file, abridge_mail_store::BACKUP_EXCLUDE_XATTR).unwrap();
      assert!(
        value.is_some_and(|value| contains(&value, "com.apple.backupd")),
        "{file} not excluded"
      );
    }
  }
  #[cfg(target_os = "macos")]
  assert!(
    xattr::get(dir, abridge_mail_store::BACKUP_EXCLUDE_XATTR)
      .unwrap()
      .is_some()
  );
}

#[test]
fn destroy_removes_every_file() {
  let mut fixture = open();
  seed_secret(&mut fixture.store);
  let path = fixture.path.clone();
  drop(fixture.store);
  // Reopen so the WAL and SHM exist again, then close and destroy.
  drop(Store::open(&path, &key()).unwrap());
  Store::destroy(&path).unwrap();
  for suffix in ["", "-wal", "-shm", "-journal"] {
    assert!(
      !Path::new(&format!("{}{suffix}", path.display())).exists(),
      "{suffix} left behind"
    );
  }
  // Destroying again is fine.
  Store::destroy(&path).unwrap();
}

fn keyed_connection(path: &Path) -> Connection {
  let conn = Connection::open(path).unwrap();
  conn
    .execute_batch(&format!("PRAGMA key = \"x'{}'\";", "42".repeat(32)))
    .unwrap();
  conn
}

#[test]
fn migrations_set_version_and_refuse_newer_schemas() {
  let fixture = open();
  drop(fixture.store);
  let conn = keyed_connection(&fixture.path);
  let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0)).unwrap();
  assert_eq!(version, SCHEMA_VERSION);
  let tables: i64 = conn
    .query_row(
      "SELECT count(*) FROM sqlite_master WHERE name IN ('messages', 'locations', 'threads', 'message_fts')",
      [],
      |row| row.get(0),
    )
    .unwrap();
  assert_eq!(tables, 4);
  drop(conn);
  // Reopening at the current version applies nothing and keeps data.
  drop(Store::open(&fixture.path, &key()).unwrap());
  let conn = keyed_connection(&fixture.path);
  conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1).unwrap();
  drop(conn);
  let error = Store::open(&fixture.path, &key()).unwrap_err();
  assert!(
    matches!(error, StoreError::SchemaMismatch { found, .. } if found == SCHEMA_VERSION + 1),
    "{error:?}"
  );
  // An older cache (version 1 stored transfer-encoded attachment sizes) is refused too, so it is rebuilt.
  let conn = keyed_connection(&fixture.path);
  conn.pragma_update(None, "user_version", SCHEMA_VERSION - 1).unwrap();
  drop(conn);
  let error = Store::open(&fixture.path, &key()).unwrap_err();
  assert_eq!(error.code(), "schema_mismatch", "{error:?}");
}

#[test]
fn key_hex_parsing_matches_raw_bytes() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("hex.db");
  drop(Store::open(&path, &DatabaseKey::from_hex(&"42".repeat(32)).unwrap()).unwrap());
  assert!(Store::open(&path, &key()).is_ok());
  assert!(matches!(DatabaseKey::from_hex("not hex"), Err(StoreError::InvalidKey)));
}
