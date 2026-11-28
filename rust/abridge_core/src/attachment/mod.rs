//! Attachment handling shared by the Rust-native providers (Notes, Mail): bytes plus a file name and MIME type in,
//! agent-readable output out.
//!
//! - `sniff`: MIME type from file headers, then from the extension.
//! - `extract`: document text through `anydoc` (with the 50 MiB cap and PDF letter-spacing repair in `pdf_text`).
//! - `paging`: character windows over long text (`offset`, `max_characters`).
//! - `vision`: the `text_source`/`page` rules and Vision OCR through `ProviderBridge`, one PDF page at a time.
//! - `export`: originals copied into the private `$TMPDIR/abridge-attachments` directory with a 24 hour TTL.
//!
//! Errors are [`AttachmentError`]: a stable code and a message, converted into each provider's own error type.

pub(crate) mod export;
pub(crate) mod extract;
pub(crate) mod paging;
pub(crate) mod pdf_text;
pub(crate) mod sniff;
pub(crate) mod vision;

use std::path::Path;

use crate::rendition;

/// A shared attachment failure; providers convert it into their own error (same code and message).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub(crate) struct AttachmentError {
  pub(crate) code: &'static str,
  pub(crate) message: String,
}

impl AttachmentError {
  pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
    Self {
      code,
      message: message.into(),
    }
  }
}

/// Error for a file over the most one call returns as a blob.
pub(crate) fn too_large() -> AttachmentError {
  AttachmentError::new(
    "attachment_too_large",
    format!(
      "the attachment's file is larger than {} MiB, the most one call returns",
      rendition::MAX_RESOURCE_BYTES / 1024 / 1024
    ),
  )
}

/// A percent-encoded `file://` URI for MCP resource content.
pub(crate) fn file_uri(path: &Path) -> String {
  let mut uri = String::from("file://");
  for byte in path.to_string_lossy().bytes() {
    if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
      uri.push(byte as char);
    } else {
      uri.push_str(&format!("%{byte:02X}"));
    }
  }
  uri
}

/// `path` as an absolute path string, resolved against the working directory when relative.
pub(crate) fn absolute_path(path: &Path) -> String {
  if path.is_absolute() {
    return path.to_string_lossy().into_owned();
  }
  std::env::current_dir()
    .map(|cwd| cwd.join(path))
    .unwrap_or_else(|_| path.to_path_buf())
    .to_string_lossy()
    .into_owned()
}

#[cfg(test)]
mod tests {
  use super::file_uri;
  use std::path::Path;

  #[test]
  fn encodes_file_uris() {
    assert_eq!(file_uri(Path::new("/a b/ç.jpg")), "file:///a%20b/%C3%A7.jpg");
  }
}
