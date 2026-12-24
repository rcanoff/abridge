//! JXA-backed note and folder writes, each confirmed against the store.

use serde_json::Value;
use std::sync::Mutex;

use super::confirm;
use super::error::NotesError;
use super::markdown;
use super::markdown_html;
use super::osascript::{self, NOTE_IN_RECENTLY_DELETED_MESSAGE};
use super::query;
use super::script::{NOTE_CHANGED, NOTE_IN_RECENTLY_DELETED};
use super::shape;
use super::store::{self, EntityRow, Snapshot, Source};

const TABLE_UTI: &str = "com.apple.notes.table";

/// `ICFolder.folderType` of an account's Recently Deleted folder.
pub(crate) const TRASH_FOLDER_TYPE: i64 = 1;

/// One Notes write at a time: each write reads the store, checks it, scripts Notes, and confirms
/// the result. Overlapping writes would act on stale checks (two deletes of one note would make
/// the second erase it from Recently Deleted).
pub(super) static WRITES: Mutex<()> = Mutex::new(());

pub(super) fn create_note(
  source: Source<'_>,
  arguments: &Value,
  review: Option<crate::approval::Review<'_>>,
) -> Result<Value, NotesError> {
  super::resolve::check_folder_choice(arguments, true)?;
  let rendered = markdown_html::notes_html(&query::required_string(arguments, "body")?)?;
  let (_write, snap, execution) = super::approval::snapshot(source, "create_note", arguments, review)?;
  let folder_identifier = super::resolve::required_folder(&snap, arguments)?;
  let folder_uri = uri_for(&snap, "ICFolder", &folder_identifier, "folder not found")?;
  let mut payload = serde_json::json!({
    "action": "create_note",
    "folder_id": folder_uri,
    "body": rendered.html,
  });
  if source.folders.is_some() {
    pin_folder(&mut payload, folder_uri);
  }
  if let Some(execution) = execution {
    execution.start()?;
  }
  let response = run_script(source, &payload)?;
  let unconfirmed = confirm::outcome_unknown(
    "Notes created the note but has not saved it yet; list the folder again shortly instead of creating it again.",
  );
  let confirmed = confirm::created(source, "ICNote", created_pk(&response)?, &unconfirmed)?;
  saved_note(source, confirmed, rendered.warnings, 0, &unconfirmed)
}

pub(super) fn update_note(
  source: Source<'_>,
  arguments: &Value,
  review: Option<crate::approval::Review<'_>>,
) -> Result<Value, NotesError> {
  super::resolve::check_note_identity(arguments)?;
  super::resolve::check_folder_choice(arguments, false)?;
  let markdown = query::required_string(arguments, "body")?;
  let (_write, snap, execution) = super::approval::snapshot(source, "update_note", arguments, review)?;
  let identifier = super::resolve::note_identifier(&snap, arguments)?;
  let note =
    store::row_by_identifier(&snap.notes, &identifier).ok_or_else(|| NotesError::new("not_found", "note not found"))?;
  if let Some(err) = body_unavailable(&snap, note) {
    return Err(err);
  }
  if let Some(err) = replacement_refusal(&snap, note) {
    return Err(err);
  }
  let rendered = markdown_html::notes_html(&markdown)?;
  let mut warnings = rendered.warnings;
  let previous_tables = referenced_table_count(&snap, note);
  if let Some(warning) = table_loss_warning(previous_tables, &rendered.html) {
    warnings.push(warning);
  }
  let stored_markdown = markdown::note_markdown(&snap, note).unwrap_or_default();
  let same_body = markdown_html::notes_html(&stored_markdown)
    .ok()
    .is_some_and(|stored| stored.html == rendered.html);
  if same_body {
    return presented_note(
      source,
      serde_json::json!({ "identifier": identifier }),
      warnings,
      previous_tables,
    );
  }
  let note_uri = uri_for(&snap, "ICNote", &identifier, "note not found")?;
  let modification_ms = modification_unix_ms(note).ok_or_else(|| {
    NotesError::new(
      "note_changed",
      "the note has no modification date, so it cannot be updated safely. Nothing was changed",
    )
  })?;
  let before = query::project_note(&snap, &identifier)?;
  let mut payload = serde_json::json!({
    "action": "update_note",
    "note_id": note_uri,
    "body": rendered.html,
    "modification_ms": modification_ms,
    "attachment_count": scripting_attachment_count(&snap, note),
    "note_changed_error": NOTE_CHANGED,
  });
  require_live_folder(source, &snap, &identifier, &mut payload)?;
  if let Some(execution) = execution {
    execution.start()?;
  }
  run_script(source, &payload)?;
  let unconfirmed = confirm::outcome_unknown(
    "Notes accepted the new body but has not saved it yet; get the note again shortly before retrying.",
  );
  let confirmed = confirm::note_until(
    source,
    &identifier,
    |note| note.get("note_data") != before.get("note_data"),
    &unconfirmed,
  )?;
  saved_note(source, confirmed, warnings, previous_tables, &unconfirmed)
}

pub(super) fn move_note(
  source: Source<'_>,
  arguments: &Value,
  review: Option<crate::approval::Review<'_>>,
) -> Result<Value, NotesError> {
  super::resolve::check_note_identity(arguments)?;
  super::resolve::check_folder_choice(arguments, true)?;
  let (_write, snap, execution) = super::approval::snapshot(source, "move_note", arguments, review)?;
  let folder_identifier = super::resolve::required_folder(&snap, arguments)?;
  let identifier = super::resolve::move_source_identifier(&snap, arguments)?;
  let note_uri = uri_for(&snap, "ICNote", &identifier, "note not found")?;
  let folder_uri = uri_for(&snap, "ICFolder", &folder_identifier, "folder not found")?;
  let mut payload = serde_json::json!({
    "action": "move_note",
    "note_id": note_uri,
    "folder_id": folder_uri,
  });
  require_live_folder(source, &snap, &identifier, &mut payload)?;
  if let Some(execution) = execution {
    execution.start()?;
  }
  run_script(source, &payload)?;
  let unconfirmed = confirm::outcome_unknown(
    "Notes accepted the move but has not saved it yet; get the note again shortly before retrying.",
  );
  let confirmed = confirm::note_until(
    source,
    &identifier,
    |note| confirm::folder_identifier(note) == Some(folder_identifier.as_str()),
    &unconfirmed,
  )?;
  saved_note(source, confirmed, Vec::new(), 0, &unconfirmed)
}

/// Notes' Delete moves a note to Recently Deleted; deleting it again there erases it for good.
/// Only the first step is exposed. The script re-checks the note's folder at the moment of
/// deletion, so a note trashed by anyone since this read is refused rather than erased.
pub(super) fn delete_note(
  source: Source<'_>,
  arguments: &Value,
  review: Option<crate::approval::Review<'_>>,
) -> Result<Value, NotesError> {
  // Notes picks the trash folder, which a folder selection cannot authorize.
  if source.folders.is_some() {
    return Err(NotesError::new(
      "capability_disabled",
      "deleting notes needs access to all Notes folders. Nothing was changed",
    ));
  }
  super::resolve::check_note_identity(arguments)?;
  super::resolve::check_folder_choice(arguments, false)?;
  let (_write, snap, execution) = super::approval::snapshot(source, "delete_note", arguments, review)?;
  let identifier = super::resolve::note_identifier(&snap, arguments)?;
  let note_uri = uri_for(&snap, "ICNote", &identifier, "note not found")?;
  if note_in_trash(&snap, &identifier) {
    return Err(NotesError::new(
      "note_in_recently_deleted",
      NOTE_IN_RECENTLY_DELETED_MESSAGE,
    ));
  }
  let trash_folder_ids = trash_folder_uris(&snap)?;
  if trash_folder_ids.is_empty() {
    return Err(NotesError::new(
      "notes_error",
      "the store has no Recently Deleted folder, so deleting cannot be done safely",
    ));
  }
  if let Some(execution) = execution {
    execution.start()?;
  }
  osascript::run(&serde_json::json!({
    "action": "delete_note",
    "note_id": note_uri,
    "trash_folder_ids": trash_folder_ids,
    "in_trash_error": NOTE_IN_RECENTLY_DELETED,
  }))?;
  let unconfirmed = confirm::outcome_unknown(
    "Notes deleted the note but has not saved it yet; get the note again shortly, and do not delete it again.",
  );
  let confirmed = confirm::note_until(
    source,
    &identifier,
    |note| confirm::in_trash_folder(note, TRASH_FOLDER_TYPE),
    &unconfirmed,
  )?;
  let mut detail = presented_note(source, confirmed, Vec::new(), 0)?;
  if let Some(object) = detail.as_object_mut() {
    object.insert(
      "deletion".to_string(),
      serde_json::Value::String("recently_deleted".to_string()),
    );
  }
  Ok(detail)
}

/// A script error can quote names or ids from Notes, so a folder selection gets fixed messages.
fn run_script(source: Source<'_>, payload: &Value) -> Result<Value, NotesError> {
  osascript::run(payload).map_err(|err| {
    if source.folders.is_none() {
      return err;
    }
    let message = match err.code {
      "automation_denied" => {
        "ABridge is not allowed to control Notes. On the server Mac, allow it in System Settings > Privacy & Security > Automation, then retry"
      }
      "folder_name_taken" => "a folder with that name already exists in that location; use another name",
      "notes_error" => "Notes could not complete the request. The change may have happened; check before retrying",
      _ => return err,
    };
    NotesError::new(err.code, message)
  })
}

/// Under a folder selection, the script refuses a note that left its authorized folder after `snap`.
fn require_live_folder(
  source: Source<'_>,
  snap: &Snapshot,
  identifier: &str,
  payload: &mut Value,
) -> Result<(), NotesError> {
  if source.folders.is_none() {
    return Ok(());
  }
  let folder = store::row_by_identifier(&snap.notes, identifier)
    .and_then(|note| shape::folder_of(snap, note))
    .ok_or_else(|| NotesError::new("not_found", "note not found"))?;
  pin_folder(payload, coredata_uri(store_uuid(snap)?, "ICFolder", folder.pk));
  Ok(())
}

/// Turns on the script's live target checks. `folder_uri` is the note's folder, or the new note's.
fn pin_folder(payload: &mut Value, folder_uri: String) {
  payload["expected_folder_id"] = Value::String(folder_uri);
  payload["note_changed_error"] = Value::String(NOTE_CHANGED.to_string());
}

/// Presents a note after its write. A note that has since left the selection is an unknown
/// outcome, because a plain `not_found` would read as if nothing had been written.
fn saved_note(
  source: Source<'_>,
  confirmed: Value,
  warnings: Vec<String>,
  previous_tables: usize,
  unconfirmed: &str,
) -> Result<Value, NotesError> {
  presented_note(source, confirmed, warnings, previous_tables).map_err(|err| {
    if source.folders.is_some() && err.code == "not_found" {
      NotesError::new("write_unconfirmed", unconfirmed)
    } else {
      err
    }
  })
}

fn presented_note(
  source: Source<'_>,
  confirmed: Value,
  mut warnings: Vec<String>,
  previous_tables: usize,
) -> Result<Value, NotesError> {
  let Some(identifier) = confirmed
    .get("identifier")
    .and_then(Value::as_str)
    .filter(|value| !value.is_empty())
  else {
    return Err(NotesError::new("notes_error", "confirmed note has no identifier"));
  };
  let snap = source.load()?;
  let Some(note) = store::row_by_identifier(&snap.notes, identifier) else {
    return Err(NotesError::new("not_found", "note not found"));
  };
  if previous_tables > 0
    && referenced_table_count(&snap, note) < previous_tables
    && !warnings.iter().any(|warning| warning == TABLE_LOSS_WARNING)
  {
    warnings.push(TABLE_LOSS_WARNING.to_string());
  }
  Ok(with_warnings(shape::note_detail(source.path, &snap, note), warnings))
}

fn with_warnings(mut detail: Value, warnings: Vec<String>) -> Value {
  if warnings.is_empty() {
    return detail;
  }
  if let Some(object) = detail.as_object_mut() {
    object.insert(
      "warnings".to_string(),
      Value::Array(warnings.into_iter().map(Value::String).collect()),
    );
  }
  detail
}

fn note_in_trash(snap: &Snapshot, identifier: &str) -> bool {
  store::row_by_identifier(&snap.notes, identifier)
    .and_then(|note| store::foreign_key(note, "folder"))
    .and_then(|folder_pk| store::row_by_pk(&snap.folders, folder_pk))
    .is_some_and(is_trash_folder)
}

pub(super) fn is_trash_folder(folder: &store::EntityRow) -> bool {
  store::integer(folder, "folderType") == Some(TRASH_FOLDER_TYPE)
}

fn trash_folder_uris(snap: &Snapshot) -> Result<Vec<String>, NotesError> {
  let uuid = store_uuid(snap)?;
  Ok(
    snap
      .folders
      .iter()
      .filter(|folder| is_trash_folder(folder))
      .map(|folder| coredata_uri(uuid, "ICFolder", folder.pk))
      .collect(),
  )
}

pub(crate) fn coredata_uri(uuid: &str, entity: &str, pk: i64) -> String {
  format!("x-coredata://{uuid}/{entity}/p{pk}")
}

pub(crate) fn pk_from_coredata_id(id: &str) -> Option<i64> {
  let pk = id.rsplit_once("/p")?.1;
  if pk.is_empty() || !pk.chars().all(|character| character.is_ascii_digit()) {
    return None;
  }
  pk.parse().ok()
}

pub(super) fn created_pk(response: &Value) -> Result<i64, NotesError> {
  response
    .get("id")
    .and_then(Value::as_str)
    .and_then(pk_from_coredata_id)
    .ok_or_else(|| NotesError::new("notes_error", "Notes did not report the new object's id"))
}

fn store_uuid(snap: &Snapshot) -> Result<&str, NotesError> {
  snap
    .uuid
    .as_deref()
    .filter(|value| !value.is_empty())
    .ok_or_else(|| NotesError::new("notes_error", "notes store is missing its metadata id"))
}

const TABLE_LOSS_WARNING: &str = "this update removed or converted an existing Notes table to text";

/// Warn both when the replacement omits a table and when Notes saves fewer tables than before.
fn table_loss_warning(previous_tables: usize, html: &str) -> Option<String> {
  (previous_tables > html.matches("<table").count()).then(|| TABLE_LOSS_WARNING.to_string())
}

fn referenced_table_count(snap: &Snapshot, note: &EntityRow) -> usize {
  let referenced = super::markdown::referenced_attachment_identifiers(snap, note);
  snap
    .attachments
    .iter()
    .filter(|row| {
      store::owner_note(snap, row) == Some(note.pk)
        && store::text(row, "typeUTI") == Some(TABLE_UTI)
        && store::text(row, "identifier").is_some_and(|identifier| referenced.contains(identifier))
    })
    .count()
}

/// Refuse replacement when the body cannot be inspected, including a note still awaiting download.
/// A password-protected note keeps its own error from `replacement_refusal`.
fn body_unavailable(snap: &Snapshot, note: &EntityRow) -> Option<NotesError> {
  if store::flag(note, "isPasswordProtected") {
    return None;
  }
  if store::flag(note, "needsInitialFetchFromCloud") || !markdown::body_is_available(snap, note) {
    return Some(NotesError::new(
      "body_unavailable",
      "the note body is missing, not downloaded, or could not be read, so it cannot be replaced safely. Nothing was changed",
    ));
  }
  None
}

fn modification_unix_ms(note: &EntityRow) -> Option<i64> {
  let seconds = match store::non_null(note, "modificationDate") {
    Some(store::SqlValue::Real(value)) => *value,
    Some(store::SqlValue::Int(value)) => *value as f64,
    _ => return None,
  };
  let unix_ms = (seconds + 978_307_200.0) * 1000.0;
  unix_ms.is_finite().then_some(unix_ms.round() as i64)
}

fn scripting_attachment_count(snap: &Snapshot, note: &EntityRow) -> i64 {
  let count = snap
    .attachments
    .iter()
    .filter(|row| store::foreign_key(row, "note") == Some(note.pk) && !store::flag(row, "markedForDeletion"))
    .count();
  i64::try_from(count).unwrap_or(i64::MAX)
}

/// Notes replaces the whole HTML body. Checklists and every attachment except a table are lost,
/// and neither `body` concatenation nor a paragraph element keeps them. Scripting cannot add or
/// replace a file without inserting it twice, so this refusal leaves the note unchanged.
pub(super) struct BodyUpdateBlock {
  pub(super) reason: String,
  pub(super) attachments: Vec<String>,
  pub(super) message: &'static str,
}

/// Why `notes_update_note` would refuse this note, or `None` when a body update is allowed.
/// Password protection is `locked` and hides the other reasons. A checklist, a non-table attachment,
/// and content hidden by a folder selection can all apply. `attachments` lists file names only when
/// files block the edit.
pub(super) fn body_update_block(snap: &Snapshot, note: &EntityRow) -> Option<BodyUpdateBlock> {
  if store::flag(note, "isPasswordProtected") {
    return Some(BodyUpdateBlock {
      reason: "locked".to_string(),
      attachments: Vec::new(),
      message: "The note is password protected, so notes_update_note cannot change it.",
    });
  }
  let checklist = store::flag(note, "hasChecklist") || store::flag(note, "hasChecklistInProgress");
  let attachments = blocking_attachment_names(snap, note);
  let files = !attachments.is_empty();
  let hidden = markdown::hidden_content(snap, note);
  let message = match (checklist, files, hidden.links, hidden.attachments) {
    (false, false, false, false) => return None,
    (true, false, false, false) => {
      "notes_update_note replaces the whole body and cannot keep the checklist; there is no partial edit."
    }
    (false, true, false, false) => {
      "notes_update_note replaces the whole body and cannot keep these files; there is no partial edit."
    }
    (true, true, false, false) => {
      "notes_update_note replaces the whole body and cannot keep the checklist or these files; there is no partial edit."
    }
    (false, false, true, false) => {
      "notes_update_note replaces the whole body and cannot keep links that this access does not show; there is no partial edit."
    }
    (false, false, false, true) => {
      "notes_update_note replaces the whole body and cannot keep attachments that could not be checked; there is no partial edit."
    }
    _ => {
      "notes_update_note replaces the whole body and cannot keep the content named in reason; there is no partial edit."
    }
  };
  let reasons: Vec<&str> = [
    (checklist, "checklist"),
    (files, "non_table_attachments"),
    (hidden.links, "hidden_links"),
    (hidden.attachments, "unverified_attachments"),
  ]
  .into_iter()
  .filter_map(|(blocks, reason)| blocks.then_some(reason))
  .collect();
  Some(BodyUpdateBlock {
    reason: reasons.join(", "),
    attachments: if files { attachments } else { Vec::new() },
    message,
  })
}

fn replacement_refusal(snap: &Snapshot, note: &EntityRow) -> Option<NotesError> {
  if store::flag(note, "isPasswordProtected") {
    return Some(NotesError::new(
      "body_would_drop_content",
      "the note is password protected. Notes with files or checklists cannot have their text edited through scripting without losing them. Nothing was changed",
    ));
  }
  let mut parts = Vec::new();
  if store::flag(note, "hasChecklist") || store::flag(note, "hasChecklistInProgress") {
    parts.push("a checklist".to_string());
  }
  parts.extend(blocking_attachment_labels(snap, note));
  let hidden = markdown::hidden_content(snap, note);
  if hidden.links {
    parts.push("links that this access does not show".to_string());
  }
  if hidden.attachments {
    parts.push("attachments that could not be checked".to_string());
  }
  if parts.is_empty() {
    return None;
  }
  let kinds = if hidden.links {
    "files, checklists, or hidden links"
  } else {
    "files or checklists"
  };
  Some(NotesError::new(
    "body_would_drop_content",
    format!(
      "notes with {kinds} cannot have their text edited through scripting without losing them. Replacing the body would drop {}. Nothing was changed",
      parts.join("; ")
    ),
  ))
}

fn blocking_attachment_labels(snap: &Snapshot, note: &EntityRow) -> Vec<String> {
  blocking_rows(snap, note)
    .into_iter()
    .map(|row| attachment_loss_label(snap, row))
    .collect()
}

fn blocking_attachment_names(snap: &Snapshot, note: &EntityRow) -> Vec<String> {
  blocking_rows(snap, note)
    .into_iter()
    .map(|row| {
      media_filename(snap, row)
        .or_else(|| store::text(row, "title").filter(|title| !title.is_empty()))
        .unwrap_or("attachment")
        .to_string()
    })
    .collect()
}

fn blocking_rows<'a>(snap: &'a Snapshot, note: &EntityRow) -> Vec<&'a EntityRow> {
  shape::visible_attachments(snap, note)
    .into_iter()
    .filter(|row| store::text(row, "typeUTI") != Some(TABLE_UTI))
    .collect()
}

fn attachment_loss_label(snap: &Snapshot, row: &EntityRow) -> String {
  let name = store::text(row, "title")
    .filter(|title| !title.is_empty())
    .or_else(|| media_filename(snap, row))
    .or_else(|| store::text(row, "typeUTI").filter(|uti| !uti.is_empty()))
    .unwrap_or("attachment");
  match store::text(row, "identifier").filter(|identifier| !identifier.is_empty()) {
    Some(identifier) => format!("{name} ({identifier})"),
    None => name.to_string(),
  }
}

fn media_filename<'a>(snap: &'a Snapshot, row: &EntityRow) -> Option<&'a str> {
  let media = store::row_by_pk(&snap.media, store::foreign_key(row, "media")?)?;
  store::text(media, "filename").filter(|name| !name.is_empty())
}

pub(super) fn uri_for(snap: &Snapshot, entity: &str, identifier: &str, missing: &str) -> Result<String, NotesError> {
  let rows = match entity {
    "ICNote" => &snap.notes,
    "ICFolder" => &snap.folders,
    "ICAccount" => &snap.accounts,
    _ => return Err(NotesError::new("notes_error", "unknown notes entity")),
  };
  let Some(row) = store::row_by_identifier(rows, identifier) else {
    return Err(NotesError::new("not_found", missing));
  };
  Ok(coredata_uri(store_uuid(snap)?, entity, row.pk))
}

#[cfg(test)]
mod tests {
  use super::super::fixture::{add_recently_deleted, sample_store};
  use super::{coredata_uri, pk_from_coredata_id, trash_folder_uris};
  use crate::notes::store;

  #[test]
  fn approving_a_title_cannot_move_a_new_note_or_an_edited_record() {
    use super::super::osascript::set_runner_for_test;
    use crate::approval::tests::with_review;
    for (column, value) in [("ZIDENTIFIER", "'replacement'"), ("ZMODIFICATIONDATE1", "55")] {
      let (_db, path) = sample_store();
      let _runner = set_runner_for_test(|_| panic!("a stale approval reached Notes"));
      let args = serde_json::json!({"note_title":"From suffix", "folder_identifier":"fold-2"});
      let result = with_review(
        "notes_move_note",
        &[],
        |preview| {
          assert_eq!(preview["target"]["note"]["identifier"], "note-a");
          assert_eq!(preview["target"]["folder"]["identifier"], "fold-2");
          rusqlite::Connection::open(&path)
            .unwrap()
            .execute(
              &format!("UPDATE ZICCLOUDSYNCINGOBJECT SET {column} = {value} WHERE ZIDENTIFIER = 'note-a'"),
              [],
            )
            .unwrap();
          true
        },
        |review| super::move_note(store::Source::all(&path), &args, Some(review)),
      );
      assert_eq!(result.unwrap_err().code, "approval_target_changed");
    }
  }

  #[test]
  fn names_every_recently_deleted_folder_for_the_live_check() {
    let (_db, path) = sample_store();
    add_recently_deleted(&path);
    let snap = store::load(&path).expect("store");

    assert_eq!(
      trash_folder_uris(&snap).expect("uris"),
      vec!["x-coredata://TEST-UUID/ICFolder/p90".to_string()]
    );
  }

  #[test]
  fn replacing_a_table_with_text_warns() {
    let (_db, path) = sample_store();
    let snap = store::load(&path).expect("store");
    let table = store::row_by_identifier(&snap.notes, "note-j").expect("table");
    let plain = store::row_by_identifier(&snap.notes, "note-a").expect("note");
    let previous_tables = super::referenced_table_count(&snap, table);
    assert!(super::table_loss_warning(previous_tables, "<div>Right | Left</div>").is_some());
    assert!(super::table_loss_warning(previous_tables, "<table><tr><td>Right</td></tr></table>").is_none());
    assert!(super::table_loss_warning(super::referenced_table_count(&snap, plain), "<div>plain</div>").is_none());
    let result = super::presented_note(
      store::Source::all(&path),
      serde_json::json!({"identifier": "note-a"}),
      Vec::new(),
      previous_tables,
    )
    .expect("note");
    assert_eq!(result["warnings"], serde_json::json!([super::TABLE_LOSS_WARNING]));
  }

  #[test]
  fn update_refuses_a_checklist_or_file_and_allows_a_table() {
    let (_db, path) = sample_store();
    let snap = store::load(&path).expect("store");
    let plain = store::row_by_identifier(&snap.notes, "note-a").expect("note");
    assert!(super::replacement_refusal(&snap, plain).is_none());
    let table = store::row_by_identifier(&snap.notes, "note-j").expect("table");
    assert!(super::replacement_refusal(&snap, table).is_none());
    let photo = store::row_by_identifier(&snap.notes, "note-i").expect("photo");
    let lost = super::replacement_refusal(&snap, photo).expect("refused");
    assert_eq!(lost.code, "body_would_drop_content");
    assert!(lost.message.contains("Beta Unique (att-1)"));
    assert!(!lost.message.contains("att-table"));

    let conn = rusqlite::Connection::open(&path).expect("open");
    conn
      .execute_batch(
        "INSERT INTO ZICCLOUDSYNCINGOBJECT (Z_PK, Z_ENT, ZIDENTIFIER, ZNOTE, ZTYPEUTI, ZTITLE)
         VALUES
           (48, 4, 'att-orphan', 18, 'public.png', '00-abridge-smoke.png'),
           (49, 4, 'att-orphan-table', 18, 'com.apple.notes.table', 'Old table');",
      )
      .expect("orphan rows");
    drop(conn);
    let snap = store::load(&path).expect("store");
    let lost = super::replacement_refusal(&snap, store::row_by_identifier(&snap.notes, "note-i").expect("photo"))
      .expect("refused");
    assert!(lost.message.contains("Beta Unique (att-1)"));
    assert!(!lost.message.contains("att-orphan"));
    assert!(!lost.message.contains("Old table"));
    assert!(!lost.message.contains("00-abridge-smoke"));

    let conn = rusqlite::Connection::open(&path).expect("open");
    conn
      .execute_batch(
        "ALTER TABLE ZICCLOUDSYNCINGOBJECT ADD COLUMN ZHASCHECKLIST INTEGER;
         ALTER TABLE ZICCLOUDSYNCINGOBJECT ADD COLUMN ZISPASSWORDPROTECTED INTEGER;
         UPDATE ZICCLOUDSYNCINGOBJECT SET ZHASCHECKLIST = 1 WHERE ZIDENTIFIER = 'note-a';
         UPDATE ZICCLOUDSYNCINGOBJECT SET ZISPASSWORDPROTECTED = 1 WHERE ZIDENTIFIER = 'note-b';",
      )
      .expect("flags");
    drop(conn);
    let snap = store::load(&path).expect("store");
    let checklist = super::replacement_refusal(&snap, store::row_by_identifier(&snap.notes, "note-a").expect("note"))
      .expect("checklist");
    assert!(checklist.message.contains("a checklist"));
    assert!(checklist.message.contains("Nothing was changed"));
    assert!(!checklist.message.contains("Beta Unique"));
    let locked = super::replacement_refusal(&snap, store::row_by_identifier(&snap.notes, "note-b").expect("note"))
      .expect("locked");
    assert!(locked.message.contains("password protected"));
    assert!(locked.message.contains("Nothing was changed"));
    assert!(
      locked
        .message
        .contains("cannot have their text edited through scripting")
    );
  }

  #[test]
  fn warnings_are_omitted_when_empty_and_returned_otherwise() {
    let detail = serde_json::json!({ "identifier": "note-a" });
    assert!(
      super::with_warnings(detail.clone(), Vec::new())
        .get("warnings")
        .is_none()
    );
    let warned = super::with_warnings(
      detail,
      vec!["headings are stored as bold text and read back as # / ## headings".to_string()],
    );
    assert_eq!(
      warned["warnings"],
      serde_json::json!(["headings are stored as bold text and read back as # / ## headings"])
    );
  }

  #[test]
  fn update_refuses_an_unreadable_body_before_scripting() {
    use super::super::call_with_store;
    use super::super::osascript::set_runner_for_test;

    let (_db, path) = sample_store();
    let _runner = set_runner_for_test(|_| panic!("scripted an unreadable body"));
    let code = |identifier: &str| {
      call_with_store(
        &path,
        "update_note",
        &serde_json::json!({ "note_identifier": identifier, "body": "replacement" }),
      )
      .expect_err("refused")
      .code
    };
    assert_eq!(code("note-d"), "body_unavailable");
    assert_eq!(code("note-e"), "body_unavailable");
    assert_eq!(code("note-k"), "body_unavailable");

    let conn = rusqlite::Connection::open(&path).expect("fixture db");
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    std::io::Write::write_all(&mut encoder, b"not a note protobuf").expect("gzip");
    let blob = encoder.finish().expect("gzip");
    conn
      .execute("UPDATE ZICNOTEDATA SET ZDATA = ?1 WHERE Z_PK = 1010", [blob])
      .expect("corrupt");
    drop(conn);
    assert_eq!(code("note-a"), "body_unavailable");

    let conn = rusqlite::Connection::open(&path).expect("fixture db");
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    std::io::Write::write_all(&mut encoder, &vec![0u8; 64 * 1024 * 1024 + 1]).expect("zeros");
    let blob = encoder.finish().expect("gzip");
    conn
      .execute("UPDATE ZICNOTEDATA SET ZDATA = ?1 WHERE Z_PK = 1018", [blob])
      .expect("over limit");
    drop(conn);
    assert_eq!(code("note-i"), "body_unavailable");

    let conn = rusqlite::Connection::open(&path).expect("fixture db");
    conn
      .execute_batch(
        "
        ALTER TABLE ZICCLOUDSYNCINGOBJECT ADD COLUMN ZNEEDSINITIALFETCHFROMCLOUD INTEGER;
        UPDATE ZICNOTEDATA SET ZDATA = NULL WHERE Z_PK = 1010;
        UPDATE ZICCLOUDSYNCINGOBJECT SET ZNOTEDATA = 1017, ZNEEDSINITIALFETCHFROMCLOUD = 1
          WHERE ZIDENTIFIER = 'note-a';
        ",
      )
      .expect("pending");
    drop(conn);
    assert_eq!(code("note-a"), "body_unavailable");
  }

  #[test]
  fn an_identical_body_succeeds_without_scripting() {
    use super::super::call_with_store;
    use super::super::osascript::set_runner_for_test;

    let (_db, path) = sample_store();
    let current =
      call_with_store(&path, "get_note", &serde_json::json!({ "note_identifier": "note-a" })).expect("note");
    let body = current["body"].as_str().expect("body").to_string();
    let _runner = set_runner_for_test(|_| panic!("scripted an identical body"));
    let updated = call_with_store(
      &path,
      "update_note",
      &serde_json::json!({ "note_identifier": "note-a", "body": body }),
    )
    .expect("unchanged");
    assert_eq!(updated["identifier"], "note-a");
    assert_eq!(updated["body"], current["body"]);
    assert!(updated.get("deletion").is_none());
  }

  #[test]
  fn update_confirms_the_body_and_refuses_a_live_change() {
    use super::super::call_with_store;
    use super::super::confirm::set_test_budget;
    use super::super::osascript::{map_failure, set_runner_for_test};
    use super::super::script::NOTE_CHANGED;
    use std::time::Duration;

    let (_db, path) = sample_store();
    let _budget = set_test_budget(Duration::from_millis(120));
    let store = path.clone();
    let _runner = set_runner_for_test(move |payload| {
      assert_eq!(payload["action"], "update_note");
      assert_eq!(payload["note_id"], "x-coredata://TEST-UUID/ICNote/p10");
      assert_eq!(payload["attachment_count"], 0);
      assert!(payload["modification_ms"].as_i64().is_some());
      assert_eq!(payload["note_changed_error"], NOTE_CHANGED);
      let conn = rusqlite::Connection::open(&store).expect("fixture db");
      conn
        .execute(
          "UPDATE ZICCLOUDSYNCINGOBJECT SET ZMODIFICATIONDATE1 = 5000 WHERE ZIDENTIFIER = 'note-a'",
          [],
        )
        .expect("touch");
      Ok(serde_json::json!({ "id": "x-coredata://TEST-UUID/ICNote/p10" }))
    });
    let unconfirmed = call_with_store(
      &path,
      "update_note",
      &serde_json::json!({ "note_identifier": "note-a", "body": "a different body" }),
    )
    .expect_err("date only");
    assert_eq!(unconfirmed.code, "write_unconfirmed");
    assert!(unconfirmed.message.contains("may have happened"));
    assert!(unconfirmed.message.contains("check before retrying"));
    drop(_runner);

    let store = path.clone();
    let _runner = set_runner_for_test(move |payload| {
      let conn = rusqlite::Connection::open(&store).expect("fixture db");
      conn
        .execute("UPDATE ZICNOTEDATA SET ZDATA = X'00' WHERE Z_PK = 1010", [])
        .expect("body");
      let _ = payload;
      Ok(serde_json::json!({ "id": "x-coredata://TEST-UUID/ICNote/p10" }))
    });
    let updated = call_with_store(
      &path,
      "update_note",
      &serde_json::json!({ "note_identifier": "note-a", "body": "a different body" }),
    )
    .expect("body changed");
    assert_eq!(updated["identifier"], "note-a");
    drop(_runner);

    let _runner = set_runner_for_test(|payload| {
      Err(map_failure(&format!(
        "execution error: Error: {} (-2700)",
        payload["note_changed_error"].as_str().unwrap_or("")
      )))
    });
    let changed = call_with_store(
      &path,
      "update_note",
      &serde_json::json!({ "note_identifier": "note-b", "body": "another body" }),
    )
    .expect_err("live change");
    assert_eq!(changed.code, "note_changed");
    assert!(changed.message.contains("nothing was written"));
  }

  #[test]
  fn move_by_title_uses_the_source_note_and_refuses_a_destination_twin() {
    use super::super::call_with_store;
    use super::super::osascript::set_runner_for_test;

    let (_db, path) = sample_store();
    let conn = rusqlite::Connection::open(&path).expect("fixture db");
    conn
      .execute(
        "INSERT INTO ZICCLOUDSYNCINGOBJECT (Z_PK, Z_ENT, ZIDENTIFIER, ZTITLE1, ZACCOUNT, ZFOLDER, ZMODIFICATIONDATE1)
         VALUES (70, 3, 'note-dest', 'From suffix', 1, 3, 40)",
        [],
      )
      .expect("twin");
    drop(conn);
    let _runner = set_runner_for_test(|_| panic!("scripted an ambiguous move"));
    let ambiguous = call_with_store(
      &path,
      "move_note",
      &serde_json::json!({ "note_title": "From suffix", "folder_identifier": "fold-2" }),
    )
    .expect_err("two sources");
    assert_eq!(ambiguous.code, "note_title_ambiguous");
    drop(_runner);

    let conn = rusqlite::Connection::open(&path).expect("fixture db");
    conn
      .execute("DELETE FROM ZICCLOUDSYNCINGOBJECT WHERE ZIDENTIFIER = 'note-dest'", [])
      .expect("delete twin");
    drop(conn);
    let store = path.clone();
    let _runner = set_runner_for_test(move |payload| {
      assert_eq!(payload["note_id"], "x-coredata://TEST-UUID/ICNote/p10");
      assert_eq!(payload["folder_id"], "x-coredata://TEST-UUID/ICFolder/p3");
      let conn = rusqlite::Connection::open(&store).expect("fixture db");
      conn
        .execute(
          "UPDATE ZICCLOUDSYNCINGOBJECT SET ZFOLDER = 3 WHERE ZIDENTIFIER = 'note-a'",
          [],
        )
        .expect("move");
      Ok(serde_json::json!({ "id": payload["note_id"].as_str().unwrap() }))
    });
    let moved = call_with_store(
      &path,
      "move_note",
      &serde_json::json!({ "note_title": "From suffix", "folder_path": "Notes/Archive" }),
    )
    .expect("moved");
    assert_eq!(moved["identifier"], "note-a");
    assert_eq!(moved["folder"]["identifier"], "fold-2");
  }

  #[test]
  fn delete_reports_recently_deleted() {
    use super::super::call_with_store;
    use super::super::fixture::add_recently_deleted;
    use super::super::osascript::set_runner_for_test;

    let (_db, path) = sample_store();
    add_recently_deleted(&path);
    let store = path.clone();
    let _runner = set_runner_for_test(move |_| {
      let conn = rusqlite::Connection::open(&store).expect("fixture db");
      conn
        .execute(
          "UPDATE ZICCLOUDSYNCINGOBJECT SET ZFOLDER = 90 WHERE ZIDENTIFIER = 'note-a'",
          [],
        )
        .expect("trash");
      Ok(serde_json::json!({ "id": "x-coredata://TEST-UUID/ICNote/p10" }))
    });
    let deleted = call_with_store(
      &path,
      "delete_note",
      &serde_json::json!({ "note_identifier": "note-a" }),
    )
    .expect("deleted");
    assert_eq!(deleted["identifier"], "note-a");
    assert_eq!(deleted["deletion"], "recently_deleted");
    assert_eq!(deleted["folder"]["identifier"], "trash-1");
  }

  #[test]
  fn formats_and_parses_coredata_uris() {
    let uri = coredata_uri("CACFA800-0BC5-4B4D-8FA2-1D677CEEF23C", "ICNote", 65);
    assert_eq!(uri, "x-coredata://CACFA800-0BC5-4B4D-8FA2-1D677CEEF23C/ICNote/p65");
    assert_eq!(pk_from_coredata_id(&uri), Some(65));
    assert_eq!(pk_from_coredata_id("x-coredata://uuid/ICFolder/p"), None);
    assert_eq!(pk_from_coredata_id("notes://1"), None);
  }
}

#[cfg(test)]
mod scope_tests {
  use rusqlite::Connection;
  use serde_json::{Value, json};
  use std::path::Path;
  use std::time::Duration;

  use super::super::confirm::set_test_budget;
  use super::super::fixture::{attachment_body_blob, sample_store};
  use super::super::osascript::{map_failure, set_runner_for_test};
  use super::super::script::NOTE_CHANGED;
  use super::{create_note, delete_note, move_note, update_note};
  use crate::approval::Review;
  use crate::approval::tests::with_review;
  use crate::notes::NotesError;
  use crate::notes::store::{self, Source};

  type Write = fn(Source<'_>, &Value, Option<Review<'_>>) -> Result<Value, NotesError>;

  /// The grant for `Notes` (fold-1), or for its child `Archive` (fold-2).
  fn grant(path: &Path, archive: bool) -> Vec<String> {
    let ids: Vec<String> = store::settings_folders(path)
      .expect("folders")
      .into_iter()
      .filter(|choice| choice.title.contains("Archive") == archive)
      .map(|choice| choice.id)
      .collect();
    assert_eq!(ids.len(), 1);
    ids
  }

  fn selected<'a>(path: &'a Path, folders: &'a [String]) -> Source<'a> {
    Source {
      path,
      folders: Some(folders),
    }
  }

  fn execute(path: &Path, sql: &str) {
    Connection::open(path)
      .expect("fixture db")
      .execute_batch(sql)
      .expect("sql");
  }

  #[test]
  fn hidden_targets_fail_like_missing_ones_before_preview_or_dispatch() {
    let (_db, path) = sample_store();
    let notes = grant(&path, false);
    let archive = grant(&path, true);
    let none = Vec::new();
    let _runner = set_runner_for_test(|_| panic!("scripted a hidden target"));
    let cases: [(&[String], Write, Value, Value); 8] = [
      (
        &notes,
        create_note,
        json!({"folder_identifier": "fold-2", "body": "x"}),
        json!({"folder_identifier": "missing", "body": "x"}),
      ),
      (
        &archive,
        create_note,
        json!({"folder_identifier": "fold-1", "body": "x"}),
        json!({"folder_identifier": "missing", "body": "x"}),
      ),
      (
        &notes,
        update_note,
        json!({"note_identifier": "note-i", "body": "x"}),
        json!({"note_identifier": "missing", "body": "x"}),
      ),
      (
        &notes,
        move_note,
        json!({"note_identifier": "note-a", "folder_identifier": "fold-2"}),
        json!({"note_identifier": "note-a", "folder_identifier": "missing"}),
      ),
      (
        &notes,
        move_note,
        json!({"note_identifier": "note-i", "folder_identifier": "fold-1"}),
        json!({"note_identifier": "missing", "folder_identifier": "fold-1"}),
      ),
      (
        &none,
        create_note,
        json!({"folder_identifier": "fold-1", "body": "x"}),
        json!({"folder_identifier": "missing", "body": "x"}),
      ),
      (
        &none,
        update_note,
        json!({"note_identifier": "note-a", "body": "x"}),
        json!({"note_identifier": "missing", "body": "x"}),
      ),
      (
        &none,
        move_note,
        json!({"note_identifier": "note-a", "folder_identifier": "fold-1"}),
        json!({"note_identifier": "missing", "folder_identifier": "fold-1"}),
      ),
    ];
    for (folders, write, hidden, missing) in cases {
      let source = selected(&path, folders);
      let denied = write(source, &hidden, None).expect_err("hidden");
      assert_eq!(denied.code, "not_found", "{hidden}");
      assert_eq!(denied, write(source, &missing, None).expect_err("missing"));
      let asked = with_review(
        "notes_write",
        &[],
        |_| panic!("previewed a hidden target"),
        |review| write(source, &hidden, Some(review)),
      );
      assert_eq!(asked.expect_err("hidden"), denied);
    }
  }

  #[test]
  fn title_and_path_errors_name_nothing_hidden() {
    let (_db, path) = sample_store();
    let notes = grant(&path, false);
    let source = selected(&path, &notes);
    let _runner = set_runner_for_test(|_| panic!("scripted a hidden target"));
    let title = update_note(source, &json!({"note_title": "carrier", "body": "x"}), None).expect_err("title");
    assert_eq!(title.code, "not_found");
    assert!(!title.message.contains("note-i"));
    let folder = create_note(source, &json!({"folder_path": "nowhere", "body": "x"}), None).expect_err("path");
    assert_eq!(folder.code, "folder_path_not_found");
    assert!(!folder.message.contains("Archive"));
    assert!(!folder.message.contains("fold-2"));
  }

  #[test]
  fn delete_needs_every_folder() {
    let (_db, path) = sample_store();
    let notes = grant(&path, false);
    let _runner = set_runner_for_test(|_| panic!("scripted a selected delete"));
    let args = json!({"note_identifier": "note-a"});
    let refused = with_review(
      "notes_delete_note",
      &[],
      |_| panic!("previewed a selected delete"),
      |review| delete_note(selected(&path, &notes), &args, Some(review)),
    );
    assert_eq!(refused.expect_err("delete").code, "capability_disabled");
  }

  #[test]
  fn create_returns_a_note_only_while_it_is_in_the_selection() {
    for (folder, saved) in [(2, true), (3, false)] {
      let (_db, path) = sample_store();
      let notes = grant(&path, false);
      let _budget = set_test_budget(Duration::ZERO);
      let store = path.clone();
      let _runner = set_runner_for_test(move |payload| {
        assert_eq!(payload["folder_id"], "x-coredata://TEST-UUID/ICFolder/p2");
        assert_eq!(payload["expected_folder_id"], payload["folder_id"]);
        assert_eq!(payload["note_changed_error"], NOTE_CHANGED);
        execute(
          &store,
          &format!(
            "INSERT INTO ZICNOTEDATA (Z_PK, Z_ENT, ZDATA) SELECT 1070, 19, ZDATA FROM ZICNOTEDATA WHERE Z_PK = 1010;
             INSERT INTO ZICCLOUDSYNCINGOBJECT
               (Z_PK, Z_ENT, ZIDENTIFIER, ZTITLE1, ZACCOUNT, ZFOLDER, ZMODIFICATIONDATE1, ZNOTEDATA)
               VALUES (70, 3, 'note-new', 'Fresh', 1, {folder}, 200, 1070);"
          ),
        );
        Ok(json!({"id": "x-coredata://TEST-UUID/ICNote/p70"}))
      });
      let args = json!({"folder_identifier": "fold-1", "body": "x"});
      let created = create_note(selected(&path, &notes), &args, None);
      if saved {
        let created = created.expect("created");
        assert_eq!(created["identifier"], "note-new");
        assert_eq!(created["folder"]["identifier"], "fold-1");
      } else {
        let err = created.expect_err("left the selection");
        assert_eq!(err.code, "write_unconfirmed");
        assert!(!err.message.contains("Fresh"));
      }
    }
  }

  #[test]
  fn update_pins_the_live_folder_and_hides_a_note_moved_out_meanwhile() {
    for (folder, saved) in [(2, true), (3, false)] {
      let (_db, path) = sample_store();
      let notes = grant(&path, false);
      let _budget = set_test_budget(Duration::ZERO);
      let store = path.clone();
      let _runner = set_runner_for_test(move |payload| {
        assert_eq!(payload["expected_folder_id"], "x-coredata://TEST-UUID/ICFolder/p2");
        assert_eq!(payload["note_changed_error"], NOTE_CHANGED);
        execute(
          &store,
          &format!(
            "UPDATE ZICNOTEDATA SET ZDATA = (SELECT ZDATA FROM ZICNOTEDATA WHERE Z_PK = 1017) WHERE Z_PK = 1010;
             UPDATE ZICCLOUDSYNCINGOBJECT SET ZFOLDER = {folder} WHERE Z_PK = 10;"
          ),
        );
        Ok(json!({"id": payload["note_id"]}))
      });
      let args = json!({"note_identifier": "note-a", "body": "a different body"});
      let updated = update_note(selected(&path, &notes), &args, None);
      if saved {
        assert_eq!(updated.expect("updated")["identifier"], "note-a");
      } else {
        let err = updated.expect_err("left the selection");
        assert_eq!(err.code, "write_unconfirmed");
        assert!(!err.message.contains("Archive"));
      }
    }
  }

  #[test]
  fn move_between_selected_folders_pins_the_source() {
    for (note, pk, from, to, to_pk) in [("note-a", 10, 2, "fold-2", 3), ("note-i", 18, 3, "fold-1", 2)] {
      let (_db, path) = sample_store();
      let both = [grant(&path, false), grant(&path, true)].concat();
      let store = path.clone();
      let _runner = set_runner_for_test(move |payload| {
        assert_eq!(
          payload["expected_folder_id"],
          format!("x-coredata://TEST-UUID/ICFolder/p{from}")
        );
        assert_eq!(payload["note_changed_error"], NOTE_CHANGED);
        execute(
          &store,
          &format!("UPDATE ZICCLOUDSYNCINGOBJECT SET ZFOLDER = {to_pk} WHERE Z_PK = {pk}"),
        );
        Ok(json!({"id": payload["note_id"]}))
      });
      let args = json!({"note_identifier": note, "folder_identifier": to});
      let moved = move_note(selected(&path, &both), &args, None).expect("moved");
      assert_eq!(moved["folder"]["identifier"], to);
    }
  }

  #[test]
  fn unrestricted_move_carries_no_folder_pin() {
    let (_db, path) = sample_store();
    let store = path.clone();
    let _runner = set_runner_for_test(move |payload| {
      assert!(payload.get("expected_folder_id").is_none());
      execute(&store, "UPDATE ZICCLOUDSYNCINGOBJECT SET ZFOLDER = 3 WHERE Z_PK = 10");
      Ok(json!({"id": payload["note_id"]}))
    });
    let args = json!({"note_identifier": "note-a", "folder_identifier": "fold-2"});
    let moved = move_note(Source::all(&path), &args, None).expect("moved");
    assert_eq!(moved["folder"]["identifier"], "fold-2");
  }

  #[test]
  fn unrestricted_create_carries_no_folder_pin() {
    let (_db, path) = sample_store();
    let _runner = set_runner_for_test(|payload| {
      assert!(payload.get("expected_folder_id").is_none());
      Err(NotesError::new("notes_error", "stopped"))
    });
    let args = json!({"folder_identifier": "fold-1", "body": "x"});
    let err = create_note(Source::all(&path), &args, None).expect_err("stopped");
    assert_eq!(err.message, "stopped");
  }

  #[test]
  fn an_approved_write_stops_when_its_source_or_destination_changes() {
    let update = json!({"note_identifier": "note-a", "body": "x"});
    let create = json!({"folder_identifier": "fold-1", "body": "x"});
    let relocate = json!({"note_identifier": "note-a", "folder_identifier": "fold-1"});
    let moved_out = "UPDATE ZICCLOUDSYNCINGOBJECT SET ZFOLDER = 3 WHERE Z_PK = 10";
    let folder_gone = "UPDATE ZICCLOUDSYNCINGOBJECT SET ZIDENTIFIER = 'replaced' WHERE Z_PK = 2";
    let cases: [(Write, &Value, &str); 4] = [
      (update_note, &update, moved_out),
      (move_note, &relocate, moved_out),
      (move_note, &relocate, folder_gone),
      (create_note, &create, folder_gone),
    ];
    for (write, args, change) in cases {
      let (_db, path) = sample_store();
      let notes = grant(&path, false);
      let _runner = set_runner_for_test(|_| panic!("a stale approval reached Notes"));
      let result = with_review(
        "notes_write",
        &[],
        |preview| {
          assert!(!preview.to_string().contains("Archive"));
          execute(&path, change);
          true
        },
        |review| write(selected(&path, &notes), args, Some(review)),
      );
      assert_eq!(result.expect_err("changed").code, "approval_target_changed");
    }
  }

  #[test]
  fn update_refuses_unclear_attachment_ownership() {
    let args = json!({"note_identifier": "note-a", "body": "x"});
    let _runner = set_runner_for_test(|_| panic!("scripted over an unclear attachment"));

    let (_db, path) = sample_store();
    let notes = grant(&path, false);
    Connection::open(&path)
      .expect("fixture db")
      .execute(
        "UPDATE ZICNOTEDATA SET ZDATA = ?1 WHERE Z_PK = 1010",
        [attachment_body_blob(&[("att-1", "public.image")])],
      )
      .expect("foreign attachment");
    let foreign = update_note(selected(&path, &notes), &args, None).expect_err("foreign attachment");
    assert!(!foreign.message.contains("att-1"));
    assert!(!foreign.message.contains("Beta Unique"));

    let (_db, path) = sample_store();
    let notes = grant(&path, false);
    execute(
      &path,
      "ALTER TABLE ZICCLOUDSYNCINGOBJECT ADD COLUMN ZNOTE1 INTEGER;
       INSERT INTO ZICCLOUDSYNCINGOBJECT (Z_PK, Z_ENT, ZIDENTIFIER, ZNOTE, ZNOTE1, ZTYPEUTI, ZTITLE)
         VALUES (48, 4, 'att-shared', 10, 18, 'public.png', 'Shared file');",
    );
    let shared = update_note(selected(&path, &notes), &args, None).expect_err("two owners");
    assert!(!shared.message.contains("att-shared"));
    assert!(!shared.message.contains("Shared file"));
  }

  #[test]
  fn a_script_failure_quotes_nothing_from_notes() {
    let (_db, path) = sample_store();
    let notes = grant(&path, false);
    let args = json!({"folder_identifier": "fold-1", "body": "x"});
    for (stderr, code, advice) in [
      (
        "execution error: Secret: not authorized to send Apple events. (-1743)",
        "automation_denied",
        "System Settings",
      ),
      (
        "execution error: Duplicate folder name: Secret (-10000)",
        "folder_name_taken",
        "another name",
      ),
      (
        "execution error: Can't get folder \"Secret\". (-1728)",
        "notes_error",
        "check before retrying",
      ),
    ] {
      let _runner = set_runner_for_test(move |_| Err(map_failure(stderr)));
      let err = create_note(selected(&path, &notes), &args, None).expect_err("failed");
      assert_eq!(err.code, code);
      assert!(!err.message.contains("Secret"), "{code}");
      assert!(err.message.contains(advice), "{code}");
    }
  }

  #[test]
  fn a_live_refusal_keeps_its_own_message() {
    let (_db, path) = sample_store();
    let notes = grant(&path, false);
    let _runner = set_runner_for_test(|_| Err(map_failure(NOTE_CHANGED)));
    let args = json!({"folder_identifier": "fold-1", "body": "x"});
    let err = create_note(selected(&path, &notes), &args, None).expect_err("refused");
    assert_eq!(err, map_failure(NOTE_CHANGED));
  }
}
