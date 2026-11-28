//! Shapes for mail attachments: the kind word shared with message cards, the `mail_get_attachment` payload (keys as
//! `notes_get_attachment` where the meaning is the same, plus `message_identifier`), and nested messages and HTML
//! parts rendered as Markdown through the content crate.

use std::path::Path;

use abridge_mail_content::{self as content, Limits};
use abridge_mail_store::AttachmentInfo;
use serde_json::{Map, Value};

use super::ident::{self, IdKind};
use crate::attachment::extract;
use crate::attachment::paging::page_text;
use crate::attachment::sniff::{mime_from_extension, sniff_bytes};
use crate::mail::error::{MailError, MailResult};

const OCTET_STREAM: &str = "application/octet-stream";

/// Agent-facing kind: `message`, `photo`, `pdf`, `text`, `document`, `audio`, `video`, or `file`.
pub(super) fn kind(mime_type: &str, file_name: Option<&str>) -> &'static str {
  let declared = mime_type.trim().to_ascii_lowercase();
  let mime = if declared.is_empty() || declared == OCTET_STREAM {
    file_name
      .map_or(OCTET_STREAM, |name| mime_from_extension(Path::new(name)))
      .to_owned()
  } else {
    declared
  };
  let extension = file_name
    .and_then(|name| Path::new(name).extension())
    .and_then(|value| value.to_str())
    .map(str::to_ascii_lowercase);
  if mime == "message/rfc822" || extension.as_deref() == Some("eml") {
    "message"
  } else if mime.starts_with("image/") {
    "photo"
  } else if mime == "application/pdf" {
    "pdf"
  } else if mime.starts_with("audio/") {
    "audio"
  } else if mime.starts_with("video/") {
    "video"
  } else if extract::mime_is_document(&mime) {
    "document"
  } else if mime.starts_with("text/") {
    "text"
  } else if file_name.is_some_and(|name| anydoc::Format::from_path(Path::new(name)).is_some()) {
    "document"
  } else {
    "file"
  }
}

/// An attachment's cached bytes with what is known about them.
pub(super) struct Source {
  pub(super) identifier: String,
  pub(super) message_identifier: String,
  pub(super) info: AttachmentInfo,
  pub(super) bytes: Vec<u8>,
  /// File name safe to show and to export under.
  pub(super) name: String,
  /// Type from the bytes first, then the declared type, then the name.
  pub(super) mime: &'static str,
  pub(super) kind: &'static str,
}

impl Source {
  pub(super) fn new(account: &str, info: AttachmentInfo, bytes: Vec<u8>) -> Self {
    let name = safe_name(info.filename.as_deref());
    let declared = static_mime(&info.mime_type);
    let mime = sniff_bytes(&bytes)
      .filter(|sniffed| *sniffed != OCTET_STREAM)
      .unwrap_or(if declared == OCTET_STREAM {
        mime_from_extension(Path::new(&name))
      } else {
        declared
      });
    let kind = match sniff_bytes(&bytes) {
      Some(sniffed) if sniffed.starts_with("image/") => "photo",
      Some("application/pdf") => "pdf",
      _ => kind(&info.mime_type, info.filename.as_deref()),
    };
    Self {
      identifier: ident::format(IdKind::Attachment, account, info.id),
      message_identifier: ident::format(IdKind::Message, account, info.message_id),
      info,
      bytes,
      name,
      mime,
      kind,
    }
  }

  /// URI naming the attachment in MCP resource content when it has no exported file.
  pub(super) fn uri(&self) -> String {
    format!("mail-attachment:{}", self.identifier)
  }
}

/// Text a markdown read produced, with where it came from.
#[derive(Default)]
pub(super) struct View {
  pub(super) content: String,
  pub(super) text_source: Option<&'static str>,
  pub(super) page: Option<u32>,
  pub(super) page_count: Option<u32>,
  pub(super) pages_truncated: bool,
  pub(super) next_page: Option<u32>,
}

impl View {
  pub(super) fn sourced(content: String, text_source: &'static str) -> Self {
    Self {
      content,
      text_source: Some(text_source),
      ..Self::default()
    }
  }

  /// A hint for the agent when no text could be read.
  pub(super) fn hint(content: &str) -> Self {
    Self {
      content: content.to_owned(),
      ..Self::default()
    }
  }
}

/// What one delivery adds to the shared payload.
#[derive(Default)]
pub(super) struct Delivered<'a> {
  pub(super) view: Option<View>,
  pub(super) window: Option<(usize, usize)>,
  pub(super) rendition: Option<&'static str>,
  pub(super) page: Option<(u32, Option<u32>)>,
  pub(super) file_path: Option<&'a Path>,
}

pub(super) fn payload(source: &Source, format: &str, delivered: Delivered<'_>) -> Value {
  let mut object = Map::new();
  object.insert("attachment_identifier".into(), source.identifier.clone().into());
  object.insert("message_identifier".into(), source.message_identifier.clone().into());
  if let Some(name) = source.info.filename.as_deref().filter(|name| !name.is_empty()) {
    object.insert("file_name".into(), name.into());
  }
  object.insert("mime_type".into(), source.info.mime_type.clone().into());
  object.insert("file_size".into(), (source.bytes.len() as u64).into());
  object.insert("kind".into(), source.kind.into());
  if source.info.inline {
    object.insert("inline".into(), true.into());
  }
  object.insert("format".into(), format.into());
  if let Some(view) = delivered.view {
    put_view(&mut object, view, delivered.window);
  }
  if let Some(kind) = delivered.rendition {
    object.insert("rendition".into(), kind.into());
  }
  if let Some((page, count)) = delivered.page {
    object.insert("page".into(), page.into());
    if let Some(count) = count {
      object.insert("page_count".into(), count.into());
    }
  }
  if let Some(path) = delivered.file_path {
    object.insert("file_path".into(), crate::attachment::absolute_path(path).into());
  }
  Value::Object(object)
}

fn put_view(object: &mut Map<String, Value>, view: View, window: Option<(usize, usize)>) {
  let (shown, truncated, next_offset) = match window {
    Some((offset, max_characters)) => page_text(&view.content, offset, max_characters),
    None => (view.content, false, None),
  };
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

/// A forwarded or attached `message/rfc822` as a readable message: headers, the full body, its attachments by name.
pub(super) fn message_markdown(raw: &[u8]) -> MailResult<String> {
  let parsed = content::parse(raw, &Limits::default()).map_err(|error| MailError::content(&error))?;
  let headers = &parsed.headers;
  let mut lines = Vec::new();
  let addresses = |list: &[content::Address]| list.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ");
  for (label, value) in [
    ("From", addresses(&headers.from)),
    ("To", addresses(&headers.to)),
    ("Cc", addresses(&headers.cc)),
    ("Date", headers.date_utc().unwrap_or_default()),
    ("Subject", headers.subject.clone().unwrap_or_default()),
  ] {
    if !value.is_empty() {
      lines.push(format!("**{label}:** {value}"));
    }
  }
  let mut sections = vec![lines.join("\n")];
  let body = parsed.body.full_markdown();
  if !body.is_empty() {
    sections.push(body);
  }
  let files: Vec<String> = parsed
    .attachments
    .iter()
    .filter(|attachment| !attachment.inline)
    .map(|attachment| {
      format!(
        "- {} ({}, {} bytes)",
        attachment.filename, attachment.mime_type, attachment.size
      )
    })
    .collect();
  if !files.is_empty() {
    sections.push(format!("**Attachments:**\n{}", files.join("\n")));
  }
  Ok(
    sections
      .into_iter()
      .filter(|section| !section.is_empty())
      .collect::<Vec<_>>()
      .join("\n\n"),
  )
}

/// An HTML part as Markdown, through the same sanitizing converter message bodies use.
pub(super) fn html_markdown(html: &[u8]) -> MailResult<String> {
  let mut raw = b"MIME-Version: 1.0\r\nContent-Type: text/html; charset=utf-8\r\n\r\n".to_vec();
  raw.extend_from_slice(html);
  let parsed = content::parse(&raw, &Limits::default()).map_err(|error| MailError::content(&error))?;
  Ok(parsed.body.full_markdown())
}

/// One path component for the export: the attachment's name with separators replaced, or `attachment`.
fn safe_name(name: Option<&str>) -> String {
  let cleaned: String = name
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
  if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
    "attachment".to_owned()
  } else {
    cleaned
  }
}

/// A declared MIME type as a static string; types not listed become `application/octet-stream`.
fn static_mime(declared: &str) -> &'static str {
  const KNOWN: [&str; 30] = [
    "text/plain",
    "text/html",
    "text/csv",
    "text/calendar",
    "text/rtf",
    "text/markdown",
    "message/rfc822",
    "application/pdf",
    "application/rtf",
    "application/json",
    "application/zip",
    "application/msword",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    "application/vnd.ms-excel",
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    "application/vnd.ms-powerpoint",
    "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    "application/vnd.oasis.opendocument.text",
    "application/vnd.oasis.opendocument.spreadsheet",
    "application/vnd.oasis.opendocument.presentation",
    "application/epub+zip",
    "image/jpeg",
    "image/png",
    "image/gif",
    "image/webp",
    "image/heic",
    "image/tiff",
    "audio/mpeg",
    "audio/mp4",
    "video/mp4",
  ];
  let declared = declared.trim().to_ascii_lowercase();
  KNOWN
    .into_iter()
    .find(|known| *known == declared)
    .unwrap_or(OCTET_STREAM)
}
