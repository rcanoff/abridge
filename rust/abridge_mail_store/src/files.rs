//! File protection: `0700` directory, `0600` files, backup exclusion, and removal of a store's files.

use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io::ErrorKind;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::error::{StoreError, StoreResult};

/// Mode of the directory holding a store.
pub const DIR_MODE: u32 = 0o700;
/// Mode of the database and its `-wal`/`-shm` siblings.
pub const FILE_MODE: u32 = 0o600;
/// Extended attribute Time Machine reads for a sticky backup exclusion (what `tmutil addexclusion` writes).
pub const BACKUP_EXCLUDE_XATTR: &str = "com.apple.metadata:com_apple_backup_excludeItem";

/// Binary property list holding the string `com.apple.backupd`, the value `tmutil addexclusion` stores.
const BACKUP_EXCLUDE_VALUE: &[u8] = b"bplist00_\x10\x11com.apple.backupd\x08\
\x00\x00\x00\x00\x00\x00\x01\x01\
\x00\x00\x00\x00\x00\x00\x00\x01\
\x00\x00\x00\x00\x00\x00\x00\x00\
\x00\x00\x00\x00\x00\x00\x00\x1c";

/// Suffixes SQLite uses for files beside the database.
const SIBLING_SUFFIXES: [&str; 3] = ["-wal", "-shm", "-journal"];

/// The `-wal`, `-shm`, and `-journal` paths of a database path.
pub(crate) fn siblings(path: &Path) -> [PathBuf; 3] {
  SIBLING_SUFFIXES.map(|suffix| {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
  })
}

/// Creates the parent directory (`0700`) when missing, tightens it when it exists, and marks it excluded from backup.
pub(crate) fn prepare_directory(path: &Path) -> StoreResult<()> {
  let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) else {
    return Ok(());
  };
  DirBuilder::new()
    .recursive(true)
    .mode(DIR_MODE)
    .create(dir)
    .map_err(|source| StoreError::io("creating the mail data directory", dir, source))?;
  fs::set_permissions(dir, Permissions::from_mode(DIR_MODE))
    .map_err(|source| StoreError::io("setting the mail data directory mode", dir, source))?;
  exclude_from_backup(dir)
}

/// Creates the database file with mode `0600` when it does not exist, so SQLite never creates it with the umask.
pub(crate) fn create_database_file(path: &Path) -> StoreResult<()> {
  match OpenOptions::new()
    .write(true)
    .create_new(true)
    .mode(FILE_MODE)
    .open(path)
  {
    Ok(_) => Ok(()),
    Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(()),
    Err(source) => Err(StoreError::io("creating the mail database", path, source)),
  }
}

/// Sets `0600` and the backup exclusion on the database and whichever siblings exist.
pub(crate) fn protect_files(path: &Path) -> StoreResult<()> {
  protect_file(path)?;
  for sibling in siblings(path) {
    if sibling.exists() {
      protect_file(&sibling)?;
    }
  }
  Ok(())
}

fn protect_file(path: &Path) -> StoreResult<()> {
  fs::set_permissions(path, Permissions::from_mode(FILE_MODE))
    .map_err(|source| StoreError::io("setting the mail database file mode", path, source))?;
  exclude_from_backup(path)
}

/// Marks a file or directory excluded from Time Machine (and so from any backup honoring the attribute).
#[cfg(target_os = "macos")]
pub(crate) fn exclude_from_backup(path: &Path) -> StoreResult<()> {
  xattr::set(path, BACKUP_EXCLUDE_XATTR, BACKUP_EXCLUDE_VALUE)
    .map_err(|source| StoreError::io("excluding the mail store from backup", path, source))
}

/// Backup exclusion is a macOS attribute; other targets (CI) have nothing to mark.
#[cfg(not(target_os = "macos"))]
#[expect(clippy::unnecessary_wraps, reason = "same signature as the macOS implementation")]
pub(crate) const fn exclude_from_backup(_path: &Path) -> StoreResult<()> {
  Ok(())
}

/// Removes the database and its siblings; files already gone are fine.
pub(crate) fn remove_store_files(path: &Path) -> StoreResult<()> {
  let [wal, shm, journal] = siblings(path);
  for file in [path.to_path_buf(), wal, shm, journal] {
    match fs::remove_file(&file) {
      Ok(()) => {}
      Err(error) if error.kind() == ErrorKind::NotFound => {}
      Err(source) => return Err(StoreError::io("removing the mail database", file, source)),
    }
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn exclusion_value_is_a_valid_plist_layout() {
    assert_eq!(BACKUP_EXCLUDE_VALUE.len(), 61);
    assert_eq!(&BACKUP_EXCLUDE_VALUE[..8], b"bplist00");
    assert_eq!(BACKUP_EXCLUDE_VALUE[28], 0x08);
    assert_eq!(BACKUP_EXCLUDE_VALUE[60], 0x1c);
  }
}
