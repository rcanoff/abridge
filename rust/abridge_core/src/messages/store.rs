//! Read-only access to `chat.db`. Every tool call reads one snapshot: a read transaction, so the chats, messages,
//! reactions, and attachments it sees come from the same commit even while Messages writes.

use rusqlite::{Connection, ErrorCode, OpenFlags};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::error::MessagesError;
use super::scope;

/// Seconds between the Unix epoch and Apple's reference date, 2001-01-01T00:00:00Z.
const APPLE_EPOCH_UNIX_SECONDS: i128 = 978_307_200;
const NANOS_PER_SECOND: i128 = 1_000_000_000;
/// Older stores keep seconds, newer ones nanoseconds; a value below this is seconds (about the year 5170).
const SECONDS_CEILING: i64 = 100_000_000_000;

/// Runs `read` inside one read transaction over a read-only connection.
pub(crate) fn with_snapshot<T>(
  path: &Path,
  read: impl FnOnce(&Connection) -> Result<T, MessagesError>,
) -> Result<T, MessagesError> {
  with_scoped_snapshot(path, None, read)
}

/// Run inside one snapshot. A selection narrows it before the first provider query.
pub(crate) fn with_scoped_snapshot<T>(
  path: &Path,
  chat_ids: Option<&[String]>,
  read: impl FnOnce(&Connection) -> Result<T, MessagesError>,
) -> Result<T, MessagesError> {
  with_snapshot_until(path, chat_ids, None, read)
}

/// Bound the entire poll, including the registry lock and the SQL that constructs its private projection.
pub(super) fn with_snapshot_until<T>(
  path: &Path,
  chat_ids: Option<&[String]>,
  deadline: Option<Instant>,
  read: impl FnOnce(&Connection) -> Result<T, MessagesError>,
) -> Result<T, MessagesError> {
  with_read_transaction(path, chat_ids.is_some(), |conn| {
    if let Some(end) = deadline {
      // Confirmation already retries. A busy database must not add another wait on top of that loop.
      conn.busy_timeout(Duration::ZERO)?;
      conn.progress_handler(1_000, Some(move || Instant::now() >= end))?;
    }
    if let Some(ids) = chat_ids {
      scope::apply(path, conn, ids, deadline)?;
    } else {
      scope::observe(path, conn, deadline)?;
    }
    if deadline.is_some_and(|end| Instant::now() >= end) {
      return Err(MessagesError::new(
        "messages_error",
        "the Messages store read timed out",
      ));
    }
    read(conn)
  })
}

/// Settings handles group issuance and retirement together on its own first read.
pub(super) fn with_read_transaction<T>(
  path: &Path,
  projection: bool,
  read: impl FnOnce(&Connection) -> Result<T, MessagesError>,
) -> Result<T, MessagesError> {
  #[cfg(test)]
  if take_snapshot_fault() {
    return Err(MessagesError::new("messages_error", "database is locked"));
  }
  let conn = open_read_only(path)?;
  if projection {
    // Keep the entire private projection in memory. This must precede the transaction.
    conn.execute_batch("PRAGMA temp_store=MEMORY")?;
  }
  let tx = conn.unchecked_transaction()?;
  let result = read(&tx);
  tx.rollback()?;
  result
}

// Snapshots this thread may still take before every later one fails; `None` means no fault.
#[cfg(test)]
thread_local! {
  static SNAPSHOTS_LEFT: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn take_snapshot_fault() -> bool {
  SNAPSHOTS_LEFT.with(|cell| match cell.get() {
    None => false,
    Some(0) => true,
    Some(left) => {
      cell.set(Some(left - 1));
      false
    }
  })
}

/// After `ok` more snapshots on this thread, every snapshot fails as a locked store until the guard drops.
#[cfg(test)]
pub(crate) struct SnapshotFaultGuard;

#[cfg(test)]
impl Drop for SnapshotFaultGuard {
  fn drop(&mut self) {
    SNAPSHOTS_LEFT.with(|cell| cell.set(None));
  }
}

#[cfg(test)]
pub(crate) fn fail_snapshots_after(ok: u32) -> SnapshotFaultGuard {
  SNAPSHOTS_LEFT.with(|cell| cell.set(Some(ok)));
  SnapshotFaultGuard
}

fn open_read_only(path: &Path) -> Result<Connection, MessagesError> {
  if matches!(path.try_exists(), Ok(false)) {
    return Err(MessagesError::new(
      "messages_store_not_found",
      "the Messages store (~/Library/Messages/chat.db) was not found; Messages has not been set up on the server Mac",
    ));
  }
  let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)
    .map_err(|error| {
      if is_access_error(&error) {
        MessagesError::new(
          "folder_access_required",
          "ABridge cannot read Messages; choose the Messages folder in macOS Access on the server Mac",
        )
      } else {
        MessagesError::new("messages_error", format!("unable to open the Messages store: {error}"))
      }
    })?;
  conn.execute_batch("PRAGMA query_only=ON")?;
  conn.busy_timeout(Duration::from_millis(500))?;
  Ok(conn)
}

fn is_access_error(error: &rusqlite::Error) -> bool {
  match error {
    rusqlite::Error::SqliteFailure(sqlite, _) => matches!(
      sqlite.code,
      ErrorCode::CannotOpen
        | ErrorCode::PermissionDenied
        | ErrorCode::AuthorizationForStatementDenied
        | ErrorCode::SystemIoFailure
    ),
    _ => false,
  }
}

/// The home folder a store path lives in: `<home>/Library/Messages/chat.db`. Attachment paths starting with `~/`
/// resolve against it, so a fixture store under a temporary home finds its own files.
pub(crate) fn home_of(store: &Path) -> Option<PathBuf> {
  Some(store.parent()?.parent()?.parent()?.to_path_buf())
}

/// An Apple timestamp (`message.date` and friends) as nanoseconds since the Unix epoch. 0 means unset.
pub(crate) fn apple_to_unix_nanos(raw: i64) -> Option<i128> {
  if raw == 0 {
    return None;
  }
  let since_reference = if raw.abs() < SECONDS_CEILING {
    i128::from(raw) * NANOS_PER_SECOND
  } else {
    i128::from(raw)
  };
  Some(since_reference + APPLE_EPOCH_UNIX_SECONDS * NANOS_PER_SECOND)
}

/// Nanoseconds since the Unix epoch as an Apple nanosecond timestamp, for SQL bounds.
pub(crate) fn unix_nanos_to_apple(nanos: i128) -> i64 {
  let apple = nanos - APPLE_EPOCH_UNIX_SECONDS * NANOS_PER_SECOND;
  i64::try_from(apple).unwrap_or(if apple < 0 { i64::MIN } else { i64::MAX })
}

/// Local wall time with a numeric offset in the server Mac's zone.
pub(crate) fn format_apple_date(raw: i64) -> Option<String> {
  crate::datetime::format_unix_nanos_local(apple_to_unix_nanos(raw)?)
}

#[cfg(test)]
mod tests {
  use super::{apple_to_unix_nanos, format_apple_date, home_of, unix_nanos_to_apple};
  use std::path::Path;

  #[test]
  fn converts_apple_nanoseconds_and_seconds() {
    assert_eq!(apple_to_unix_nanos(0), None);
    assert_eq!(apple_to_unix_nanos(1), Some(978_307_201_000_000_000));
    assert_eq!(
      apple_to_unix_nanos(1_000_000_000_000),
      Some(978_307_200_000_000_000 + 1_000_000_000_000)
    );
    assert_eq!(unix_nanos_to_apple(978_307_200_000_000_000), 0);
    assert_eq!(
      format_apple_date(86_400_000_000_000).as_deref(),
      Some("2001-01-02T00:00:00Z")
    );
  }

  #[test]
  fn finds_the_home_of_a_store() {
    assert_eq!(
      home_of(Path::new("/Users/jpark/Library/Messages/chat.db")).as_deref(),
      Some(Path::new("/Users/jpark"))
    );
  }
}
