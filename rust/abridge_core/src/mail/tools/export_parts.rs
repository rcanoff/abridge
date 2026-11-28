//! The combined PDF: queued message sections printed in parts into the export's hidden `.parts` folder, then joined
//! in order with `merge_pdfs`. Up to [`PAGED_MAX`] messages, each message is its own part, so the parts' page counts
//! give every message's start page (index `Pages`, the file's `sections`); above that, parts hold one window of
//! messages (at most [`MAX_RENDER_HTML_BYTES`] of HTML) and pages are not numbered. A part that fails is retried one
//! message at a time; a failed join keeps the parts as numbered PDFs.

use std::path::{Path, PathBuf};

use abridge_mail_content::{self as content, ExportOptions};
use serde_json::{Value, json};

use super::export_attach::io_failed;
use super::export_messages::PAGED_MAX;
use super::export_pdf::{self, MAX_RENDER_HTML_BYTES};
use super::export_run::{PARTS_DIR, Part, Run, Section, Written, skip};
use crate::mail::error::MailError;

impl Run<'_> {
  /// Prints the queued sections as combined parts.
  pub(super) fn print_pending(&mut self, skipped: &mut Vec<Value>) {
    let pending = std::mem::take(&mut self.pending);
    if self.options.page_numbers {
      for section in pending {
        self.print_part(vec![section], skipped);
      }
      return;
    }
    let mut group: Vec<Section> = Vec::new();
    let mut bytes = 0;
    for section in pending {
      if !group.is_empty() && bytes + section.html.len() > MAX_RENDER_HTML_BYTES {
        self.print_part(std::mem::take(&mut group), skipped);
        bytes = 0;
      }
      bytes += section.html.len();
      group.push(section);
    }
    if !group.is_empty() {
      self.print_part(group, skipped);
    }
  }

  fn print_part(&mut self, sections: Vec<Section>, skipped: &mut Vec<Value>) {
    let html: Vec<String> = sections.iter().map(|section| section.html.clone()).collect();
    let rows: Vec<usize> = sections.iter().map(|section| section.row).collect();
    match self.render_part(&html, rows) {
      Ok(()) => {}
      Err(_) if sections.len() > 1 => {
        for section in sections {
          self.print_part(vec![section], skipped);
        }
      }
      Err(error) => {
        for section in sections {
          let row = &mut self.rows[section.row];
          row.file = format!("not exported ({})", error.code);
          skipped.push(skip(&row.message_identifier, &error));
          self.exported = self.exported.saturating_sub(1);
        }
      }
    }
  }

  fn render_part(&mut self, sections: &[String], rows: Vec<usize>) -> Result<(), MailError> {
    if self.parts_dir.is_none() {
      self.parts_dir = Some(
        self
          .destination
          .dir
          .ensure_child(PARTS_DIR)
          .map_err(|error| io_failed(&error))?,
      );
    }
    let options = ExportOptions {
      remote_images: self.options.remote_images,
    };
    let html = content::export_document(&self.options.title, sections, options);
    // A fresh name per attempt: a failed render may leave its file, and the bridge never overwrites one.
    self.part_attempts += 1;
    let path = self
      .destination
      .path
      .join(PARTS_DIR)
      .join(format!("part-{:04}.pdf", self.part_attempts));
    let file = export_pdf::render_to(self.provider, &html, self.options.remote_images, &path)?;
    self.total += file.file_size;
    self.parts.push(Part {
      path,
      page_count: file.page_count,
      file_size: file.file_size,
      rows,
    });
    Ok(())
  }

  /// Joins the printed parts into `<title>.pdf` (one part is moved there as is), numbers each message's pages when
  /// parts are one message each, and removes the `.parts` folder. When the join fails, the parts are kept in order
  /// as `<title> - part N.pdf` and a note says so.
  pub(super) fn join_parts(&mut self, notes: &mut Vec<String>) {
    if self.parts.is_empty() {
      return;
    }
    let parts = std::mem::take(&mut self.parts);
    let parts_total: u64 = parts.iter().map(|part| part.file_size).sum();
    self.total = self.total.saturating_sub(parts_total);
    let name = format!("{}.pdf", self.options.title);
    let output = self.destination.path.join(&name);
    let joined = match parts.as_slice() {
      [only] => std::fs::rename(&only.path, &output)
        .map(|()| (only.page_count, only.file_size))
        .map_err(|error| io_failed(&error)),
      _ => {
        let inputs: Vec<&Path> = parts.iter().map(|part| part.path.as_path()).collect();
        export_pdf::merge(self.provider, &inputs, &output).map(|file| (file.page_count, file.file_size))
      }
    };
    match joined {
      Ok((page_count, size)) => {
        self.record(combined(output, name, size, page_count));
        if self.options.page_numbers {
          self.number_pages(&parts);
        } else {
          notes.push(format!(
            "page numbers are left out of the index and sections for a combined PDF of more than {PAGED_MAX} \
             messages; export at most {PAGED_MAX} at a time to get them"
          ));
        }
      }
      Err(error) => {
        notes.push(format!(
          "the combined PDF could not be joined ({}); its parts are saved as separate PDFs in order, and the index \
           names the part of each message",
          error.code
        ));
        for (index, part) in parts.iter().enumerate() {
          let part_name = self
            .names
            .unique(&format!("{} - part {}", self.options.title, index + 1), "pdf");
          let target = self.destination.path.join(&part_name);
          if std::fs::rename(&part.path, &target).is_ok() {
            for &row in &part.rows {
              self.rows[row].file.clone_from(&part_name);
            }
            self.record(combined(target, part_name, part.file_size, part.page_count));
          }
        }
      }
    }
    for attempt in 1..=self.part_attempts {
      let _ = std::fs::remove_file(
        self
          .destination
          .path
          .join(PARTS_DIR)
          .join(format!("part-{attempt:04}.pdf")),
      );
    }
    self.parts_dir = None;
    let _ = std::fs::remove_dir(self.destination.path.join(PARTS_DIR));
  }

  /// Start page and page count of each message, from the parts in order (one message each).
  fn number_pages(&mut self, parts: &[Part]) {
    let mut start = 1;
    for part in parts {
      for &row in &part.rows {
        let entry = &mut self.rows[row];
        entry.pages = Some((start, part.page_count));
        self.sections.push(json!({
          "message_identifier": entry.message_identifier,
          "subject": entry.subject,
          "start_page": start,
          "page_count": part.page_count,
        }));
      }
      start += part.page_count;
    }
  }
}

fn combined(path: PathBuf, name: String, size: u64, page_count: u64) -> Written {
  Written {
    path,
    relative: name,
    kind: "pdf",
    size,
    page_count: Some(page_count),
    message_identifier: None,
  }
}
