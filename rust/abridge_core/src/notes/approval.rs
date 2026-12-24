//! Resolve names before showing the window; keep only the affected rows, never the whole store, while waiting.
use std::path::Path;
use std::sync::MutexGuard;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::resolve::{self, FolderParent};
use super::store::{self, Snapshot};
use super::{NotesError, query, shape, write};
use crate::approval::{Refusal, Review};

#[derive(PartialEq)]
struct Target {
  display: Value,
  uris: Vec<String>,
  revision: Option<(u64, Option<[u8; 32]>)>,
}

fn resolve_target(snap: &Snapshot, op: &str, args: &Value) -> Result<Target, NotesError> {
  let mut target = Target {
    display: json!({}),
    uris: Vec::new(),
    revision: None,
  };
  if matches!(op, "update_note" | "delete_note" | "move_note") {
    let id = if op == "move_note" {
      resolve::move_source_identifier(snap, args)?
    } else {
      resolve::note_identifier(snap, args)?
    };
    target.uris.push(write::uri_for(snap, "ICNote", &id, "note not found")?);
    let row =
      store::row_by_identifier(&snap.notes, &id).ok_or_else(|| NotesError::new("not_found", "note not found"))?;
    let body = store::foreign_key(row, "noteData")
      .and_then(|pk| snap.note_data.iter().find(|r| r.pk == pk))
      .and_then(|row| row.data.as_ref())
      .map(|bytes| Sha256::digest(bytes).into());
    target.revision = Some((query::modified(row).to_bits(), body));
    let mut summary = shape::note_summary(snap, row);
    summary.remove("snippet");
    target.display["note"] = Value::Object(summary);
  }
  let parent = match op {
    "create_folder" => resolve::create_parent(snap, args)?,
    "create_note" | "move_note" | "delete_folder" => FolderParent::Folder(resolve::required_folder(snap, args)?),
    "update_note" | "delete_note" => return Ok(target),
    _ => return Err(Refusal::Changed.into()),
  };
  match parent {
    FolderParent::Folder(id) => {
      target
        .uris
        .push(write::uri_for(snap, "ICFolder", &id, "folder not found")?);
      let folder =
        store::row_by_identifier(&snap.folders, &id).ok_or_else(|| NotesError::new("not_found", "folder not found"))?;
      target.display["folder"] = shape::folder(snap, folder);
    }
    FolderParent::Account(id) => {
      target
        .uris
        .push(write::uri_for(snap, "ICAccount", &id, "account not found")?);
      let name = store::row_by_identifier(&snap.accounts, &id).and_then(|account| store::text(account, "name"));
      target.display["account"] = json!({"identifier":id,"name":name});
    }
  }
  Ok(target)
}

pub(super) fn snapshot(
  path: &Path,
  operation: &str,
  args: &Value,
  review: Option<Review<'_>>,
) -> Result<(MutexGuard<'static, ()>, Snapshot, Option<crate::approval::Execution>), NotesError> {
  let expected = if let Some(review) = review {
    let target = resolve_target(&store::load(path)?, operation, args)?;
    let mut preview = json!({"target":target.display});
    for key in ["body", "name"] {
      if let Some(value) = args.get(key) {
        preview[key] = value.clone();
      }
    }
    review.present(preview)?;
    Some(target)
  } else {
    None
  };
  let guard = write::WRITES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
  let execution = review.map(Review::execution).transpose()?;
  let snap = store::load(path)?;
  if let Some(expected) = expected
    && resolve_target(&snap, operation, args).ok().as_ref() != Some(&expected)
  {
    return Err(Refusal::Changed.into());
  }
  Ok((guard, snap, execution))
}
