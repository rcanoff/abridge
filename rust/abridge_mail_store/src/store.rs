//! Opening, keying, and checking the encrypted database.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, ErrorCode, OpenFlags, OptionalExtension};

use crate::error::{StoreError, StoreResult};
use crate::files;
use crate::key::DatabaseKey;
use crate::schema;

/// How long a writer waits for another connection's lock.
pub const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// One account's encrypted mail cache.
///
/// Blocking: call it from a blocking thread (`spawn_blocking` or a dedicated thread), never on an async worker.
/// `Store` is `Send` but not `Sync`; share one behind a mutex, or open a second `Store` on the same path for
/// concurrent reads (WAL lets readers run beside the writer).
pub struct Store {
  pub(crate) conn: Connection,
  path: PathBuf,
}

impl std::fmt::Debug for Store {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("Store")
      .field("path", &self.path)
      .finish_non_exhaustive()
  }
}

impl Store {
  /// Opens (creating when missing) the store at `path` with a raw 256-bit key.
  ///
  /// Creates the parent directory `0700`, the files `0600`, marks them excluded from backup, applies
  /// `cipher_memory_security`, `secure_delete`, WAL, foreign keys, and in-memory temp storage, checks that SQLCipher
  /// and FTS5 are present, and runs migrations.
  ///
  /// # Errors
  /// [`StoreError::KeyRejected`] when the key does not decrypt an existing file, [`StoreError::CipherUnavailable`],
  /// [`StoreError::Fts5Unavailable`], [`StoreError::SchemaMismatch`], I/O and database errors.
  pub fn open(path: impl AsRef<Path>, key: &DatabaseKey) -> StoreResult<Self> {
    let path = path.as_ref().to_path_buf();
    files::prepare_directory(&path)?;
    files::create_database_file(&path)?;
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let mut conn = Connection::open_with_flags(&path, flags)?;
    apply_key(&conn, key)?;
    configure(&conn)?;
    schema::migrate(&mut conn)?;
    files::protect_files(&path)?;
    tracing::debug!(path = %path.display(), "opened mail store");
    Ok(Self { conn, path })
  }

  /// Removes the database and its `-wal`, `-shm`, and `-journal` files. Close every `Store` on the path first.
  ///
  /// # Errors
  /// I/O errors other than a missing file.
  pub fn destroy(path: impl AsRef<Path>) -> StoreResult<()> {
    files::remove_store_files(path.as_ref())
  }

  /// The database path.
  #[must_use]
  pub fn path(&self) -> &Path {
    &self.path
  }
}

fn apply_key(conn: &Connection, key: &DatabaseKey) -> StoreResult<()> {
  conn.execute_batch("PRAGMA cipher_memory_security = ON;")?;
  // The statement text holds the key: never let its error (which may quote the SQL) escape.
  conn
    .execute_batch(key.pragma_sql().as_str())
    .map_err(|_| StoreError::CipherUnavailable)?;
  let version: Option<String> = conn
    .query_row("PRAGMA cipher_version", [], |row| row.get(0))
    .optional()
    .map_err(|_| StoreError::CipherUnavailable)?;
  if version.is_none_or(|version| version.trim().is_empty()) {
    return Err(StoreError::CipherUnavailable);
  }
  match conn.query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get::<_, i64>(0)) {
    Ok(_) => Ok(()),
    Err(rusqlite::Error::SqliteFailure(error, _)) if error.code == ErrorCode::NotADatabase => {
      Err(StoreError::KeyRejected)
    }
    Err(error) => Err(error.into()),
  }
}

fn configure(conn: &Connection) -> StoreResult<()> {
  conn.busy_timeout(BUSY_TIMEOUT)?;
  conn.execute_batch(
    "PRAGMA secure_delete = ON;
     PRAGMA foreign_keys = ON;
     PRAGMA temp_store = MEMORY;
     PRAGMA synchronous = NORMAL;",
  )?;
  let mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
  if !mode.eq_ignore_ascii_case("wal") {
    return Err(StoreError::InvalidInput(format!(
      "the mail store could not switch to WAL (journal mode {mode})"
    )));
  }
  let fts5: i64 = conn.query_row("SELECT sqlite_compileoption_used('ENABLE_FTS5')", [], |row| row.get(0))?;
  if fts5 != 1 {
    return Err(StoreError::Fts5Unavailable);
  }
  Ok(())
}

/// Current time as Unix seconds (UTC).
pub(crate) fn now_utc() -> i64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map_or(0, |elapsed| i64::try_from(elapsed.as_secs()).unwrap_or(0))
}

/// Caps a caller-supplied page size at [`crate::MAX_PAGE_LIMIT`] and converts it for SQL.
pub(crate) fn sql_limit(limit: usize) -> i64 {
  i64::try_from(limit.min(crate::model::MAX_PAGE_LIMIT)).unwrap_or(0)
}

/// Converts an offset for SQL.
pub(crate) fn sql_offset(offset: usize) -> i64 {
  i64::try_from(offset).unwrap_or(i64::MAX)
}
