//! The bridge's `webkit` provider for exports: `render_pdf` prints a page (JavaScript off; network loads blocked, or
//! `https:` images only with `allow_remote_images`) to a file at `output_path`, and `merge_pdfs` joins PDF files in
//! order into one. Both refuse to overwrite a file.

use std::path::Path;

use serde_json::{Value, json};

use crate::attachment::absolute_path;
use crate::config::ProviderRequest;
use crate::mail::error::{MailError, MailResult};
use crate::providers::ProviderBridge;

/// Largest page handed to one `render_pdf` call (the bridge refuses more than 64 MiB).
pub(crate) const MAX_RENDER_HTML_BYTES: usize = 48 * 1024 * 1024;

/// A PDF the bridge wrote.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PdfFile {
  pub page_count: u64,
  pub file_size: u64,
}

/// Prints `html` to a new PDF at `output`.
pub(crate) fn render_to(
  provider: &dyn ProviderBridge,
  html: &str,
  remote_images: bool,
  output: &Path,
) -> MailResult<PdfFile> {
  let payload = json!({
    "html": html,
    "allow_remote_images": remote_images,
    "output_path": absolute_path(output),
  });
  call(
    provider,
    "render_pdf",
    &payload,
    "pdf_render_failed",
    "print the message to PDF",
  )
}

/// Joins `inputs` in order into a new PDF at `output`.
pub(crate) fn merge(provider: &dyn ProviderBridge, inputs: &[&Path], output: &Path) -> MailResult<PdfFile> {
  let paths: Vec<String> = inputs.iter().map(|path| absolute_path(path)).collect();
  let payload = json!({ "pdf_paths": paths, "output_path": absolute_path(output) });
  call(
    provider,
    "merge_pdfs",
    &payload,
    "pdf_merge_failed",
    "join the PDF parts",
  )
}

fn call(
  provider: &dyn ProviderBridge,
  operation: &str,
  payload: &Value,
  code: &'static str,
  what: &str,
) -> MailResult<PdfFile> {
  let response = provider.call_provider(ProviderRequest {
    provider: "webkit".into(),
    operation: operation.into(),
    payload_json: payload.to_string(),
    reminder_list_ids: None,
    calendar_ids: None,
    contact_ids: None,
  });
  let failed = |detail: &str| MailError::new(code, format!("ABridge could not {what} ({detail})"));
  if !response.ok {
    let detail = response
      .error_json
      .as_deref()
      .and_then(|text| serde_json::from_str::<Value>(text).ok())
      .and_then(|error| error.get("code").and_then(Value::as_str).map(str::to_owned))
      .unwrap_or_else(|| "provider_error".to_owned());
    return Err(failed(&detail));
  }
  let reply: Value = serde_json::from_str(&response.payload_json).map_err(|_| failed("unreadable reply"))?;
  let file_size = reply
    .get("file_size")
    .and_then(Value::as_u64)
    .ok_or_else(|| failed("no file_size"))?;
  Ok(PdfFile {
    page_count: reply.get("page_count").and_then(Value::as_u64).unwrap_or(0),
    file_size,
  })
}
