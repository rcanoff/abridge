//! The `attachment_kind` filter: a coarse store pre-filter (MIME prefixes and file extensions) refined by the same
//! `kind` words attachment cards show, so it works from `BODYSTRUCTURE` metadata before bytes are fetched.

use abridge_mail_store::AttachmentLike;

use super::args::invalid;
use super::attachment_shape;
use crate::mail::error::MailResult;

/// Every `kind` word, as attachment cards name them.
pub(crate) const KINDS: [&str; 8] = ["pdf", "photo", "document", "text", "audio", "video", "message", "file"];

/// The validated `attachment_kind` argument.
pub(crate) fn argument(arguments: &serde_json::Value) -> MailResult<Option<&'static str>> {
  let Some(text) = super::args::string(arguments, "attachment_kind") else {
    return Ok(None);
  };
  KINDS
    .iter()
    .find(|kind| kind.eq_ignore_ascii_case(text))
    .copied()
    .map(Some)
    .ok_or_else(|| invalid(format!("attachment_kind {text:?} is not one of {}", KINDS.join(", "))))
}

/// A superset of the attachments of `kind`, for the store's SQL.
pub(crate) fn coarse(kind: &str) -> AttachmentLike {
  let (prefixes, extensions): (&[&str], &[&str]) = match kind {
    "pdf" => (&["application/pdf"], &["pdf"]),
    "photo" => (
      &["image/"],
      &[
        "jpg", "jpeg", "png", "gif", "heic", "heif", "webp", "tif", "tiff", "bmp",
      ],
    ),
    "audio" => (&["audio/"], &["mp3", "m4a", "wav", "aac", "flac", "ogg", "aiff"]),
    "video" => (&["video/"], &["mp4", "mov", "m4v", "avi", "mkv", "webm"]),
    "message" => (&["message/rfc822"], &["eml"]),
    "text" => (&["text/"], &[]),
    "document" => (&["application/", "text/"], &[]),
    _ => (&[], &[]),
  };
  AttachmentLike {
    mime_prefixes: prefixes.iter().map(|prefix| (*prefix).to_owned()).collect(),
    extensions: extensions.iter().map(|extension| (*extension).to_owned()).collect(),
  }
}

/// Whether one non-inline attachment is of `kind`.
pub(crate) fn is(kind: &str, mime_type: &str, file_name: Option<&str>, inline: bool) -> bool {
  !inline && attachment_shape::kind(mime_type, file_name) == kind
}

#[cfg(test)]
mod tests {
  use super::{coarse, is};

  #[test]
  fn refines_the_coarse_filter_with_card_kinds() {
    assert!(is("photo", "image/jpeg", Some("WP_010.jpg"), false));
    assert!(is("photo", "application/octet-stream", Some("IMG_1.JPG"), false));
    assert!(
      !is("photo", "image/png", Some("logo.png"), true),
      "inline images are not files"
    );
    assert!(is("pdf", "application/pdf", Some("Invoice.pdf"), false));
    assert!(coarse("photo").extensions.contains(&"jpg".to_owned()));
    assert!(coarse("file").mime_prefixes.is_empty());
  }
}
