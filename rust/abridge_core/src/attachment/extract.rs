//! Document text through `anydoc`: PDF, Office, OpenDocument, RTF, EPUB, CSV, and plain text. A PDF's Markdown has
//! its letter-spacing repaired (`pdf_text`). Callers read at most [`EXTRACTION_MAX_BYTES`] and check the header with
//! [`should_extract`] before loading a whole file.

use std::path::Path;

use super::AttachmentError;
use super::pdf_text;
use super::sniff::sniff_bytes;

/// Largest attachment `anydoc` is asked to read. Larger files return `extraction_too_large`.
pub(crate) const EXTRACTION_MAX_BYTES: u64 = 50 * 1024 * 1024;
/// Header bytes read to decide whether a file is worth extracting.
pub(crate) const EXTRACTION_HEADER: usize = 1024;

/// Documents anydoc can convert. Video and audio headers are refused before the rest of the file is read; a document
/// signature still wins when the extension or declared type is wrong. `declared_document` is the provider's own type
/// information (a Notes UTI, a mail MIME type) naming a document.
pub(crate) fn should_extract(header: &[u8], name: &Path, declared_document: bool) -> bool {
  if sniff_bytes(header).is_some_and(|mime| mime.starts_with("video/") || mime.starts_with("audio/")) {
    return false;
  }
  header_is_document(header) || anydoc::Format::from_path(name).is_some() || declared_document
}

pub(crate) fn header_is_document(bytes: &[u8]) -> bool {
  bytes.starts_with(b"%PDF")
    || bytes.starts_with(b"{\\rtf")
    || bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1])
    || bytes.starts_with(b"PK\x03\x04")
    || bytes.windows(5).any(|window| window == b"%PDF-")
}

/// Whether a MIME type names a document anydoc converts.
pub(crate) fn mime_is_document(mime_type: &str) -> bool {
  matches!(
    mime_type.trim().to_ascii_lowercase().as_str(),
    "application/pdf"
      | "application/rtf"
      | "text/rtf"
      | "text/csv"
      | "text/tab-separated-values"
      | "application/msword"
      | "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
      | "application/vnd.ms-excel"
      | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
      | "application/vnd.ms-powerpoint"
      | "application/vnd.openxmlformats-officedocument.presentationml.presentation"
      | "application/vnd.oasis.opendocument.text"
      | "application/vnd.oasis.opendocument.spreadsheet"
      | "application/vnd.oasis.opendocument.presentation"
      | "application/epub+zip"
  )
}

/// The document format of `bytes`: their signature first, then `name`'s extension.
pub(crate) fn format_of(bytes: &[u8], name: &Path) -> Option<anydoc::Format> {
  anydoc::Format::from_bytes(bytes).or_else(|| anydoc::Format::from_path(name))
}

/// Markdown of a document, trimmed; empty when the document has no text. A PDF's letter-spacing is repaired.
pub(crate) fn to_markdown(bytes: &[u8], format: Option<anydoc::Format>) -> Result<String, anydoc::ConvertError> {
  let markdown = anydoc::to_markdown_bytes(bytes, format)?;
  let trimmed = markdown.trim();
  if format == Some(anydoc::Format::Pdf) && !trimmed.is_empty() {
    Ok(pdf_text::repair_tracked_markdown(trimmed, bytes))
  } else {
    Ok(trimmed.to_string())
  }
}

pub(crate) fn extraction_too_large() -> AttachmentError {
  AttachmentError::new(
    "extraction_too_large",
    format!(
      "the file is larger than {} MiB, so its text was not read",
      EXTRACTION_MAX_BYTES / 1024 / 1024
    ),
  )
}

pub(crate) fn encrypted() -> AttachmentError {
  AttachmentError::new(
    "attachment_encrypted",
    "the file is encrypted, so its text cannot be read",
  )
}

pub(crate) fn unreadable(code: &str) -> AttachmentError {
  AttachmentError::new(
    "attachment_unreadable",
    format!("the file could not be converted to Markdown ({code})"),
  )
}

#[cfg(test)]
mod tests {
  use super::{format_of, should_extract, to_markdown};
  use std::path::Path;

  #[test]
  fn converts_csv_and_refuses_movies() {
    let csv = b"a,b\n1,2\n";
    let format = format_of(csv, Path::new("totals.csv"));
    assert!(to_markdown(csv, format).unwrap().contains('1'));
    let mut movie = vec![0, 0, 0, 16];
    movie.extend_from_slice(b"ftypqt  \0\0\0\0");
    assert!(!should_extract(&movie, Path::new("clip.pdf"), true));
    assert!(should_extract(b"%PDF-1.4", Path::new("blob"), false));
  }
}
