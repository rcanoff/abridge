//! Attachment files of an export (`attachments/NNN/`), the bookkeeping of every file written, and the per-message
//! errors an export reports in `skipped`.

use std::path::PathBuf;

use abridge_mail_content::ParsedMessage;
use serde_json::Value;

use super::export_messages::MAX_EXPORT_TOTAL;
use super::export_names::Names;
use super::export_run::{Run, Written, skip};
use crate::mail::error::MailError;

/// Most attachment files saved per message.
const MAX_ATTACHMENTS: usize = 50;

impl Run<'_> {
  pub(super) fn attachments(&mut self, parsed: &ParsedMessage, row: usize, identifier: &str, skipped: &mut Vec<Value>) {
    let files: Vec<_> = parsed
      .attachments
      .iter()
      .filter(|attachment| !attachment.inline)
      .collect();
    if files.is_empty() {
      return;
    }
    let folder = format!("{:0width$}", self.number, width = self.width);
    let dir = match self
      .destination
      .dir
      .ensure_child("attachments")
      .and_then(|parent| parent.ensure_child(&folder))
    {
      Ok(dir) => dir,
      Err(error) => {
        skipped.push(skip(identifier, &attachments_failed(&io_failed(&error))));
        return;
      }
    };
    let mut names = Names::default();
    for attachment in files.iter().take(MAX_ATTACHMENTS) {
      let name = names.attachment(&attachment.filename, self.name_bytes);
      match dir.write_bytes(&name, &attachment.bytes) {
        Ok(path) => {
          let file = attachment_file(path, &folder, &name, attachment.bytes.len(), identifier);
          self.rows[row].attachments.push(file.relative.clone());
          self.record(file);
        }
        Err(error) => skipped.push(skip(identifier, &attachments_failed(&io_failed(&error)))),
      }
    }
    if files.len() > MAX_ATTACHMENTS {
      skipped.push(skip(
        identifier,
        &MailError::new(
          "attachments_capped",
          format!(
            "only the first {MAX_ATTACHMENTS} of {} attachments were saved; the .eml export has them all",
            files.len()
          ),
        ),
      ));
    }
  }

  /// Writes `bytes` as `name` in the export folder, a file of the message `identifier`.
  pub(super) fn write_bytes(
    &mut self,
    name: &str,
    bytes: &[u8],
    kind: &'static str,
    identifier: &str,
  ) -> Result<String, MailError> {
    let path = self
      .destination
      .dir
      .write_bytes(name, bytes)
      .map_err(|error| io_failed(&error))?;
    self.record(Written {
      path,
      relative: name.to_owned(),
      kind,
      size: bytes.len() as u64,
      page_count: None,
      message_identifier: Some(identifier.to_owned()),
    });
    Ok(name.to_owned())
  }

  /// Counts a written file toward the size cap and the response.
  pub(super) fn record(&mut self, file: Written) {
    self.total += file.size;
    self.files.push(file);
  }
}

fn attachment_file(path: PathBuf, folder: &str, name: &str, size: usize, identifier: &str) -> Written {
  Written {
    path,
    relative: format!("attachments/{folder}/{name}"),
    kind: "attachment",
    size: size as u64,
    page_count: None,
    message_identifier: Some(identifier.to_owned()),
  }
}

pub(super) fn size_limit() -> MailError {
  MailError::new(
    "export_size_limit",
    format!(
      "the export reached its {} MiB limit before this message; export it in another call",
      MAX_EXPORT_TOTAL / (1024 * 1024)
    ),
  )
}

pub(super) fn attachments_failed(error: &MailError) -> MailError {
  MailError::new(
    "attachments_failed",
    format!(
      "the message was exported but its attachment files were not saved ({})",
      error.code
    ),
  )
}

pub(super) fn io_failed(error: &std::io::Error) -> MailError {
  MailError::new(
    "export_failed",
    format!("could not write an export file ({})", error.kind()),
  )
}
