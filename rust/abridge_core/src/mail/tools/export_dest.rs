//! Where `mail_export_messages` writes: always a NEW folder (0700). With `destination_directory`, inside that
//! existing directory, which must be a real directory in the user's home: absolute, no symlinked component, not a
//! hidden folder or `~/Library`. Without it, in the private export root (`$TMPDIR/abridge-attachments`), swept after
//! 24 hours. An existing folder of the same name is never reused or overwritten.

use std::fs::DirBuilder;
use std::io::{self, ErrorKind};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Component, Path, PathBuf};

use abridge_mail_store::{Identifier, IdentifierKind};

use super::selection::SELECTION_CAP;
use crate::attachment::export::{EXPORT_TTL, MAIL_ITEM_PREFIX, export_root};
use crate::mail::error::{MailError, MailResult};
use crate::mail::runtime::MailRuntime;
use crate::private_dir::OpenDir;
use crate::tools::{TOOL_MAIL_EXPORT_MESSAGES, TOOL_MAIL_GET_ATTACHMENT, TOOL_MAIL_GET_MESSAGE};

// Neither header can be mistaken for an account identifier in an older, untyped export.
const MESSAGES: &str = "#messages";
const ATTACHMENTS: &str = "#attachments";

/// Private bulk exports may contain mail from several accounts. Keep their IDs in the
/// private parent, outside the user's folder, index and archive, until the export expires.
const ACCOUNT_FILE: &str = ".accounts";

/// Attaching a file by path must not bypass mail account selection or expose the bot store.
pub(super) fn may_attach(runtime: &MailRuntime, resolved: &Path) -> bool {
  if crate::private_dir::is_apple_library_file(resolved) {
    return false;
  }
  let root = export_root();
  // The system temp folder may itself be a symlink. Don't follow one at our private root.
  let (Some(tmp), Some(name)) = (root.parent().and_then(|dir| dir.canonicalize().ok()), root.file_name()) else {
    return false;
  };
  let root = tmp.join(name);
  let Ok(relative) = resolved.strip_prefix(&root) else {
    return !crate::private_dir::is_apple_store_file(resolved);
  };
  let Some(holder) = relative.components().next() else {
    return false;
  };
  let holder = root.join(holder);
  let Some(name) = holder.file_name().and_then(|part| part.to_str()) else {
    return false;
  };
  let visible = |id: &str| runtime.accounts().iter().any(|account| account.identifier() == id);
  if let Some(id) = name.strip_prefix(MAIL_ITEM_PREFIX).and_then(Identifier::parse) {
    // Before resource scopes, a file in this directory could belong to any provider.
    if resolved.parent() != Some(holder.join("original").as_path()) {
      return false;
    }
    let tool = match id.kind {
      IdentifierKind::Message => TOOL_MAIL_GET_MESSAGE,
      IdentifierKind::Attachment => TOOL_MAIL_GET_ATTACHMENT,
      IdentifierKind::Thread => return false,
    };
    return visible(&id.account) && runtime.allows(&id.account, tool);
  }
  if !name.starts_with("mail-export-") {
    return false;
  }
  // Unknown or expired provenance is not authority to attach a whole archive.
  let marker = holder.join(ACCOUNT_FILE);
  if resolved == marker {
    return false;
  }
  // A line for the kind of export, then eight ASCII bytes and a newline per account.
  let limit = (9 * SELECTION_CAP + ATTACHMENTS.len() + 1) as u64;
  let Ok(ids) = OpenDir::establish(&holder).and_then(|dir| dir.read_file(ACCOUNT_FILE, limit)) else {
    return false;
  };
  let Some((kind, ids)) = std::str::from_utf8(&ids).ok().and_then(|text| text.split_once('\n')) else {
    return false;
  };
  !ids.is_empty()
    && ids.lines().all(|id| {
      visible(id)
        && runtime.allows(id, TOOL_MAIL_EXPORT_MESSAGES)
        && (kind == MESSAGES || (kind == ATTACHMENTS && runtime.allows(id, TOOL_MAIL_GET_ATTACHMENT)))
    })
}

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

/// Plan without creating anything. A reviewed destination cannot be silently replaced or renamed.
pub(in crate::mail) struct ExportPath {
  pub path: PathBuf,
  parent_id: Option<(u64, u64)>,
}

fn parent_id(path: &Path) -> MailResult<(u64, u64)> {
  use std::os::unix::fs::MetadataExt;
  let metadata = path.metadata().map_err(|error| write_failed(&error))?;
  Ok((metadata.dev(), metadata.ino()))
}

pub(super) fn plan(requested: Option<&str>, name: &str) -> MailResult<ExportPath> {
  if let Some(requested) = requested {
    let home = std::env::home_dir().ok_or_else(|| refused(requested, "cannot be checked: no home folder"))?;
    let parent = check_destination(requested, &home)?;
    return Ok(ExportPath {
      path: parent.join(name),
      parent_id: Some(parent_id(&parent)?),
    });
  }
  let mut bytes = [0; 16];
  getrandom::fill(&mut bytes).map_err(|_| {
    MailError::new(
      "export_failed",
      "Cannot prepare a private export folder. Nothing was written",
    )
  })?;
  let random = u128::from_be_bytes(bytes);
  Ok(ExportPath {
    path: export_root().join(format!("mail-export-{random:x}-0")).join(name),
    parent_id: None,
  })
}

/// Creates the export folder `name` (already a clean name) in `requested`, or in the private export root.
pub(in crate::mail) fn create<'a>(
  requested: Option<&str>,
  name: &str,
  accounts: impl Iterator<Item = &'a str>,
  include_attachments: bool,
  planned: Option<ExportPath>,
) -> MailResult<Destination> {
  match requested {
    Some(requested) => {
      let home = std::env::home_dir().ok_or_else(|| refused(requested, "cannot be checked: no home folder"))?;
      let parent = check_destination(requested, &home)?;
      let path = parent.join(name);
      if let Some(planned) = planned
        && (planned.path != path || planned.parent_id != Some(parent_id(&parent)?))
      {
        return Err(crate::approval::Refusal::Changed.into());
      }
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
      let mut ids = String::from(if include_attachments { ATTACHMENTS } else { MESSAGES });
      ids.push('\n');
      for account in accounts {
        ids.push_str(account);
        ids.push('\n');
      }
      for attempt in 0..16u32 {
        let path = if let Some(plan) = &planned {
          plan.path.clone()
        } else {
          let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
          root.join(format!("mail-export-{stamp:x}-{attempt}")).join(name)
        };
        let Some(holder) = path.parent() else { continue };
        match new_dir(holder) {
          Ok(parent) => {
            parent
              .write_bytes(ACCOUNT_FILE, ids.as_bytes())
              .map_err(|error| write_failed(&error))?;
          }
          Err(error) if planned.is_none() && error.kind() == ErrorKind::AlreadyExists => continue,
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
