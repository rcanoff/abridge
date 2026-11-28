//! Where `mail_export_messages` writes: always a NEW folder (0700). With `destination_directory`, inside that
//! existing directory, which must be a real directory in the user's home: absolute, no symlinked component, not a
//! hidden folder or `~/Library`. Without it, in the private export root (`$TMPDIR/abridge-attachments`), swept after
//! 24 hours. An existing folder of the same name is never reused or overwritten.

use std::fs::DirBuilder;
use std::io::{self, ErrorKind};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Component, Path, PathBuf};

use crate::attachment::export::{EXPORT_TTL, export_root};
use crate::mail::error::{MailError, MailResult};
use crate::private_dir::OpenDir;

/// The export folder, open without following links.
pub(crate) struct Destination {
  pub dir: OpenDir,
  pub path: PathBuf,
  /// In the private export root (removed after a day).
  pub private: bool,
}

fn refused(path: &str, why: &str) -> MailError {
  MailError::new(
    "invalid_destination",
    format!(
      "destination_directory {path:?} {why}; pass the absolute path of an existing folder in your home folder (such \
       as ~/Desktop or ~/Documents written out in full), or leave it out to use the private export folder. Nothing \
       was written"
    ),
  )
}

fn write_failed(error: &io::Error) -> MailError {
  MailError::new(
    "export_failed",
    format!(
      "could not create the export folder ({}); nothing was written",
      error.kind()
    ),
  )
}

/// Checks `requested` against the rules and returns it as given (it is already canonical).
pub(crate) fn check_destination(requested: &str, home: &Path) -> MailResult<PathBuf> {
  let path = Path::new(requested);
  if !path.is_absolute() {
    return Err(refused(requested, "is not an absolute path"));
  }
  let canonical = path.canonicalize().map_err(|_| refused(requested, "does not exist"))?;
  // Canonical form equal to the given form: no `.`/`..` and no symlinked component anywhere.
  let trimmed: PathBuf = path.components().collect();
  if canonical != trimmed {
    return Err(refused(
      requested,
      "goes through a symbolic link or a . or .. component",
    ));
  }
  if !canonical.is_dir() {
    return Err(refused(requested, "is not a folder"));
  }
  let home = home
    .canonicalize()
    .map_err(|_| refused(requested, "cannot be checked against your home folder"))?;
  let Ok(inside) = canonical.strip_prefix(&home) else {
    return Err(refused(requested, "is outside your home folder"));
  };
  let mut parts = inside.components().map(|part| match part {
    Component::Normal(name) => name.to_string_lossy().into_owned(),
    _ => String::new(),
  });
  let first = parts.next();
  if first.as_deref() == Some("Library") {
    return Err(refused(requested, "is inside ~/Library, a system location"));
  }
  if first.into_iter().chain(parts).any(|name| name.starts_with('.')) {
    return Err(refused(requested, "is inside a hidden folder"));
  }
  Ok(canonical)
}

/// Creates the export folder `name` (already a clean name) in `requested`, or in the private export root.
pub(crate) fn create(requested: Option<&str>, name: &str) -> MailResult<Destination> {
  match requested {
    Some(requested) => {
      let home = std::env::home_dir().ok_or_else(|| refused(requested, "cannot be checked: no home folder"))?;
      let parent = check_destination(requested, &home)?;
      let path = parent.join(name);
      let dir = new_dir(&path).map_err(|error| match error.kind() {
        ErrorKind::AlreadyExists => MailError::new(
          "destination_exists",
          format!(
            "{} already exists in {requested}; pass another title, or leave title out for a dated folder name. \
             Nothing was written or overwritten",
            name
          ),
        ),
        _ => write_failed(&error),
      })?;
      Ok(Destination {
        dir,
        path,
        private: false,
      })
    }
    None => {
      let root = export_root();
      let root_dir = OpenDir::establish(&root).map_err(|error| write_failed(&error))?;
      root_dir.remove_older_than(EXPORT_TTL);
      drop(root_dir);
      for attempt in 0..16u32 {
        let stamp = std::time::SystemTime::now()
          .duration_since(std::time::UNIX_EPOCH)
          .map_or(0, |elapsed| elapsed.as_nanos());
        let path = root.join(format!("mail-export-{stamp:x}-{attempt}")).join(name);
        let Some(holder) = path.parent() else { continue };
        match new_dir(holder) {
          Ok(_) => {}
          Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
          Err(error) => return Err(write_failed(&error)),
        }
        let dir = new_dir(&path).map_err(|error| write_failed(&error))?;
        return Ok(Destination {
          dir,
          path,
          private: true,
        });
      }
      Err(write_failed(&io::Error::from(ErrorKind::AlreadyExists)))
    }
  }
}

/// A new directory (0700; `AlreadyExists` when the name is taken), opened without following a link.
fn new_dir(path: &Path) -> io::Result<OpenDir> {
  DirBuilder::new().mode(0o700).create(path)?;
  OpenDir::establish(path)
}
