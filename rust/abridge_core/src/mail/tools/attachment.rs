//! `mail_get_attachment`. The bytes come from the cache, fetched from the server and cached on first use. `format`:
//! - `markdown` (default): text of documents, PDFs, and text parts (`text_source` `document`), a nested message
//!   rendered as a readable message (`message`), Vision OCR for photos and image-only PDFs (`vision`). The rules for
//!   `text_source` and `page` are Notes': `saved` (text from the file itself) never calls Vision; `vision`, and `page`
//!   (which implies Vision), never fall back; with neither, Vision runs only when nothing can be extracted and the
//!   Vision provider is enabled. Text is paged with `offset`/`max_characters`.
//! - `image`: a viewable JPEG (one `page` of a PDF), or the image itself when a model can view it.
//! - `original`: the file exported 0600 into the private export directory, returned as resource content up to the
//!   resource cap (else the path only).

use serde_json::Value;

use super::args;
use super::attachment_image::{image, original};
use super::attachment_shape::{self, Delivered, Source};
use super::attachment_text::{Vision, markdown};
use super::ident::{self, IdKind};
use crate::attachment::AttachmentError;
use crate::attachment::extract::EXTRACTION_MAX_BYTES;
use crate::attachment::paging::{DEFAULT_CONTENT_CHARS, MAX_CONTENT_CHARS};
use crate::attachment::vision;
use crate::mail::error::{MailError, MailResult};
use crate::mail::runtime::MailRuntime;
use crate::providers::ProviderBridge;
use crate::tool_output::ToolOutput;

impl From<AttachmentError> for MailError {
  fn from(error: AttachmentError) -> Self {
    Self::new(error.code, error.message)
  }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Delivery {
  Markdown,
  Image,
  Original,
}

pub(crate) fn get_attachment(
  runtime: &MailRuntime,
  arguments: &Value,
  provider: &dyn ProviderBridge,
  vision_enabled: bool,
) -> MailResult<ToolOutput> {
  let text = args::required_string(arguments, "attachment_identifier")?;
  let delivery = delivery(arguments)?;
  let page = requested_page(arguments, delivery)?;
  let choice = vision::text_source(arguments, delivery == Delivery::Markdown, page.is_some())?;
  let window = (
    args::count(arguments, "offset", 0, usize::MAX),
    args::count(
      arguments,
      "max_characters",
      DEFAULT_CONTENT_CHARS as usize,
      MAX_CONTENT_CHARS as usize,
    )
    .max(1),
  );
  let (account, row) = ident::resolve(runtime, IdKind::Attachment, text)?;
  let attachment = account.fetch_attachment(row)?;
  let Some(bytes) = attachment.bytes else {
    return Err(MailError::new(
      "attachment_unavailable",
      "the attachment's bytes could not be read from the server; try again",
    ));
  };
  let source = Source::new(account.identifier(), attachment.info, bytes);
  match delivery {
    Delivery::Markdown => {
      let vision = Vision {
        provider,
        enabled: vision_enabled,
        page,
        choice,
      };
      let mut view = markdown(&source, &vision)?;
      if source.kind == "pdf" && view.page_count.is_none() && source.bytes.len() as u64 <= EXTRACTION_MAX_BYTES {
        view.page_count = vision::pdf_page_count(&source.bytes);
      }
      let delivered = Delivered {
        view: Some(view),
        window: Some(window),
        ..Delivered::default()
      };
      Ok(ToolOutput::json(attachment_shape::payload(
        &source, "markdown", delivered,
      )))
    }
    Delivery::Image => image(&source, page),
    Delivery::Original => original(&source),
  }
}

fn delivery(arguments: &Value) -> MailResult<Delivery> {
  match args::string(arguments, "format") {
    None | Some("markdown") => Ok(Delivery::Markdown),
    Some("image") => Ok(Delivery::Image),
    Some("original") => Ok(Delivery::Original),
    Some(_) => Err(args::invalid("format must be markdown, image, or original")),
  }
}

fn requested_page(arguments: &Value, delivery: Delivery) -> MailResult<Option<u32>> {
  match arguments.get("page") {
    None | Some(Value::Null) => Ok(None),
    Some(_) if delivery == Delivery::Original => Err(args::invalid("page applies only to format markdown or image")),
    Some(value) => match value.as_u64().filter(|page| *page >= 1) {
      Some(page) => Ok(Some(u32::try_from(page).unwrap_or(u32::MAX))),
      None => Err(args::invalid("page must be a whole number of 1 or more")),
    },
  }
}
