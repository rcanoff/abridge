//! `mail_get_message`: one message as Markdown, or an `eml`/`html`/`pdf` export.

use serde_json::Value;

use super::args::{self, invalid};
use super::export::{self, ExportKind};
use super::ident::{self, IdKind};
use super::shape;
use crate::mail::error::{MailError, MailResult};
use crate::mail::runtime::MailRuntime;
use crate::providers::ProviderBridge;
use crate::tool_output::ToolOutput;

pub(super) fn get_message(
  runtime: &MailRuntime,
  arguments: &Value,
  provider: &dyn ProviderBridge,
) -> MailResult<ToolOutput> {
  let (account, message_id) = match args::string(arguments, "message_identifier") {
    Some(text) => ident::resolve(runtime, IdKind::Message, text)?,
    None => {
      let text = args::required_string(arguments, "thread_identifier")?;
      let (account, thread_id) = ident::resolve(runtime, IdKind::Thread, text)?;
      let detail = account.read(|store| store.thread(thread_id))?.ok_or_else(|| {
        MailError::new(
          "thread_not_found",
          format!("no cached thread {text:?}; list threads or search again for current identifiers"),
        )
      })?;
      match detail.messages.as_slice() {
        [only] => (account, only.id),
        messages => {
          let choices = messages
            .iter()
            .map(|message| ident::format(IdKind::Message, account.identifier(), message.id))
            .collect::<Vec<_>>()
            .join(", ");
          return Err(invalid(format!(
            "{text} has {} messages; pass one of them as message_identifier ({choices}), or read them all with \
             mail_get_thread",
            messages.len()
          )));
        }
      }
    }
  };
  account.refresh_for_message(message_id);
  account.readable_message(message_id)?;
  let format = args::string(arguments, "format").unwrap_or("markdown");
  if format == "headers" {
    if args::boolean(arguments, "remote_images") == Some(true) {
      return Err(invalid(
        "remote_images applies to format pdf only; pass format pdf, or leave remote_images out",
      ));
    }
    return super::headers::get_headers(&account, message_id).map(ToolOutput::json);
  }
  let kind = match format {
    "markdown" => None,
    "eml" => Some(ExportKind::Eml),
    "html" => Some(ExportKind::Html),
    "pdf" => Some(ExportKind::Pdf),
    other => {
      return Err(invalid(format!(
        "format {other:?} is not one of markdown, headers, eml, html, pdf"
      )));
    }
  };
  let remote_images = args::boolean(arguments, "remote_images").unwrap_or(false);
  if remote_images && kind != Some(ExportKind::Pdf) {
    return Err(invalid(
      "remote_images applies to format pdf only; pass format pdf, or leave remote_images out",
    ));
  }
  match kind {
    None => {
      let include_quoted = args::boolean(arguments, "include_quoted").unwrap_or(false);
      let detail = account.ensure_body(message_id)?;
      Ok(ToolOutput::json(shape::message_detail(
        &account,
        &detail,
        include_quoted,
      )))
    }
    Some(kind) => export::export(&account, message_id, kind, remote_images, provider).map(ToolOutput::json),
  }
}
