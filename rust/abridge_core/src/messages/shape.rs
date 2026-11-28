//! Agent-facing shapes: the chat summary and the message, shared by every messages tool. Null, false, and empty
//! values are omitted.

use serde_json::{Map, Value};
use std::path::Path;

use super::contacts::Names;
use super::rows::{AttachmentRow, MessageRow, Reaction};
use super::store::format_apple_date;
use crate::attachment::extract;
use crate::attachment::sniff::mime_from_extension;

/// Characters of a chat's last message shown in its summary.
const SNIPPET_CHARS: usize = 200;

/// `chat.style` of a group chat; 45 is a direct chat.
const GROUP_STYLE: i64 = 43;

/// `handle` plus the contact `name` when one matches.
pub(crate) fn person(handle: &str, names: &Names) -> Value {
  let mut object = Map::new();
  object.insert("handle".into(), handle.into());
  if let Some(name) = names.name(handle) {
    object.insert("name".into(), name.into());
  }
  Value::Object(object)
}

/// `imessage`, `sms`, `rcs`, or the store's word in lowercase.
pub(crate) fn service_word(service: &str) -> String {
  service.trim().to_lowercase()
}

#[derive(Debug, Clone)]
pub(crate) struct ChatInfo {
  pub rowid: i64,
  pub guid: String,
  pub display_name: Option<String>,
  pub style: i64,
  pub service: Option<String>,
  pub participants: Vec<String>,
}

impl ChatInfo {
  pub(crate) fn kind(&self) -> &'static str {
    if self.style == GROUP_STYLE || self.participants.len() > 1 {
      "group"
    } else {
      "direct"
    }
  }

  /// The group's name, or for a direct chat the other person's contact name.
  pub(crate) fn name<'a>(&'a self, names: &'a Names) -> Option<&'a str> {
    if let Some(name) = self.display_name.as_deref() {
      return Some(name);
    }
    if self.kind() == "direct" {
      return self.participants.first().and_then(|handle| names.name(handle));
    }
    None
  }

  /// `chat_identifier`, `name`, and `kind`: the chat context a search hit carries.
  pub(crate) fn context(&self, names: &Names) -> Value {
    let mut object = Map::new();
    object.insert("chat_identifier".into(), self.guid.clone().into());
    if let Some(name) = self.name(names) {
      object.insert("name".into(), name.into());
    }
    object.insert("kind".into(), self.kind().into());
    Value::Object(object)
  }
}

/// `chat_identifier`, `name`, `kind`, `service`, and `participants`: the chat a message list belongs to.
pub(crate) fn chat_header(chat: &ChatInfo, names: &Names) -> Value {
  let Value::Object(mut object) = chat.context(names) else {
    return Value::Null;
  };
  if let Some(service) = chat.service.as_deref() {
    object.insert("service".into(), service_word(service).into());
  }
  let participants: Vec<Value> = chat.participants.iter().map(|handle| person(handle, names)).collect();
  if !participants.is_empty() {
    object.insert("participants".into(), participants.into());
  }
  Value::Object(object)
}

/// A chat a merged read covers: `chat_identifier`, `service`, and the `handle` it talks to.
pub(crate) fn chat_brief(chat: &ChatInfo) -> Value {
  let mut object = Map::new();
  object.insert("chat_identifier".into(), chat.guid.clone().into());
  if let Some(service) = chat.service.as_deref() {
    object.insert("service".into(), service_word(service).into());
  }
  if let Some(handle) = chat.participants.first() {
    object.insert("handle".into(), handle.clone().into());
  }
  Value::Object(object)
}

/// A `chat_name_ambiguous` candidate: the chat header plus `last_message_date`.
pub(crate) fn chat_candidate(chat: &ChatInfo, last_date: i64, names: &Names) -> Value {
  let mut value = chat_header(chat, names);
  if let Some(date) = format_apple_date(last_date) {
    value["last_message_date"] = date.into();
  }
  value
}

pub(crate) fn chat_summary(chat: &ChatInfo, unread: i64, last: Option<(&MessageRow, usize)>, names: &Names) -> Value {
  let Value::Object(mut object) = chat.context(names) else {
    return Value::Null;
  };
  if let Some(service) = chat.service.as_deref() {
    object.insert("service".into(), service_word(service).into());
  }
  let participants: Vec<Value> = chat.participants.iter().map(|handle| person(handle, names)).collect();
  if !participants.is_empty() {
    object.insert("participants".into(), participants.into());
  }
  if unread > 0 {
    object.insert("unread_count".into(), unread.into());
  }
  if let Some((row, attachment_count)) = last {
    object.insert("last_message".into(), last_message(row, attachment_count, names));
  }
  Value::Object(object)
}

fn last_message(row: &MessageRow, attachment_count: usize, names: &Names) -> Value {
  let mut object = Map::new();
  if let Some(date) = format_apple_date(row.date) {
    object.insert("date".into(), date.into());
  }
  if row.unsent() {
    object.insert("unsent".into(), true.into());
  } else if !row.text.is_empty() {
    object.insert("text".into(), snippet(&row.text).into());
  }
  if let Some(event) = event(row, names) {
    object.insert("event".into(), event);
  }
  if attachment_count > 0 {
    object.insert("attachment_count".into(), attachment_count.into());
  }
  put_author(&mut object, row, names);
  Value::Object(object)
}

fn snippet(text: &str) -> String {
  let mut chars = text.chars();
  let head: String = chars.by_ref().take(SNIPPET_CHARS).collect();
  if chars.next().is_some() {
    format!("{}…", head.trim_end())
  } else {
    head
  }
}

fn put_author(object: &mut Map<String, Value>, row: &MessageRow, names: &Names) {
  if row.from_me {
    object.insert("from_me".into(), true.into());
  } else if let Some(handle) = row.handle.as_deref() {
    object.insert("sender".into(), person(handle, names));
  }
}

/// The message shape. `attachments` and `reactions` belong to this row.
pub(crate) fn message(
  row: &MessageRow,
  attachments: &[AttachmentRow],
  reactions: &[Reaction],
  names: &Names,
) -> Map<String, Value> {
  let mut object = Map::new();
  object.insert("message_identifier".into(), row.guid.clone().into());
  if let Some(date) = format_apple_date(row.date) {
    object.insert("date".into(), date.into());
  }
  put_author(&mut object, row, names);
  if let Some(event) = event(row, names) {
    object.insert("event".into(), event);
    return object;
  }
  if row.unsent() {
    object.insert("unsent".into(), true.into());
  } else if !row.text.is_empty() {
    object.insert("text".into(), row.text.clone().into());
  }
  let files: Vec<Value> = attachments.iter().map(attachment_card).collect();
  if !files.is_empty() && !row.unsent() {
    object.insert("attachments".into(), files.into());
  }
  let reactions: Vec<Value> = reactions
    .iter()
    .map(|reaction| reaction_json(reaction, names))
    .collect();
  if !reactions.is_empty() {
    object.insert("reactions".into(), reactions.into());
  }
  if let Some(originator) = row.thread_originator.as_deref() {
    object.insert("reply_to".into(), originator.into());
  }
  if row.date_edited != 0 && !row.unsent() {
    object.insert("edited".into(), true.into());
  }
  if let Some(service) = row.service.as_deref() {
    object.insert("service".into(), service_word(service).into());
  }
  if row.from_me {
    object.insert("status".into(), status(row).into());
  }
  object
}

/// Outgoing delivery: `failed` (an error code), `read`, `delivered`, `sent`, or `sending` while Messages has not
/// marked it yet.
pub(crate) fn status(row: &MessageRow) -> &'static str {
  if row.error != 0 {
    "failed"
  } else if row.date_read != 0 {
    "read"
  } else if row.is_delivered || row.date_delivered != 0 {
    "delivered"
  } else if row.is_sent {
    "sent"
  } else {
    "sending"
  }
}

/// A group event: `renamed` (with `name`), `added` / `removed` (with `participant`), `left`, `photo_changed`, or
/// `photo_removed`.
fn event(row: &MessageRow, names: &Names) -> Option<Value> {
  let kind = match (row.item_type, row.group_action_type) {
    (1, 0) => "added",
    (1, 1) => "removed",
    (2, _) => "renamed",
    (3, 0) => "left",
    (3, 1) => "photo_changed",
    (3, 2) => "photo_removed",
    _ => return None,
  };
  let mut object = Map::new();
  object.insert("kind".into(), kind.into());
  if kind == "renamed"
    && let Some(title) = row.group_title.as_deref()
  {
    object.insert("name".into(), title.into());
  }
  if row.item_type == 1
    && let Some(handle) = row.other_handle.as_deref()
  {
    object.insert("participant".into(), person(handle, names));
  }
  Some(Value::Object(object))
}

fn reaction_json(reaction: &Reaction, names: &Names) -> Value {
  let mut object = Map::new();
  object.insert("kind".into(), reaction.kind.into());
  if let Some(emoji) = reaction.emoji.as_deref() {
    object.insert("emoji".into(), emoji.into());
  }
  if reaction.from_me {
    object.insert("from_me".into(), true.into());
  } else if let Some(handle) = reaction.handle.as_deref() {
    object.insert("sender".into(), person(handle, names));
  }
  Value::Object(object)
}

fn attachment_card(row: &AttachmentRow) -> Value {
  let mut object = Map::new();
  object.insert("attachment_identifier".into(), row.guid.clone().into());
  if let Some(title) = row.title.as_deref() {
    object.insert("title".into(), title.into());
  }
  object.insert("kind".into(), row.kind.into());
  if let Some(mime) = row.mime_type.as_deref() {
    object.insert("mime_type".into(), mime.into());
  }
  if let Some(size) = row.size {
    object.insert("size".into(), size.into());
  }
  if !row.available {
    object.insert("file_unavailable".into(), true.into());
  }
  Value::Object(object)
}

/// `photo`, `pdf`, `audio`, `video`, `document`, `text`, or `file`, from the declared type, the UTI, then the name.
pub(crate) fn attachment_kind(mime: Option<&str>, uti: Option<&str>, name: Option<&str>) -> &'static str {
  let declared = mime.map(|mime| mime.trim().to_ascii_lowercase()).unwrap_or_default();
  let mime = if declared.is_empty() || declared == "application/octet-stream" {
    name
      .map_or("application/octet-stream", |name| mime_from_extension(Path::new(name)))
      .to_owned()
  } else {
    declared
  };
  let uti = uti.unwrap_or_default();
  if mime.starts_with("image/") || uti == "public.heic" || uti == "public.jpeg" || uti == "public.png" {
    "photo"
  } else if mime == "application/pdf" || uti == "com.adobe.pdf" {
    "pdf"
  } else if mime.starts_with("audio/") || uti == "com.apple.coreaudio-format" {
    "audio"
  } else if mime.starts_with("video/") || uti == "com.apple.quicktime-movie" {
    "video"
  } else if extract::mime_is_document(&mime) {
    "document"
  } else if mime.starts_with("text/") {
    "text"
  } else if name.is_some_and(|name| anydoc::Format::from_path(Path::new(name)).is_some()) {
    "document"
  } else {
    "file"
  }
}

#[cfg(test)]
mod tests {
  use super::{attachment_kind, snippet};

  #[test]
  fn names_attachment_kinds() {
    assert_eq!(
      attachment_kind(Some("image/heic"), None, Some("IMG_0001.HEIC")),
      "photo"
    );
    assert_eq!(
      attachment_kind(None, Some("com.apple.coreaudio-format"), Some("Audio Message.caf")),
      "audio"
    );
    assert_eq!(attachment_kind(Some("video/quicktime"), None, None), "video");
    assert_eq!(attachment_kind(None, None, Some("plan.pdf")), "pdf");
    assert_eq!(attachment_kind(Some("application/zip"), None, Some("a.zip")), "file");
  }

  #[test]
  fn cuts_long_snippets() {
    assert_eq!(snippet("short"), "short");
    let long = "a".repeat(250);
    assert_eq!(snippet(&long).chars().count(), 201);
  }
}
