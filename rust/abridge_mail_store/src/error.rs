//! Typed store errors with stable snake_case codes.

use std::io;
use std::path::PathBuf;

/// Every failure the store reports.
///
/// Messages never carry key material: the key pragma's failures are mapped to [`StoreError::KeyRejected`] or
/// [`StoreError::CipherUnavailable`] without the underlying SQLite error, whose text could quote the statement.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
  /// The database exists but the key does not decrypt it, or the file is not an encrypted store.
  #[error("the database key does not open this mail store; nothing was changed")]
  KeyRejected,
  /// The key was not 64 hexadecimal characters.
  #[error("the database key must be 64 hexadecimal characters (32 bytes)")]
  InvalidKey,
  /// SQLite was built without SQLCipher (`PRAGMA cipher_version` is empty).
  #[error("SQLCipher is not available, so the mail store cannot be encrypted")]
  CipherUnavailable,
  /// SQLite was built without FTS5.
  #[error("SQLite was built without FTS5, so the mail store cannot index mail")]
  Fts5Unavailable,
  /// The database was written by another schema version; the cache must be deleted and rebuilt.
  #[error("the mail store schema version {found} differs from this build's version {supported}")]
  SchemaMismatch {
    /// Version found in the file.
    found: i64,
    /// Version this build writes.
    supported: i64,
  },
  /// A referenced row does not exist.
  #[error("no cached {kind} {id}; it may have been removed by a sync")]
  NotFound {
    /// What was looked up (`mailbox`, `message`, `attachment`, `thread`, `operation`).
    kind: &'static str,
    /// The row id that was missing.
    id: i64,
  },
  /// The caller passed a value the store cannot use.
  #[error("invalid input: {0}")]
  InvalidInput(String),
  /// A file system operation failed.
  #[error("{operation} failed for {path}: {source}")]
  Io {
    /// What the store was doing.
    operation: &'static str,
    /// The file or directory involved.
    path: PathBuf,
    /// The OS error.
    #[source]
    source: io::Error,
  },
  /// SQLite failed.
  #[error("mail store database error: {0}")]
  Database(#[from] rusqlite::Error),
}

impl StoreError {
  /// Stable snake_case code for agent-facing errors and status.
  #[must_use]
  pub const fn code(&self) -> &'static str {
    match self {
      Self::KeyRejected => "key_rejected",
      Self::InvalidKey => "invalid_key",
      Self::CipherUnavailable => "cipher_unavailable",
      Self::Fts5Unavailable => "fts5_unavailable",
      Self::SchemaMismatch { .. } => "schema_mismatch",
      Self::NotFound { .. } => "not_found",
      Self::InvalidInput(_) => "invalid_input",
      Self::Io { .. } => "io_error",
      Self::Database(_) => "database_error",
    }
  }

  pub(crate) fn io(operation: &'static str, path: impl Into<PathBuf>, source: io::Error) -> Self {
    Self::Io {
      operation,
      path: path.into(),
      source,
    }
  }
}

/// Result alias for store calls.
pub type StoreResult<T> = Result<T, StoreError>;
