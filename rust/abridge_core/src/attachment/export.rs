//! Files exported for an agent under `$TMPDIR/abridge-attachments/<origin>-<identifier>/`, directories 0700,
//! files 0600, entries older than 24 hours swept on each export. The root is rejected when it is a symlink or not a
//! directory; cleanup and the copy never follow links.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::private_dir::OpenDir;

pub(crate) const EXPORT_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// The shared export root. Test builds (unit tests and the `test-sync` feature) use a folder of their own per
/// process, so they never write beside the running app's exports.
pub(crate) fn export_root() -> PathBuf {
  #[cfg(any(test, feature = "test-sync"))]
  {
    std::env::temp_dir().join(format!("abridge-attachments-test-{}", std::process::id()))
  }
  #[cfg(not(any(test, feature = "test-sync")))]
  {
    std::env::temp_dir().join("abridge-attachments")
  }
}

/// One path component from untrusted text; anything that could leave its folder is refused.
pub(crate) fn component(value: &str) -> Option<&str> {
  let safe = !value.is_empty() && value != "." && value != ".." && !value.contains(['/', '\0']);
  safe.then_some(value)
}

/// A provider's identifier alone cannot identify its content in a shared export directory.
pub(crate) enum FileOrigin {
  Messages,
  Notes,
}

pub(crate) const MAIL_ITEM_PREFIX: &str = "mail-item-";

/// Copies `source` without a size cap.
pub(crate) fn export_file_in(
  root: &Path,
  origin: FileOrigin,
  identifier: &str,
  name: &str,
  source: &Path,
) -> io::Result<PathBuf> {
  let prefix = match origin {
    FileOrigin::Messages => "messages-",
    FileOrigin::Notes => "notes-",
  };
  child_dir(root, prefix, identifier)?.write_file(name, source)
}

/// Only Mail exports directly from in-memory bytes. Other providers never mint a Mail path.
pub(crate) fn export_bytes_in(root: &Path, identifier: &str, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
  // Old, untyped exports could have any single directory name, never a nested payload.
  child_dir(root, MAIL_ITEM_PREFIX, identifier)?
    .ensure_child("original")?
    .write_bytes(name, bytes)
}

fn child_dir(root: &Path, prefix: &str, identifier: &str) -> io::Result<OpenDir> {
  let identifier = component(identifier).ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
  let dir = OpenDir::establish(root)?;
  dir.remove_older_than(EXPORT_TTL);
  dir.ensure_child(&format!("{prefix}{identifier}"))
}

#[cfg(test)]
mod tests {
  use super::{component, export_bytes_in};
  use std::os::unix::fs::PermissionsExt;

  #[test]
  fn refuses_components_that_leave_the_folder() {
    assert_eq!(component("Home inspection.jpeg"), Some("Home inspection.jpeg"));
    for bad in ["", ".", "..", "a/b", "../x", "a\0b"] {
      assert_eq!(component(bad), None, "{bad:?}");
    }
  }

  #[test]
  fn an_attachment_replaced_after_lookup_cannot_be_exported() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().canonicalize().unwrap();
    let source = dir.join("attachment");
    let other = dir.join("other");
    let root = dir.join("exports");
    std::fs::write(&source, b"visible").unwrap();
    std::fs::write(&other, b"hidden").unwrap();
    let export = || super::export_file_in(&root, super::FileOrigin::Notes, "id", "item", &source);
    let saved = export().unwrap();
    std::fs::remove_file(&source).unwrap();
    std::os::unix::fs::symlink(&other, &source).unwrap();
    assert!(export().is_err());
    std::fs::remove_file(&source).unwrap();
    std::fs::hard_link(&other, &source).unwrap();
    assert!(export().is_err());
    assert_eq!(std::fs::read(saved).unwrap(), b"visible");
  }

  #[test]
  fn writes_bytes_private() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("exports");
    let path = export_bytes_in(&root, "acct0001.f3", "totals.txt", b"42").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"42");
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(path.parent().unwrap()), 0o700);
    assert!(export_bytes_in(&root, "..", "x", b"").is_err());
  }
}
