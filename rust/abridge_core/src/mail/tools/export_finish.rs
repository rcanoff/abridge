//! The end of an export: the combined PDF joined, `index.md` written, the optional zip, and the agent-facing
//! response (files listed up to [`FILES_LISTED`], sizes, and the `attachment_paths` to send it with).

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::export_index::index_markdown;
use super::export_messages::Format;
use super::export_run::{INDEX_NAME, Run};
use super::export_zip::write_zip;
use crate::attachment::absolute_path;

/// Most files listed in the response.
const FILES_LISTED: usize = 50;
/// Most files offered as `attachment_paths` without a zip.
const PATHS_OFFERED: usize = 10;

impl Run<'_> {
  /// Joins the combined parts, writes the index and the zip, and shapes the response.
  pub(crate) fn finish(mut self) -> Value {
    let mut notes = Vec::new();
    self.join_parts(&mut notes);
    let index = index_markdown(&self.options.title, &self.rows, &self.options.zone);
    let index_path = match self.destination.dir.write_bytes(INDEX_NAME, index.as_bytes()) {
      Ok(path) => Some(path),
      Err(error) => {
        notes.push(format!("the index could not be written ({})", error.kind()));
        None
      }
    };
    let index_size = index_path.as_ref().map_or(0, |_| index.len() as u64);
    let archive = if self.options.zip {
      self.zip(index_path.as_deref(), &mut notes)
    } else {
      None
    };
    let mut response = self.response(index_size, archive.as_ref());
    if let Some(path) = &index_path {
      response["index_path"] = json!(absolute_path(path));
    }
    if !notes.is_empty() {
      response["notes"] = json!(notes);
    }
    response
  }

  fn zip(&self, index_path: Option<&Path>, notes: &mut Vec<String>) -> Option<(PathBuf, u64)> {
    let mut entries: Vec<(String, &Path)> = self
      .files
      .iter()
      .map(|file| (file.relative.clone(), file.path.as_path()))
      .collect();
    if let Some(path) = index_path {
      entries.push((INDEX_NAME.to_owned(), path));
    }
    let output = self.destination.path.join(format!("{}.zip", self.options.title));
    match write_zip(&output, &entries) {
      Ok(size) => Some((output, size)),
      Err(error) => {
        let _ = std::fs::remove_file(&output);
        notes.push(format!(
          "the zip could not be written ({}); the files are in export_directory",
          error.kind()
        ));
        None
      }
    }
  }

  fn response(&self, index_size: u64, archive: Option<&(PathBuf, u64)>) -> Value {
    // Whole-export files (a combined PDF and its parts) first, so the cap never hides them.
    let ordered = self
      .files
      .iter()
      .filter(|file| file.message_identifier.is_none())
      .chain(self.files.iter().filter(|file| file.message_identifier.is_some()));
    let listed: Vec<Value> = ordered
      .take(FILES_LISTED)
      .map(|file| {
        let mut entry = json!({ "path": absolute_path(&file.path), "kind": file.kind, "file_size": file.size });
        if let Some(pages) = file.page_count {
          entry["page_count"] = json!(pages);
        }
        if let Some(identifier) = &file.message_identifier {
          entry["message_identifier"] = json!(identifier);
        }
        if file.message_identifier.is_none() && !self.sections.is_empty() {
          entry["sections"] = json!(self.sections.iter().take(FILES_LISTED).collect::<Vec<_>>());
          if self.sections.len() > FILES_LISTED {
            entry["sections_more"] = json!(self.sections.len() - FILES_LISTED);
          }
        }
        entry
      })
      .collect();
    let archive_size = archive.map_or(0, |(_, size)| *size);
    let mut response = json!({
      "export_directory": absolute_path(&self.destination.path),
      "format": match self.options.format { Format::Eml => "eml", Format::Pdf => "pdf" },
      "message_count": self.exported,
      "files": listed,
      "total_size": self.total + index_size + archive_size,
    });
    if self.files.len() > FILES_LISTED {
      response["files_more"] = json!(self.files.len() - FILES_LISTED);
      response["files_hint"] = json!(format!(
        "files lists the first {FILES_LISTED}; index_path lists every message with its file, start page, and \
         attachment files, and every file is in export_directory"
      ));
    }
    let offered: Option<Vec<String>> = match archive {
      Some((path, _)) => {
        response["archive_path"] = json!(absolute_path(path));
        Some(vec![absolute_path(path)])
      }
      None if !self.files.is_empty() && self.files.len() <= PATHS_OFFERED => {
        Some(self.files.iter().map(|file| absolute_path(&file.path)).collect())
      }
      None => None,
    };
    response["send_hint"] = json!(match &offered {
      Some(_) => "To email this export, pass attachment_paths as attachment_paths to mail_create_draft or \
                  mail_send_message; check total_size against the mail server's message size limit first."
        .to_owned(),
      None => format!(
        "{} files are too many to attach one by one; export again with archive zip for one file to attach, or \
         share export_directory another way.",
        self.files.len()
      ),
    });
    if let Some(paths) = offered {
      response["attachment_paths"] = json!(paths);
    }
    if self.destination.private {
      response["expires_hint"] = json!(
        "export_directory is a private temporary folder removed after a day; pass destination_directory to keep \
         the export"
      );
    }
    response
  }
}
