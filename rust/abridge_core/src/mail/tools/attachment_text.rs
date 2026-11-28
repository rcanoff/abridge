//! `mail_get_attachment` `format` `markdown`: text parts, documents and PDFs through `anydoc`, nested messages, and
//! Vision OCR under the Notes `text_source`/`page` rules.

use std::path::Path;

use abridge_mail_content::{self as content, Limits};

use super::args;
use super::attachment_shape::{self, Source, View};
use crate::attachment::extract::{self, EXTRACTION_HEADER, EXTRACTION_MAX_BYTES};
use crate::attachment::vision::{self, PdfVision, TextChoice};
use crate::mail::error::{MailError, MailResult};
use crate::providers::ProviderBridge;

pub(super) const IMAGE_HINT: &str = "No text was read from the image. It is available with format `image`.";
pub(super) const PAGE_HINT: &str = "No text layer. The page images are available with format `image`.";
pub(super) const ORIGINAL_HINT: &str = "No text can be read from this file. It is available with format `original`.";

pub(super) struct Vision<'a> {
  pub(super) provider: &'a dyn ProviderBridge,
  pub(super) enabled: bool,
  pub(super) page: Option<u32>,
  pub(super) choice: TextChoice,
}

impl Vision<'_> {
  /// `text_source` `vision`, or `page`, which implies Vision and never falls back.
  pub(super) fn explicit(&self) -> bool {
    self.choice == TextChoice::Vision || self.page.is_some()
  }

  /// The provider for an automatic read: no `text_source` and Vision enabled.
  pub(super) fn automatic(&self) -> Option<&dyn ProviderBridge> {
    (self.choice == TextChoice::Auto && self.page.is_none() && self.enabled).then_some(self.provider)
  }

  pub(super) fn require(&self) -> MailResult<&dyn ProviderBridge> {
    if self.enabled {
      Ok(self.provider)
    } else {
      Err(vision::vision_unavailable().into())
    }
  }
}

pub(super) fn markdown(source: &Source, vision: &Vision<'_>) -> MailResult<View> {
  match source.kind {
    "message" => {
      refuse_vision(vision)?;
      Ok(View::sourced(
        attachment_shape::message_markdown(&source.bytes)?,
        "message",
      ))
    }
    "text" => {
      refuse_vision(vision)?;
      text_markdown(source)
    }
    "photo" => photo_markdown(source, vision),
    _ => document_markdown(source, vision),
  }
}

/// Nested messages and text parts have no pages and nothing for Vision to read.
fn refuse_vision(vision: &Vision<'_>) -> MailResult<()> {
  if vision.page.is_some() {
    return Err(page_not_applicable());
  }
  if vision.choice == TextChoice::Vision {
    return Err(vision_not_applicable());
  }
  Ok(())
}

fn text_markdown(source: &Source) -> MailResult<View> {
  if source.bytes.len() as u64 > EXTRACTION_MAX_BYTES {
    return Err(extract::extraction_too_large().into());
  }
  let text = if source.mime == "text/html" || source.info.mime_type.eq_ignore_ascii_case("text/html") {
    attachment_shape::html_markdown(&source.bytes)?
  } else {
    content::decode_part(&source.bytes, None, None, &source.info.mime_type, &Limits::default())
      .map_err(|error| MailError::content(&error))?
      .text
      .unwrap_or_else(|| String::from_utf8_lossy(&source.bytes).into_owned())
  };
  let text = text.trim();
  if text.is_empty() {
    return Err(extract::unreadable("empty").into());
  }
  Ok(View::sourced(text.to_owned(), "document"))
}

fn photo_markdown(source: &Source, vision: &Vision<'_>) -> MailResult<View> {
  if vision.page.is_some_and(|page| page > 1) {
    return Err(args::invalid(
      "page applies only to a PDF; this attachment is a single image",
    ));
  }
  if vision.choice == TextChoice::Saved {
    return Ok(View::hint(IMAGE_HINT));
  }
  if vision.explicit() {
    let provider = vision.require()?;
    return match vision::vision_image_bytes(&source.bytes, provider) {
      Ok(text) => Ok(View::sourced(text, "vision")),
      Err(miss) => Err(vision::vision_failed(miss.cause.as_deref(), None).into()),
    };
  }
  if let Some(provider) = vision.automatic() {
    match vision::vision_image_bytes(&source.bytes, provider) {
      Ok(text) => return Ok(View::sourced(text, "vision")),
      Err(miss) if miss.called => {
        return Ok(View::sourced(
          vision::vision_tried_message(miss.cause.as_deref(), None),
          "vision",
        ));
      }
      Err(_) => {}
    }
  }
  Ok(View::hint(IMAGE_HINT))
}

fn document_markdown(source: &Source, vision: &Vision<'_>) -> MailResult<View> {
  let bytes = source.bytes.as_slice();
  if bytes.len() as u64 > EXTRACTION_MAX_BYTES {
    return Err(extract::extraction_too_large().into());
  }
  let name = Path::new(&source.name);
  let header = &bytes[..bytes.len().min(EXTRACTION_HEADER)];
  let declared_document = extract::mime_is_document(&source.info.mime_type);
  let format = extract::format_of(bytes, name);
  let pdf = format == Some(anydoc::Format::Pdf);
  if !pdf {
    refuse_vision(vision)?;
  }
  if !extract::should_extract(header, name, declared_document) {
    return Ok(View::hint(ORIGINAL_HINT));
  }
  if pdf && vision.explicit() {
    return pdf_vision(bytes, vision);
  }
  match extract::to_markdown(bytes, format) {
    Ok(text) if !text.is_empty() => Ok(View::sourced(text, "document")),
    Ok(_) if !pdf => Err(extract::unreadable("empty").into()),
    Ok(_) | Err(anydoc::ConvertError::NeedsOcr { .. }) => image_only_pdf(bytes, vision),
    Err(anydoc::ConvertError::Unsupported(_)) => Ok(View::hint(ORIGINAL_HINT)),
    Err(anydoc::ConvertError::Encrypted) => Err(extract::encrypted().into()),
    Err(other) => Err(extract::unreadable(other.code()).into()),
  }
}

/// Explicit Vision over a PDF (`text_source` `vision` or `page`): no fallback.
fn pdf_vision(bytes: &[u8], vision: &Vision<'_>) -> MailResult<View> {
  if let Some(page) = vision.page {
    vision::validate_pdf_bytes(bytes, page)?;
  }
  let provider = vision.require()?;
  match vision::vision_pdf_bytes(bytes, vision.page, provider)? {
    PdfVision::Text {
      content,
      page_count,
      plan,
    } => Ok(vision_pdf_view(content, vision.page, page_count, &plan)),
    PdfVision::Missed { cause, pages } => Err(vision::vision_failed(cause.as_deref(), pages).into()),
    PdfVision::NotCalled => Err(vision::vision_failed(None, vision::pdf_page_count(bytes)).into()),
  }
}

/// A PDF with no text layer: Vision when it is enabled and allowed, otherwise a hint to view the pages.
fn image_only_pdf(bytes: &[u8], vision: &Vision<'_>) -> MailResult<View> {
  let Some(provider) = vision.automatic() else {
    return Ok(View::hint(PAGE_HINT));
  };
  match vision::vision_pdf_bytes(bytes, None, provider)? {
    PdfVision::Text {
      content,
      page_count,
      plan,
    } => Ok(vision_pdf_view(content, None, page_count, &plan)),
    PdfVision::Missed { cause, pages } => Ok(View {
      page_count: pages,
      ..View::sourced(vision::vision_tried_message(cause.as_deref(), pages), "vision")
    }),
    PdfVision::NotCalled => Ok(View::hint(PAGE_HINT)),
  }
}

fn vision_pdf_view(content: String, requested: Option<u32>, page_count: u32, plan: &vision::PagePlan) -> View {
  View {
    page: requested,
    page_count: Some(page_count),
    pages_truncated: plan.truncated,
    next_page: plan.next_page,
    ..View::sourced(content, "vision")
  }
}

fn page_not_applicable() -> MailError {
  args::invalid("page applies only to a PDF or an image")
}

fn vision_not_applicable() -> MailError {
  args::invalid("text_source vision applies to an image or a PDF")
}
