//! Message exports an agent asks for: the raw source (`eml`), a self-contained page (`html`, remote content blocked
//! by the content crate's CSP), and that page printed to PDF by the bridge's `webkit` provider (`render_pdf`,
//! JavaScript off, network loads blocked unless `remote_images` allows `https:` images). Files go to the private
//! export directory (`0700`, files `0600`, swept after 24 hours); only the path reaches the agent.

use std::sync::Arc;

use abridge_mail_content::{self as content, ExportHeader, ExportOptions, Limits};
use base64::Engine;
use serde_json::{Value, json};

use super::export_index::stamp;
use super::ident::{self, IdKind};
use crate::attachment::export::{export_bytes_in, export_root};
use crate::attachment::{absolute_path, file_uri};
use crate::config::ProviderRequest;
use crate::mail::account::MailAccount;
use crate::mail::error::{MailError, MailResult};
use crate::providers::ProviderBridge;

/// Largest raw message exported.
pub(super) const MAX_EXPORT_BYTES: usize = 50 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ExportKind {
  Eml,
  Html,
  Pdf,
}

impl ExportKind {
  const fn extension(self) -> &'static str {
    match self {
      Self::Eml => "eml",
      Self::Html => "html",
      Self::Pdf => "pdf",
    }
  }

  const fn mime_type(self) -> &'static str {
    match self {
      Self::Eml => "message/rfc822",
      Self::Html => "text/html",
      Self::Pdf => "application/pdf",
    }
  }
}

pub(super) fn export(
  account: &Arc<MailAccount>,
  message_id: i64,
  kind: ExportKind,
  remote_images: bool,
  provider: &dyn ProviderBridge,
) -> MailResult<Value> {
  let detail = account.message_detail(message_id)?;
  let raw = account.fetch_raw(message_id, MAX_EXPORT_BYTES)?;
  let bytes = match kind {
    ExportKind::Eml => raw,
    ExportKind::Html => page(&raw, ExportOptions::default())?.into_bytes(),
    ExportKind::Pdf => render_pdf(provider, &page(&raw, ExportOptions { remote_images })?, remote_images)?,
  };
  let identifier = ident::format(IdKind::Message, account.identifier(), message_id);
  let name = format!("{}.{}", file_stem(&detail.envelope.subject), kind.extension());
  let path = export_bytes_in(&export_root(), &identifier, &name, &bytes).map_err(|error| {
    MailError::new(
      "export_failed",
      format!(
        "could not write the export file ({}); nothing was changed",
        error.kind()
      ),
    )
  })?;
  Ok(json!({
    "message_identifier": identifier,
    "kind": kind.extension(),
    "mime_type": kind.mime_type(),
    "file_path": absolute_path(&path),
    "file_uri": file_uri(&path),
    "file_size": bytes.len(),
  }))
}

/// The page, its header date in the server Mac's zone with the offset (as `mail_export_messages` shows times).
fn page(raw: &[u8], options: ExportOptions) -> MailResult<String> {
  let parsed = content::parse(raw, &Limits::default()).map_err(|error| MailError::content(&error))?;
  let zone = jiff::tz::TimeZone::system();
  let header = ExportHeader {
    date: parsed.headers.date.map(|date| stamp(date, &zone)),
    ..ExportHeader::from_message(&parsed)
  };
  Ok(content::export_html_with(&parsed, &header, options))
}

fn render_pdf(provider: &dyn ProviderBridge, html: &str, remote_images: bool) -> MailResult<Vec<u8>> {
  let response = provider.call_provider(ProviderRequest {
    provider: "webkit".into(),
    operation: "render_pdf".into(),
    payload_json: json!({ "html": html, "allow_remote_images": remote_images }).to_string(),
    reminder_list_ids: None,
    calendar_ids: None,
    contact_ids: None,
  });
  let failed = |detail: &str| {
    MailError::new(
      "pdf_render_failed",
      format!("ABridge could not print the message to PDF ({detail}); try format html. Nothing was changed"),
    )
  };
  if !response.ok {
    let code = response
      .error_json
      .as_deref()
      .and_then(|text| serde_json::from_str::<Value>(text).ok())
      .and_then(|error| error.get("code").and_then(Value::as_str).map(str::to_owned))
      .unwrap_or_else(|| "provider_error".to_owned());
    return Err(failed(&code));
  }
  let payload: Value = serde_json::from_str(&response.payload_json).map_err(|_| failed("unreadable reply"))?;
  let data = payload
    .get("pdf_data")
    .and_then(Value::as_str)
    .ok_or_else(|| failed("no pdf_data"))?;
  base64::engine::general_purpose::STANDARD
    .decode(data)
    .map_err(|_| failed("pdf_data is not base64"))
}

/// A file name stem from the subject: path separators and control characters removed, at most 80 characters.
fn file_stem(subject: &str) -> String {
  let stem: String = subject
    .chars()
    .map(|c| if c == '/' || c == ':' || c.is_control() { ' ' } else { c })
    .collect::<String>()
    .split_whitespace()
    .collect::<Vec<_>>()
    .join(" ")
    .chars()
    .take(80)
    .collect();
  let stem = stem.trim_start_matches('.').trim().to_owned();
  if stem.is_empty() { "message".to_owned() } else { stem }
}

#[cfg(test)]
mod tests {
  use super::file_stem;

  #[test]
  fn file_stems_stay_in_their_folder() {
    assert_eq!(file_stem("Re: plan/../x"), "Re plan .. x");
    assert_eq!(file_stem(".."), "message");
    assert_eq!(file_stem(""), "message");
  }
}
