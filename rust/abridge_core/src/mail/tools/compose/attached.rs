//! What compose attaches from mail itself: whole messages as `.eml` files (`attach_message_identifiers`) and
//! existing attachments by identifier (`attach_attachment_identifiers`), plus the one size check every attachment
//! source shares.

use abridge_mail_content::{Limits, OutgoingAttachment};

use super::NOTHING;
use super::files::MAX_ATTACHMENT_BYTES;
use crate::mail::error::{MailError, MailResult};
use crate::mail::runtime::MailRuntime;
use crate::mail::tools::ident::{self, IdKind};

/// Each message's source as received, attached as `<subject>.eml`.
pub(super) fn messages(
  runtime: &MailRuntime,
  identifiers: &[String],
  sources: &mut Option<Vec<serde_json::Value>>,
) -> MailResult<Vec<OutgoingAttachment>> {
  let limits = Limits::default();
  let mut files = Vec::with_capacity(identifiers.len());
  for text in identifiers {
    let (account, row) = ident::resolve_source(runtime, IdKind::Message, text)?;
    let detail = account.message_detail(row)?;
    let bytes = account.fetch_raw(row, limits.max_message_bytes)?;
    if let Some(sources) = sources {
      sources.push(serde_json::json!({"attached_message":ident::format(IdKind::Message,account.identifier(),row)}));
    }
    files.push(OutgoingAttachment {
      filename: format!("{}.eml", file_stem(&detail.envelope.subject)),
      mime_type: "message/rfc822".to_owned(),
      bytes,
    });
  }
  Ok(files)
}

/// Existing mail attachments, fetched from the server when not cached.
pub(super) fn attachments(
  runtime: &MailRuntime,
  identifiers: &[String],
  sources: &mut Option<Vec<serde_json::Value>>,
) -> MailResult<Vec<OutgoingAttachment>> {
  let mut files = Vec::with_capacity(identifiers.len());
  for text in identifiers {
    let (account, row) = ident::resolve_source(runtime, IdKind::Attachment, text)?;
    let attachment = account.fetch_attachment(row)?;
    if let Some(sources) = sources {
      sources.push(
        serde_json::json!({"attachment":ident::format(IdKind::Attachment, account.identifier(), row),
        "message":ident::format(IdKind::Message, account.identifier(), attachment.info.message_id)}),
      );
    }
    let bytes = attachment.bytes.ok_or_else(|| {
      MailError::new(
        "attachment_unavailable",
        format!("the file {text} could not be downloaded; try again shortly. {NOTHING}"),
      )
    })?;
    files.push(OutgoingAttachment {
      filename: attachment
        .info
        .filename
        .clone()
        .unwrap_or_else(|| format!("attachment-{row}")),
      mime_type: attachment.info.mime_type.clone(),
      bytes,
    });
  }
  Ok(files)
}

/// Refuses attachments that add up to more than one message can carry, naming the sizes and the limit.
pub(super) fn check_total<'a>(files: impl Iterator<Item = &'a OutgoingAttachment>) -> MailResult<()> {
  let files: Vec<&OutgoingAttachment> = files.collect();
  let total: u64 = files.iter().map(|file| file.bytes.len() as u64).sum();
  if total <= MAX_ATTACHMENT_BYTES {
    return Ok(());
  }
  let mut largest = files.clone();
  largest.sort_by_key(|file| std::cmp::Reverse(file.bytes.len()));
  let listed: Vec<String> = largest
    .iter()
    .take(5)
    .map(|file| format!("{} ({})", file.filename, mib(file.bytes.len() as u64)))
    .collect();
  Err(MailError::new(
    "attachments_too_large",
    format!(
      "the {} attachments add up to {}, over the {} one message can carry once encoded (largest: {}); send them \
       in several messages, or share the files another way (for example the folder mail_export_messages writes). \
       {NOTHING}",
      files.len(),
      mib(total),
      mib(MAX_ATTACHMENT_BYTES),
      listed.join(", ")
    ),
  ))
}

fn mib(bytes: u64) -> String {
  format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
}

/// A file name from a subject: letters, digits, spaces, and `-_.,()` kept, at most 80 characters.
fn file_stem(subject: &str) -> String {
  let cleaned: String = subject
    .chars()
    .map(|c| {
      if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | ',' | '(' | ')') {
        c
      } else {
        '_'
      }
    })
    .take(80)
    .collect();
  let cleaned = cleaned.trim().trim_matches('.').trim();
  if cleaned.is_empty() {
    "message".to_owned()
  } else {
    cleaned.to_owned()
  }
}
