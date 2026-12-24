//! Vision OCR through `ProviderBridge` (provider `vision`, operation `recognize_text`) and the `text_source`/`page`
//! rules. `text_source` `saved` never calls Vision; `vision` and `page` (which implies Vision) never fall back to
//! other text. A PDF goes one page at a time as a one-page PDF, at most [`MAX_VISION_PAGES`] pages per call.

use serde_json::{Value, json};

use super::AttachmentError;
use crate::config::{ProviderRequest, ProviderResponse};
use crate::providers::ProviderBridge;
use crate::rendition;

/// Most PDF pages one markdown call sends to Vision. Further pages set `pages_truncated`.
pub(crate) const MAX_VISION_PAGES: u32 = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextChoice {
  /// Text the file or provider already has; Vision only when there is none and Vision is enabled.
  Auto,
  /// Never calls Vision.
  Saved,
  /// Vision only. No fallback to other text.
  Vision,
}

/// `text_source`: markdown-only, and `saved` cannot be combined with `page` (a Vision page).
pub(crate) fn text_source(arguments: &Value, markdown: bool, page: bool) -> Result<TextChoice, AttachmentError> {
  match arguments.get("text_source") {
    None | Some(Value::Null) => Ok(TextChoice::Auto),
    Some(_) if !markdown => Err(AttachmentError::new(
      "invalid_arguments",
      "text_source applies only to format markdown",
    )),
    Some(Value::String(value)) => match value.as_str() {
      "saved" if page => Err(AttachmentError::new(
        "invalid_arguments",
        "page reads one page with Vision, so it cannot be combined with text_source saved",
      )),
      "saved" => Ok(TextChoice::Saved),
      "vision" => Ok(TextChoice::Vision),
      _ => Err(invalid_text_source()),
    },
    _ => Err(invalid_text_source()),
  }
}

fn invalid_text_source() -> AttachmentError {
  AttachmentError::new("invalid_arguments", "text_source must be saved or vision")
}

#[derive(Debug)]
pub(crate) struct PagePlan {
  pub(crate) numbers: Vec<u32>,
  pub(crate) truncated: bool,
  pub(crate) next_page: Option<u32>,
}

pub(crate) fn plan_pages(page_count: u32, requested: Option<u32>) -> Result<PagePlan, AttachmentError> {
  if let Some(page) = requested {
    if page == 0 || page > page_count {
      return Err(page_out_of_range(page, page_count));
    }
    return Ok(PagePlan {
      numbers: vec![page],
      truncated: false,
      next_page: None,
    });
  }
  if page_count == 0 {
    return Err(page_unrendered(1));
  }
  let last = page_count.min(MAX_VISION_PAGES);
  let truncated = page_count > MAX_VISION_PAGES;
  Ok(PagePlan {
    numbers: (1..=last).collect(),
    truncated,
    next_page: truncated.then_some(last + 1),
  })
}

/// Text of each page, sectioned `## Page N` when more than one was sent. `Err` holds the bridge's reason, if any.
pub(crate) fn recognize_pages(
  pages: &[(u32, Vec<u8>)],
  provider: &dyn ProviderBridge,
) -> Result<String, Option<String>> {
  if pages.is_empty() {
    return Err(None);
  }
  let mut gathered = Vec::with_capacity(pages.len());
  for (number, image) in pages {
    gathered.push((*number, recognize_one(image, provider)?));
  }
  let text = assemble_pages(&gathered);
  if text.is_empty() { Err(None) } else { Ok(text) }
}

fn assemble_pages(pages: &[(u32, String)]) -> String {
  let sections: Vec<(u32, &str)> = pages
    .iter()
    .map(|(number, text)| (*number, text.trim()))
    .filter(|(_, text)| !text.is_empty())
    .collect();
  if sections.is_empty() {
    return String::new();
  }
  if pages.len() == 1 {
    return sections[0].1.to_string();
  }
  sections
    .into_iter()
    .map(|(number, text)| format!("## Page {number}\n\n{text}"))
    .collect::<Vec<_>>()
    .join("\n\n")
}

fn recognize_one(image: &[u8], provider: &dyn ProviderBridge) -> Result<String, Option<String>> {
  let image_data = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, image);
  let response = provider.call_provider(ProviderRequest {
    provider: "vision".into(),
    operation: "recognize_text".into(),
    payload_json: json!({ "image_data": image_data }).to_string(),
    reminder_list_ids: None,
    calendar_ids: None,
    contact_ids: None,
  });
  if !response.ok {
    return Err(bridge_error_message(&response));
  }
  let text = serde_json::from_str::<Value>(&response.payload_json)
    .map(|raw| crate::agent_shape::vision_text(&raw))
    .unwrap_or_default();
  let text = text.trim().to_string();
  if text.is_empty() { Err(None) } else { Ok(text) }
}

fn bridge_error_message(response: &ProviderResponse) -> Option<String> {
  let raw = response.error_json.as_deref()?;
  let parsed = serde_json::from_str::<Value>(raw).ok();
  let message = parsed
    .as_ref()
    .and_then(|value| value.get("message"))
    .and_then(Value::as_str)
    .unwrap_or("")
    .trim()
    .trim_end_matches('.');
  if message.is_empty() {
    None
  } else {
    Some(message.to_string())
  }
}

/// A Vision read that produced no text: why (when the bridge said) and whether Vision was called at all.
pub(crate) struct VisionMiss {
  pub(crate) cause: Option<String>,
  pub(crate) called: bool,
}

/// Vision over an image in memory: the original up to the resource cap, otherwise a JPEG rendition.
pub(crate) fn vision_image_bytes(bytes: &[u8], provider: &dyn ProviderBridge) -> Result<String, VisionMiss> {
  let rendered;
  let image = if bytes.len() as u64 <= rendition::MAX_RESOURCE_BYTES {
    bytes
  } else {
    rendered = rendition::jpeg_rendition_of_bytes(bytes).ok_or(VisionMiss {
      cause: None,
      called: false,
    })?;
    rendered.as_slice()
  };
  recognize_pages(&[(1, image.to_vec())], provider).map_err(|cause| VisionMiss { cause, called: true })
}

pub(crate) enum PdfVision {
  Text {
    content: String,
    page_count: u32,
    plan: PagePlan,
  },
  Missed {
    cause: Option<String>,
    pages: Option<u32>,
  },
  NotCalled,
}

/// Vision over a PDF: the requested page, or the first [`MAX_VISION_PAGES`] pages.
pub(crate) fn vision_pdf_bytes(
  bytes: &[u8],
  page: Option<u32>,
  provider: &dyn ProviderBridge,
) -> Result<PdfVision, AttachmentError> {
  let Some(count) = pdf_page_count(bytes) else {
    if let Some(page) = page.filter(|page| *page > 1) {
      return Err(page_unrendered(page));
    }
    return Ok(PdfVision::NotCalled);
  };
  let plan = plan_pages(count, page)?;
  let mut rendered = Vec::with_capacity(plan.numbers.len());
  for number in &plan.numbers {
    match rendition::pdf_single_page(bytes, *number) {
      rendition::PdfSinglePage::Page { bytes, .. } => rendered.push((*number, bytes)),
      rendition::PdfSinglePage::OutOfRange { page_count } => return Err(page_out_of_range(*number, page_count)),
      rendition::PdfSinglePage::Unrendered { .. } => return Ok(PdfVision::NotCalled),
    }
  }
  match recognize_pages(&rendered, provider) {
    Ok(content) => Ok(PdfVision::Text {
      content,
      page_count: count,
      plan,
    }),
    Err(cause) => Ok(PdfVision::Missed {
      cause,
      pages: Some(count),
    }),
  }
}

pub(crate) fn validate_pdf_bytes(bytes: &[u8], page: u32) -> Result<(), AttachmentError> {
  match pdf_page_count(bytes) {
    Some(count) if page == 0 || page > count => Err(page_out_of_range(page, count)),
    Some(_) => Ok(()),
    None if page > 1 => Err(page_unrendered(page)),
    None => Ok(()),
  }
}

pub(crate) fn pdf_page_count(pdf: &[u8]) -> Option<u32> {
  let document = lopdf::Document::load_mem(pdf).ok()?;
  let count = u32::try_from(document.get_pages().len()).unwrap_or(0);
  (count > 0).then_some(count)
}

/// Text shown when automatic Vision ran and read nothing.
pub(crate) fn vision_tried_message(cause: Option<&str>, pages: Option<u32>) -> String {
  vision_outcome_message("Vision was tried and could not read it", cause, pages)
}

pub(crate) fn vision_failed(cause: Option<&str>, pages: Option<u32>) -> AttachmentError {
  AttachmentError::new(
    "vision_failed",
    vision_outcome_message("Vision did not return text", cause, pages),
  )
}

fn vision_outcome_message(lead: &str, cause: Option<&str>, pages: Option<u32>) -> String {
  let next = match pages.filter(|count| *count > 0) {
    Some(count) => format!("View it with format image (page 1 of {count})."),
    None => "View it with format image.".to_string(),
  };
  match cause.map(str::trim).filter(|cause| !cause.is_empty()) {
    Some(cause) => format!("{lead}: {cause}. {next}"),
    None => format!("{lead}. {next}"),
  }
}

pub(crate) fn vision_unavailable() -> AttachmentError {
  AttachmentError::new(
    "vision_unavailable",
    "Vision is disabled, so this attachment cannot be read with text_source vision",
  )
}

pub(crate) fn page_out_of_range(page: u32, page_count: u32) -> AttachmentError {
  AttachmentError::new(
    "page_out_of_range",
    format!("page {page} does not exist; the PDF has {page_count} page(s)"),
  )
}

pub(crate) fn page_unrendered(page: u32) -> AttachmentError {
  AttachmentError::new(
    "page_unrendered",
    format!("page {page} could not be rendered; use format original for the whole PDF"),
  )
}
