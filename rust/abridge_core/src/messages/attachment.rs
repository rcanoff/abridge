//! `messages_get_attachment`: a file Messages keeps under `~/Library/Messages`, read through the shared
//! `attachment/` module with the same `format`, `text_source`, and `page` rules as `notes_get_attachment` and
//! `mail_get_attachment`:
//! - `markdown` (default): text of documents, PDFs, and text files; Vision OCR for photos and image-only PDFs
//!   (`text_source` `vision`, or `page`, never fall back; without either, Vision runs only when nothing can be read
//!   and the Vision provider is enabled). Paged with `offset`/`max_characters`.
//! - `image`: a viewable JPEG (one `page` of a PDF), or the image itself when a model can view it.
//! - `original`: the file exported 0600 into the private export directory, returned as resource content up to the
//!   resource cap.
//!
//! Only regular files inside `<home>/Library/Messages/Attachments` are read. A path elsewhere, a symlink, a file with
//! a second hard link, or a file Messages has not downloaded is `attachment_file_unavailable`.

use rusqlite::{OptionalExtension, params};
use serde_json::{Map, Value};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use super::Context;
use super::args;
use super::error::MessagesError;
use super::shape::attachment_kind;
use super::store;
use crate::attachment::extract::{self, EXTRACTION_HEADER, EXTRACTION_MAX_BYTES};
use crate::attachment::paging::{DEFAULT_CONTENT_CHARS, MAX_CONTENT_CHARS, page_text};
use crate::attachment::vision::{self, PdfVision, TextChoice};
use crate::attachment::{export, sniff};
use crate::providers::ProviderBridge;
use crate::rendition;
use crate::tool_output::{OutputFile, ToolOutput};

const IMAGE_HINT: &str = "No text was read from the image. It is available with format `image`.";
const PAGE_HINT: &str = "No text layer. The page images are available with format `image`.";
const ORIGINAL_HINT: &str = "No text can be read from this file. It is available with format `original`.";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Delivery {
  Markdown,
  Image,
  Original,
}

/// The attachment's row and file.
struct Source {
  identifier: String,
  message_identifier: Option<String>,
  file_name: Option<String>,
  declared_mime: Option<String>,
  path: PathBuf,
  size: u64,
  mime: &'static str,
  kind: &'static str,
}

impl Source {
  fn bytes(&self, cap: u64, too_large: fn() -> crate::attachment::AttachmentError) -> Result<Vec<u8>, MessagesError> {
    if self.size > cap {
      return Err(too_large().into());
    }
    let mut file = crate::private_dir::open_attachment(&self.path).map_err(|_| file_unavailable())?;
    let mut bytes = Vec::with_capacity(usize::try_from(self.size).unwrap_or(0));
    file
      .by_ref()
      .take(cap.saturating_add(1))
      .read_to_end(&mut bytes)
      .map_err(|_| file_unavailable())?;
    if bytes.len() as u64 > cap {
      return Err(too_large().into());
    }
    Ok(bytes)
  }

  fn export_name(&self) -> String {
    let name: String = self
      .file_name
      .as_deref()
      .unwrap_or_default()
      .trim()
      .chars()
      .map(|character| {
        if matches!(character, '/' | '\\' | '\0') || character.is_control() {
          '_'
        } else {
          character
        }
      })
      .collect();
    if name.is_empty() || name == "." || name == ".." {
      "attachment".to_owned()
    } else {
      name
    }
  }

  fn uri(&self) -> String {
    format!("messages-attachment:{}", self.identifier)
  }
}

struct Vision<'a> {
  provider: Option<&'a dyn ProviderBridge>,
  enabled: bool,
  page: Option<u32>,
  choice: TextChoice,
}

impl Vision<'_> {
  fn explicit(&self) -> bool {
    self.choice == TextChoice::Vision || self.page.is_some()
  }

  fn automatic(&self) -> Option<&dyn ProviderBridge> {
    if self.choice == TextChoice::Auto && self.page.is_none() && self.enabled {
      self.provider
    } else {
      None
    }
  }

  fn require(&self) -> Result<&dyn ProviderBridge, MessagesError> {
    match self.provider {
      Some(provider) if self.enabled => Ok(provider),
      _ => Err(vision::vision_unavailable().into()),
    }
  }
}

#[derive(Default)]
struct View {
  content: String,
  text_source: Option<&'static str>,
  page: Option<u32>,
  page_count: Option<u32>,
  pages_truncated: bool,
  next_page: Option<u32>,
}

impl View {
  fn sourced(content: String, text_source: &'static str) -> Self {
    Self {
      content,
      text_source: Some(text_source),
      ..Self::default()
    }
  }

  fn hint(content: &str) -> Self {
    Self {
      content: content.to_owned(),
      ..Self::default()
    }
  }
}

pub(crate) fn get_attachment(path: &Path, arguments: &Value, ctx: &Context<'_>) -> Result<ToolOutput, MessagesError> {
  let identifier = args::required_string(arguments, "attachment_identifier")?;
  let delivery = delivery(arguments)?;
  let page = requested_page(arguments, delivery)?;
  let choice = vision::text_source(arguments, delivery == Delivery::Markdown, page.is_some())?;
  let window = content_window(arguments)?;
  let source = locate(path, identifier, ctx.chat_ids)?;
  match delivery {
    Delivery::Markdown => {
      let vision = Vision {
        provider: ctx.provider,
        enabled: ctx.vision,
        page,
        choice,
      };
      let mut view = markdown(&source, &vision)?;
      if source.kind == "pdf" && view.page_count.is_none() && source.size <= EXTRACTION_MAX_BYTES {
        view.page_count = source
          .bytes(EXTRACTION_MAX_BYTES, extract::extraction_too_large)
          .ok()
          .and_then(|bytes| vision::pdf_page_count(&bytes));
      }
      let mut object = payload(&source, "markdown");
      put_view(&mut object, view, window);
      Ok(ToolOutput::json(Value::Object(object)))
    }
    Delivery::Image => image(&source, page),
    Delivery::Original => original(&source),
  }
}

fn delivery(arguments: &Value) -> Result<Delivery, MessagesError> {
  match args::optional_string(arguments, "format")? {
    None | Some("markdown") => Ok(Delivery::Markdown),
    Some("image") => Ok(Delivery::Image),
    Some("original") => Ok(Delivery::Original),
    Some(_) => Err(MessagesError::invalid("format must be markdown, image, or original")),
  }
}

fn requested_page(arguments: &Value, delivery: Delivery) -> Result<Option<u32>, MessagesError> {
  match arguments.get("page") {
    None | Some(Value::Null) => Ok(None),
    Some(_) if delivery == Delivery::Original => {
      Err(MessagesError::invalid("page applies only to format markdown or image"))
    }
    Some(value) => match value.as_u64().filter(|page| *page >= 1) {
      Some(page) => Ok(Some(u32::try_from(page).unwrap_or(u32::MAX))),
      None => Err(MessagesError::invalid("page must be a whole number of 1 or more")),
    },
  }
}

fn content_window(arguments: &Value) -> Result<(usize, usize), MessagesError> {
  let offset = match arguments.get("offset") {
    None | Some(Value::Null) => 0,
    Some(value) => value
      .as_u64()
      .ok_or_else(|| MessagesError::invalid("offset must be a whole number of 0 or more"))?,
  };
  let max = match arguments.get("max_characters") {
    None | Some(Value::Null) => DEFAULT_CONTENT_CHARS,
    Some(value) => value
      .as_u64()
      .filter(|max| (1..=MAX_CONTENT_CHARS).contains(max))
      .ok_or_else(|| MessagesError::invalid(format!("max_characters must be from 1 to {MAX_CONTENT_CHARS}")))?,
  };
  Ok((
    usize::try_from(offset).unwrap_or(usize::MAX),
    usize::try_from(max).unwrap_or(usize::MAX),
  ))
}

fn locate(store_path: &Path, identifier: &str, chat_ids: Option<&[String]>) -> Result<Source, MessagesError> {
  let row = store::with_scoped_snapshot(store_path, chat_ids, |conn| {
    Ok(
      conn
        .query_row(
          "SELECT a.filename, a.transfer_name, a.mime_type, a.uti, \
             (SELECT m.guid FROM message_attachment_join maj JOIN message m ON m.ROWID = maj.message_id \
               WHERE maj.attachment_id = a.ROWID ORDER BY m.ROWID LIMIT 1) \
           FROM attachment a WHERE a.guid = ?1",
          params![identifier],
          |row| {
            Ok((
              row.get::<_, Option<String>>(0)?,
              row.get::<_, Option<String>>(1)?,
              row.get::<_, Option<String>>(2)?,
              row.get::<_, Option<String>>(3)?,
              row.get::<_, Option<String>>(4)?,
            ))
          },
        )
        .optional()?,
    )
  })?;
  let Some((filename, transfer_name, declared_mime, uti, message_identifier)) = row else {
    return Err(MessagesError::new(
      "attachment_not_found",
      "no attachment has this attachment_identifier; take it from a message's attachments",
    ));
  };
  let filename = filename
    .filter(|name| !name.trim().is_empty())
    .ok_or_else(file_unavailable)?;
  let path = resolve_file(store_path, &filename)?;
  let size = std::fs::metadata(&path).map_err(|_| file_unavailable())?.len();
  let file_name = transfer_name
    .filter(|name| !name.trim().is_empty())
    .or_else(|| super::rows::base_name(&filename));
  let declared_mime = declared_mime.filter(|mime| !mime.trim().is_empty());
  let sniffed = sniff::sniff_mime(&path).filter(|mime| *mime != "application/octet-stream");
  let mime = sniffed.unwrap_or_else(|| sniff::mime_from_extension(Path::new(file_name.as_deref().unwrap_or(""))));
  let kind = match sniffed {
    Some(sniffed) if sniffed.starts_with("image/") => "photo",
    Some("application/pdf") => "pdf",
    _ => attachment_kind(declared_mime.as_deref(), uti.as_deref(), file_name.as_deref()),
  };
  Ok(Source {
    identifier: identifier.to_owned(),
    message_identifier: message_identifier.filter(|guid| !guid.is_empty()),
    file_name,
    declared_mime,
    path,
    size,
    mime,
    kind,
  })
}

/// `~/…` against the store's home; the file must be a regular file inside `<home>/Library/Messages/Attachments`, with
/// no symlink below `Messages` and no second hard link, so a recorded path cannot read another file.
pub(crate) fn resolve_file(store_path: &Path, filename: &str) -> Result<PathBuf, MessagesError> {
  let home = store::home_of(store_path).ok_or_else(file_unavailable)?;
  let raw = match filename.strip_prefix("~/") {
    Some(rest) => home.join(rest),
    None => PathBuf::from(filename),
  };
  let messages = home.join("Library/Messages");
  let root = messages.canonicalize().map_err(|_| file_unavailable())?;
  let relative = raw
    .strip_prefix(&messages)
    .or_else(|_| raw.strip_prefix(&root))
    .map_err(|_| file_unavailable())?;
  if !relative.starts_with("Attachments") || !relative.components().all(|part| matches!(part, Component::Normal(_))) {
    return Err(file_unavailable());
  }
  let expected = root.join(relative);
  crate::private_dir::attachment_metadata(&expected).map_err(|_| file_unavailable())?;
  Ok(expected)
}

fn file_unavailable() -> MessagesError {
  MessagesError::new(
    "attachment_file_unavailable",
    "the attachment's file is not on the server Mac (Messages may not have downloaded it from iCloud yet); open the \
     conversation in Messages to download it, then try again",
  )
}

fn payload(source: &Source, format: &str) -> Map<String, Value> {
  let mut object = Map::new();
  object.insert("attachment_identifier".into(), source.identifier.clone().into());
  if let Some(message) = source.message_identifier.as_deref() {
    object.insert("message_identifier".into(), message.into());
  }
  if let Some(name) = source.file_name.as_deref() {
    object.insert("file_name".into(), name.into());
  }
  object.insert(
    "mime_type".into(),
    source
      .declared_mime
      .clone()
      .unwrap_or_else(|| source.mime.to_owned())
      .into(),
  );
  object.insert("file_size".into(), source.size.into());
  object.insert("kind".into(), source.kind.into());
  object.insert("format".into(), format.into());
  object
}

fn put_view(object: &mut Map<String, Value>, view: View, (offset, max_characters): (usize, usize)) {
  let (shown, truncated, next_offset) = page_text(&view.content, offset, max_characters);
  if !shown.is_empty() {
    object.insert("content".into(), shown.into());
  }
  if truncated {
    object.insert("content_truncated".into(), true.into());
    if let Some(next) = next_offset {
      object.insert("next_offset".into(), (next as u64).into());
    }
  }
  if let Some(source) = view.text_source {
    object.insert("text_source".into(), source.into());
  }
  if let Some(page) = view.page {
    object.insert("page".into(), page.into());
  }
  if let Some(count) = view.page_count {
    object.insert("page_count".into(), count.into());
  }
  if view.pages_truncated {
    object.insert("pages_truncated".into(), true.into());
  }
  if let Some(next) = view.next_page {
    object.insert("next_page".into(), next.into());
  }
}

fn markdown(source: &Source, vision: &Vision<'_>) -> Result<View, MessagesError> {
  match source.kind {
    "photo" => photo_markdown(source, vision),
    "audio" | "video" => {
      refuse_vision(vision)?;
      Ok(View::hint(ORIGINAL_HINT))
    }
    "text" => {
      refuse_vision(vision)?;
      let bytes = source.bytes(EXTRACTION_MAX_BYTES, extract::extraction_too_large)?;
      let text = String::from_utf8_lossy(&bytes).trim().to_owned();
      if text.is_empty() {
        return Err(extract::unreadable("empty").into());
      }
      Ok(View::sourced(text, "document"))
    }
    _ => document_markdown(source, vision),
  }
}

fn refuse_vision(vision: &Vision<'_>) -> Result<(), MessagesError> {
  if vision.page.is_some() {
    return Err(MessagesError::invalid("page applies only to a PDF or an image"));
  }
  if vision.choice == TextChoice::Vision {
    return Err(MessagesError::invalid(
      "text_source vision applies to an image or a PDF",
    ));
  }
  Ok(())
}

fn photo_markdown(source: &Source, vision: &Vision<'_>) -> Result<View, MessagesError> {
  if vision.page.is_some_and(|page| page > 1) {
    return Err(MessagesError::invalid(
      "page applies only to a PDF; this attachment is a single image",
    ));
  }
  if vision.choice == TextChoice::Saved {
    return Ok(View::hint(IMAGE_HINT));
  }
  if vision.explicit() {
    let provider = vision.require()?;
    let bytes = source.bytes(EXTRACTION_MAX_BYTES, extract::extraction_too_large)?;
    return match vision::vision_image_bytes(&bytes, provider) {
      Ok(text) => Ok(View::sourced(text, "vision")),
      Err(miss) => Err(vision::vision_failed(miss.cause.as_deref(), None).into()),
    };
  }
  if let Some(provider) = vision.automatic()
    && let Ok(bytes) = source.bytes(EXTRACTION_MAX_BYTES, extract::extraction_too_large)
  {
    match vision::vision_image_bytes(&bytes, provider) {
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

fn document_markdown(source: &Source, vision: &Vision<'_>) -> Result<View, MessagesError> {
  let bytes = source.bytes(EXTRACTION_MAX_BYTES, extract::extraction_too_large)?;
  let name = PathBuf::from(source.export_name());
  let header = &bytes[..bytes.len().min(EXTRACTION_HEADER)];
  let declared_document = source.declared_mime.as_deref().is_some_and(extract::mime_is_document);
  let format = extract::format_of(&bytes, &name);
  let pdf = format == Some(anydoc::Format::Pdf);
  if !pdf {
    refuse_vision(vision)?;
  }
  if !extract::should_extract(header, &name, declared_document) {
    return Ok(View::hint(ORIGINAL_HINT));
  }
  if pdf && vision.explicit() {
    return pdf_vision(&bytes, vision);
  }
  match extract::to_markdown(&bytes, format) {
    Ok(text) if !text.is_empty() => Ok(View::sourced(text, "document")),
    Ok(_) if !pdf => Err(extract::unreadable("empty").into()),
    Ok(_) | Err(anydoc::ConvertError::NeedsOcr { .. }) => image_only_pdf(&bytes, vision),
    Err(anydoc::ConvertError::Unsupported(_)) => Ok(View::hint(ORIGINAL_HINT)),
    Err(anydoc::ConvertError::Encrypted) => Err(extract::encrypted().into()),
    Err(other) => Err(extract::unreadable(other.code()).into()),
  }
}

fn pdf_vision(bytes: &[u8], vision: &Vision<'_>) -> Result<View, MessagesError> {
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

fn image_only_pdf(bytes: &[u8], vision: &Vision<'_>) -> Result<View, MessagesError> {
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

fn image(source: &Source, page: Option<u32>) -> Result<ToolOutput, MessagesError> {
  let mut object = payload(source, "image");
  let file = if source.kind == "pdf" {
    let page = page.unwrap_or(1);
    let bytes = source.bytes(EXTRACTION_MAX_BYTES, extract::extraction_too_large)?;
    match rendition::jpeg_pdf_page(&bytes, page) {
      rendition::PdfPage::Rendered { jpeg, page_count } => {
        object.insert("rendition".into(), "jpeg_page".into());
        object.insert("page".into(), page.into());
        object.insert("page_count".into(), page_count.into());
        jpeg_file(source, jpeg)
      }
      rendition::PdfPage::OutOfRange { page_count } => return Err(vision::page_out_of_range(page, page_count).into()),
      rendition::PdfPage::Unrendered { .. } if page == 1 => match rendition::jpeg_rendition_of_bytes(&bytes) {
        Some(jpeg) => {
          object.insert("rendition".into(), "jpeg_page".into());
          object.insert("page".into(), 1.into());
          jpeg_file(source, jpeg)
        }
        None => raw_file(source)?,
      },
      rendition::PdfPage::Unrendered { .. } => return Err(vision::page_unrendered(page).into()),
    }
  } else if source.kind == "photo" {
    if page.is_some_and(|page| page > 1) {
      return Err(MessagesError::invalid(
        "page applies only to a PDF; this attachment is a single image",
      ));
    }
    match rendition::needs_rendition(source.mime, source.size)
      .then(|| rendition::jpeg_rendition(&source.path))
      .flatten()
    {
      Some(jpeg) => {
        object.insert("rendition".into(), "jpeg".into());
        jpeg_file(source, jpeg)
      }
      None => raw_file(source)?,
    }
  } else {
    return Err(MessagesError::new(
      "attachment_not_viewable",
      "format image is for an image or a PDF; use format markdown or original",
    ));
  };
  Ok(ToolOutput {
    payload: Value::Object(object),
    file: Some(file),
  })
}

fn jpeg_file(source: &Source, jpeg: Vec<u8>) -> OutputFile {
  OutputFile {
    bytes: jpeg,
    mime_type: "image/jpeg",
    uri: source.uri(),
  }
}

fn raw_file(source: &Source) -> Result<OutputFile, MessagesError> {
  Ok(OutputFile {
    bytes: source.bytes(rendition::MAX_RESOURCE_BYTES, crate::attachment::too_large)?,
    mime_type: source.mime,
    uri: source.uri(),
  })
}

fn original(source: &Source) -> Result<ToolOutput, MessagesError> {
  let exported = export::export_file_in(
    &export::export_root(),
    export::FileOrigin::Messages,
    &source.identifier,
    &source.export_name(),
    &source.path,
  )
  .map_err(|_| {
    MessagesError::new(
      "export_failed",
      "could not write the attachment to the private export folder; nothing was changed",
    )
  })?;
  let file = if source.size <= rendition::MAX_RESOURCE_BYTES {
    Some(OutputFile {
      bytes: source.bytes(rendition::MAX_RESOURCE_BYTES, crate::attachment::too_large)?,
      mime_type: source.mime,
      uri: crate::attachment::file_uri(&exported),
    })
  } else {
    None
  };
  let mut object = payload(source, "original");
  object.insert("file_path".into(), crate::attachment::absolute_path(&exported).into());
  Ok(ToolOutput {
    payload: Value::Object(object),
    file,
  })
}
