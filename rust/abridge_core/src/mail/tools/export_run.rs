//! The work of one `mail_export_messages` call, a window of messages at a time: fetch their raw sources (batched),
//! write each `.eml` or PDF and its attachments (`export_attach`), and queue combined-PDF sections, printed in parts
//! of at most [`WINDOW`] messages (`export_parts`); `export_finish` joins them and writes the index, the zip, and the
//! response. Every failure is per message and lands in `skipped`.

use std::path::PathBuf;

use abridge_mail_content::{self as content, ExportHeader, ExportOptions, Limits, ParsedMessage};
use serde_json::{Value, json};

use super::export::MAX_EXPORT_BYTES;
use super::export_attach::{attachments_failed, size_limit};
use super::export_dest::Destination;
use super::export_index::{IndexRow, stamp};
use super::export_messages::{Format, Item, MAX_EXPORT_TOTAL, Options};
use super::export_names::{MAX_NAME_BYTES, Names, message_stem, sender};
use super::export_pdf;
use crate::mail::error::MailError;
use crate::private_dir::OpenDir;
use crate::providers::ProviderBridge;

/// Messages fetched, and printed as one combined part, at a time.
pub(crate) const WINDOW: usize = 25;
pub(super) const INDEX_NAME: &str = "index.md";
pub(super) const PARTS_DIR: &str = ".parts";

/// A `skipped` entry.
pub(crate) fn skip(identifier: &str, error: &MailError) -> Value {
  json!({ "message_identifier": identifier, "code": error.code, "message": error.message })
}

/// A file the export wrote.
pub(super) struct Written {
  pub path: PathBuf,
  /// Path inside the export folder, `/`-separated (its name in the zip).
  pub relative: String,
  pub kind: &'static str,
  pub size: u64,
  pub page_count: Option<u64>,
  pub message_identifier: Option<String>,
}

/// A combined-PDF section waiting to be printed: its index row and HTML.
pub(super) struct Section {
  pub row: usize,
  pub html: String,
}

/// A printed part of the combined PDF and the index rows it holds.
pub(super) struct Part {
  pub path: PathBuf,
  pub page_count: u64,
  pub file_size: u64,
  pub rows: Vec<usize>,
}

/// Longest path the export writes, in bytes (macOS allows 1024).
const MAX_PATH_BYTES: usize = 1000;
/// Room for `attachments/NNNN/` under the export folder.
const ATTACHMENT_PREFIX_BYTES: usize = 20;

pub(crate) struct Run<'a> {
  pub(super) destination: &'a Destination,
  pub(super) options: &'a Options,
  pub(super) provider: &'a dyn ProviderBridge,
  pub(super) names: Names,
  pub(super) width: usize,
  /// Longest file name that keeps every path within [`MAX_PATH_BYTES`].
  pub(super) name_bytes: usize,
  pub(super) number: usize,
  pub(super) files: Vec<Written>,
  pub(super) rows: Vec<IndexRow>,
  /// Bytes written so far, parts included.
  pub(crate) total: u64,
  pub(super) parts: Vec<Part>,
  pub(super) parts_dir: Option<OpenDir>,
  pub(super) part_attempts: usize,
  pub(super) pending: Vec<Section>,
  pub(super) exported: usize,
  pub(super) full: bool,
  /// Each message's place in the combined PDF, when pages are numbered.
  pub(super) sections: Vec<Value>,
}

impl<'a> Run<'a> {
  pub(crate) fn new(
    destination: &'a Destination,
    options: &'a Options,
    provider: &'a dyn ProviderBridge,
    count: usize,
  ) -> Self {
    let mut names = Names::default();
    for reserved in [INDEX_NAME, "attachments", PARTS_DIR] {
      names.unique(reserved, "");
    }
    for extension in ["pdf", "zip"] {
      names.unique(&options.title, extension);
    }
    Self {
      destination,
      options,
      provider,
      names,
      width: count.to_string().len().max(3),
      name_bytes: MAX_NAME_BYTES.min(
        MAX_PATH_BYTES
          .saturating_sub(destination.path.as_os_str().len())
          .saturating_sub(ATTACHMENT_PREFIX_BYTES),
      ),
      number: 0,
      files: Vec::new(),
      rows: Vec::new(),
      total: 0,
      parts: Vec::new(),
      parts_dir: None,
      part_attempts: 0,
      pending: Vec::new(),
      exported: 0,
      full: false,
      sections: Vec::new(),
    }
  }

  /// Exports one window of messages, in order.
  pub(crate) fn window(&mut self, items: &[Item], skipped: &mut Vec<Value>) {
    if self.full {
      skipped.extend(items.iter().map(|item| skip(&item.identifier, &size_limit())));
      return;
    }
    let mut raws = Vec::with_capacity(items.len());
    let mut start = 0;
    while start < items.len() {
      let account = &items[start].account;
      let end = items[start..]
        .iter()
        .position(|item| !std::sync::Arc::ptr_eq(&item.account, account))
        .map_or(items.len(), |offset| start + offset);
      let ids: Vec<i64> = items[start..end].iter().map(|item| item.detail.id).collect();
      raws.extend(
        account
          .fetch_raw_many(&ids, MAX_EXPORT_BYTES, Some(&items[start..end]))
          .into_iter()
          .map(|(_, raw)| raw),
      );
      start = end;
    }
    for (item, raw) in items.iter().zip(raws) {
      if self.total >= MAX_EXPORT_TOTAL {
        self.full = true;
      }
      if self.full {
        skipped.push(skip(&item.identifier, &size_limit()));
        continue;
      }
      match raw {
        Ok(raw) => self.message(item, &raw, skipped),
        Err(error) => skipped.push(skip(&item.identifier, &error)),
      }
    }
    self.print_pending(skipped);
  }

  fn message(&mut self, item: &Item, raw: &[u8], skipped: &mut Vec<Value>) {
    let needs_parse = self.options.format == Format::Pdf || self.options.include_attachments;
    let parsed = if needs_parse {
      match content::parse(raw, &Limits::default()) {
        Ok(parsed) => Some(parsed),
        Err(error) if self.options.format == Format::Pdf => {
          skipped.push(skip(&item.identifier, &MailError::content(&error)));
          return;
        }
        Err(error) => {
          skipped.push(skip(&item.identifier, &attachments_failed(&MailError::content(&error))));
          None
        }
      }
    } else {
      None
    };
    self.number += 1;
    let envelope = &item.detail.envelope;
    let stem = message_stem(
      self.number,
      self.width,
      envelope.date,
      &self.options.zone,
      &envelope.from,
      &envelope.subject,
      self.name_bytes,
    );
    let row = self.rows.len();
    self.rows.push(IndexRow {
      number: self.number,
      date: envelope.date,
      from: sender(&envelope.from),
      subject: envelope.subject.clone(),
      message_identifier: item.identifier.clone(),
      file: String::new(),
      pages: None,
      attachments: Vec::new(),
    });
    let written = match (self.options.format, &parsed) {
      (Format::Eml, _) => {
        let name = self.names.unique(&stem, "eml");
        self.write_bytes(&name, raw, "eml", &item.identifier)
      }
      (Format::Pdf, Some(parsed)) => self.pdf(row, &stem, parsed, envelope.date, &item.identifier),
      (Format::Pdf, None) => Err(MailError::new("internal_error", "message not parsed")),
    };
    match written {
      Ok(file) => {
        self.rows[row].file = file;
        self.exported += 1;
      }
      Err(error) => {
        self.rows[row].file = format!("not exported ({})", error.code);
        skipped.push(skip(&item.identifier, &error));
        return;
      }
    }
    if let (true, Some(parsed)) = (self.options.include_attachments, &parsed) {
      self.attachments(parsed, row, &item.identifier, skipped);
    }
  }

  /// A per-message PDF now, or a section of the combined PDF (its file name is the combined one). The header's
  /// date is the export's time convention, as in the index and file names.
  fn pdf(
    &mut self,
    row: usize,
    stem: &str,
    parsed: &ParsedMessage,
    date: i64,
    identifier: &str,
  ) -> Result<String, MailError> {
    let options = ExportOptions {
      remote_images: self.options.remote_images,
    };
    let header = ExportHeader {
      date: Some(stamp(date, &self.options.zone)),
      ..ExportHeader::from_message(parsed)
    };
    let section = content::export_section(parsed, &header, options);
    if self.options.combine {
      self.pending.push(Section { row, html: section });
      return Ok(format!("{}.pdf", self.options.title));
    }
    let title = parsed.headers.subject.clone().unwrap_or_default();
    let html = content::export_document(&title, &[section], options);
    let name = self.names.unique(stem, "pdf");
    let path = self.destination.path.join(&name);
    let file = export_pdf::render_to(self.provider, &html, self.options.remote_images, &path)?;
    self.record(Written {
      path,
      relative: name.clone(),
      kind: "pdf",
      size: file.file_size,
      page_count: Some(file.page_count),
      message_identifier: Some(identifier.to_owned()),
    });
    Ok(name)
  }
}
