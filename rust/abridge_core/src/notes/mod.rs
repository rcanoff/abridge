//! Apple Notes provider. Reads the local store; writes go through Notes JXA.

mod approval;
mod attachment_file;
mod attributes;
mod columns;
mod confirm;
mod decode;
mod error;
mod markdown;
mod markdown_html;
mod note_attributes;
mod osascript;
mod project;
mod proto_note;
mod proto_table;
mod query;
mod resolve;
mod rows;
mod script;
mod search;
mod shape;
mod store;
mod table;
mod timefmt;
mod write;
mod write_folder;

use serde_json::Value;
use std::path::Path;

use crate::providers::ProviderBridge;
use crate::tool_output::ToolOutput;

pub use error::NotesError;
pub(crate) use resolve::{ACCOUNT_ONLY_WITH_PATH, CREATE_FOLDER_PARENT, FOLDER_EXACTLY_ONE, NOTE_EXACTLY_ONE};

pub(crate) fn call(
  operation: &str,
  arguments: &Value,
  review: Option<crate::approval::Review<'_>>,
) -> Result<ToolOutput, NotesError> {
  call_at(&default_store_path(), operation, arguments, review).map(ToolOutput::json)
}

/// `notes_get_attachment` with the Vision provider. Other notes tools stay on `call`.
pub fn get_attachment(
  arguments: &Value,
  provider: &dyn ProviderBridge,
  vision_enabled: bool,
) -> Result<ToolOutput, NotesError> {
  attachment_file::get_attachment(&default_store_path(), arguments, Some(provider), vision_enabled)
}

#[cfg(test)]
pub(crate) fn call_output(path: &Path, operation: &str, arguments: &Value) -> Result<ToolOutput, NotesError> {
  if operation == "get_attachment" {
    return attachment_file::get_attachment(path, arguments, None, false);
  }
  call_with_store(path, operation, arguments).map(ToolOutput::json)
}

#[cfg(test)]
pub fn call_with_store(path: &Path, operation: &str, arguments: &Value) -> Result<Value, NotesError> {
  call_at(path, operation, arguments, None)
}

pub(crate) fn call_at(
  path: &Path,
  operation: &str,
  arguments: &Value,
  review: Option<crate::approval::Review<'_>>,
) -> Result<Value, NotesError> {
  match operation {
    "list_folders" => query::list_folders(path, arguments),
    "list_notes" => query::list_notes(path, arguments),
    "get_note" => query::get_note(path, arguments),
    "search_notes" => search::search_notes(path, arguments),
    "create_note" => write::create_note(path, arguments, review),
    "update_note" => write::update_note(path, arguments, review),
    "move_note" => write::move_note(path, arguments, review),
    "delete_note" => write::delete_note(path, arguments, review),
    "create_folder" => write_folder::create_folder(path, arguments, review),
    "delete_folder" => write_folder::delete_folder(path, arguments, review),
    _ => Err(NotesError::new(
      "notes_error",
      format!("unknown notes operation: {operation}"),
    )),
  }
}

pub fn default_store_path() -> std::path::PathBuf {
  store_path_for_home(&std::env::var("HOME").unwrap_or_default())
}

pub fn store_path_for_home(home: &str) -> std::path::PathBuf {
  Path::new(home).join("Library/Group Containers/group.com.apple.notes/NoteStore.sqlite")
}

#[cfg(test)]
mod attachment_fixture;
#[cfg(test)]
mod attachment_tests;
#[cfg(test)]
mod fixture;
#[cfg(test)]
pub(crate) fn test_sample_store() -> (fixture::TmpDb, std::path::PathBuf) {
  fixture::sample_store()
}
#[cfg(test)]
mod tests;
