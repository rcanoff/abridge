//! Attachment text for the search index: text parts as they are, documents (PDF, Office, RTF, EPUB, …) through
//! `anydoc`. Images, audio, video, and unknown binaries contribute nothing. Blocking and CPU-bound.

use std::path::Path;

use abridge_mail_content as content;

/// Largest attachment whose text is extracted.
const EXTRACTION_MAX_BYTES: usize = 32 * 1024 * 1024;
/// Most characters of extracted text kept per attachment.
const MAX_TEXT_CHARS: usize = 1_000_000;

/// Text of an attachment's decoded bytes, or `None` when it has none worth indexing.
pub(crate) fn attachment_text(bytes: &[u8], mime_type: &str, filename: &str) -> Option<String> {
  if bytes.is_empty() || bytes.len() > EXTRACTION_MAX_BYTES {
    return None;
  }
  let mime = mime_type.to_ascii_lowercase();
  if mime.starts_with("image/") || mime.starts_with("audio/") || mime.starts_with("video/") {
    return None;
  }
  let text = if mime.starts_with("text/") && mime != "text/rtf" && mime != "text/html" {
    content::decode_part(bytes, None, None, &mime, &content::Limits::default())
      .ok()
      .and_then(|decoded| decoded.text)
  } else {
    let format = anydoc::Format::from_bytes(bytes).or_else(|| anydoc::Format::from_path(Path::new(filename)))?;
    anydoc::to_markdown_bytes(bytes, Some(format)).ok()
  }?;
  let trimmed = text.trim();
  if trimmed.is_empty() {
    return None;
  }
  Some(trimmed.chars().take(MAX_TEXT_CHARS).collect())
}

#[cfg(test)]
mod tests {
  use super::attachment_text;

  #[test]
  fn reads_text_and_skips_images() {
    assert_eq!(
      attachment_text(b"Quarterly totals\n", "text/plain", "notes.txt").as_deref(),
      Some("Quarterly totals")
    );
    assert_eq!(attachment_text(&[0x89, b'P', b'N', b'G'], "image/png", "a.png"), None);
    assert_eq!(
      attachment_text(b"\x00\x01\x02", "application/octet-stream", "blob.bin"),
      None
    );
  }
}
