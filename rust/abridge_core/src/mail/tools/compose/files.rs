//! Files from the server Mac attached to outgoing mail: absolute paths, regular files only, bounded size, MIME type from
//! the content's signature, else the extension (the shared `attachment::sniff`).

use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use abridge_mail_content::OutgoingAttachment;

use super::NOTHING;
use crate::mail::error::{MailError, MailResult};
use crate::mail::runtime::MailRuntime;
use crate::mail::tools::export_dest;

/// Largest single attached file, and the most every attachment of one message may add up to: base64 makes it about
/// 24 MiB, under the 25 MiB outgoing limit.
pub(super) const MAX_ATTACHMENT_BYTES: u64 = 18 * 1024 * 1024;

/// Reads the files to attach, each at most [`MAX_ATTACHMENT_BYTES`]; stops reading once they add up to more.
pub(super) fn read_attachments(
  runtime: &MailRuntime,
  paths: &[String],
  sources: &mut Option<Vec<serde_json::Value>>,
) -> MailResult<Vec<OutgoingAttachment>> {
  let mut total = 0u64;
  let mut attachments = Vec::with_capacity(paths.len());
  for text in paths {
    let (attachment, resolved) = read_attachment(runtime, text)?;
    if let Some(sources) = sources {
      let actual = resolved.to_str().ok_or(crate::approval::Refusal::Changed)?;
      sources.push(serde_json::json!({"requested_path":text,"resolved_path":actual}));
    }
    total += attachment.bytes.len() as u64;
    attachments.push(attachment);
    if total > MAX_ATTACHMENT_BYTES {
      super::attached::check_total(attachments.iter())?;
    }
  }
  Ok(attachments)
}

fn read_attachment(runtime: &MailRuntime, text: &str) -> MailResult<(OutgoingAttachment, PathBuf)> {
  let path = Path::new(text);
  let unreadable = |reason: &dyn std::fmt::Display| {
    MailError::new(
      "attachment_unreadable",
      format!(
        "cannot read {text:?} ({reason}); pass the absolute path of a readable file on the server Mac. {NOTHING}"
      ),
    )
  };
  if !path.is_absolute() {
    return Err(unreadable(&"not an absolute path"));
  }
  // Check the resolved target, not a caller-controlled symlink. Bind the decision to the opened file.
  let file = crate::private_dir::open_regular(path).map_err(|error| unreadable(&error))?;
  let opened = file.metadata().map_err(|error| unreadable(&error))?;
  let resolved = path.canonicalize().map_err(|error| unreadable(&error))?;
  if !export_dest::may_attach(runtime, &resolved) {
    return Err(unreadable(&"private ABridge file"));
  }
  let expected = resolved.metadata().map_err(|error| unreadable(&error))?;
  if opened.nlink() != 1 || (opened.dev(), opened.ino()) != (expected.dev(), expected.ino()) {
    return Err(unreadable(&"file changed or has multiple hard links"));
  }
  let too_large = || {
    MailError::new(
      "attachment_too_large",
      format!(
        "{text:?} is larger than {} MiB, the most one attached file may be. {NOTHING}",
        MAX_ATTACHMENT_BYTES / 1024 / 1024
      ),
    )
  };
  if opened.len() > MAX_ATTACHMENT_BYTES {
    return Err(too_large());
  }
  let mut bytes = Vec::new();
  file
    .take(MAX_ATTACHMENT_BYTES + 1)
    .read_to_end(&mut bytes)
    .map_err(|error| unreadable(&error))?;
  if bytes.len() as u64 > MAX_ATTACHMENT_BYTES {
    return Err(too_large());
  }
  let filename = path
    .file_name()
    .map(|name| name.to_string_lossy().into_owned())
    .unwrap_or_else(|| "attachment".to_owned());
  let mime_type = crate::attachment::sniff::mime_of_bytes(&bytes, &filename).to_owned();
  Ok((
    OutgoingAttachment {
      filename,
      mime_type,
      bytes,
    },
    resolved,
  ))
}
