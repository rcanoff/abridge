//! Full message parsing over `mail-parser`: headers, part tree, body, attachments.

use std::borrow::Cow;
use std::collections::HashMap;

use mail_parser::{Address as ParsedAddress, HeaderValue, Message, MessageParser, MessagePart, MimeHeaders, PartType};

use crate::address::Address;
use crate::body::{Body, build_body};
use crate::calendar::CalendarInvite;
use crate::datetime::format_rfc3339;
use crate::error::{ContentError, Warning, push_warning};
use crate::limits::Limits;
use crate::parts::{PartNode, TextKind, decode_charset, plan_parts};
use crate::text::clean_header_text;

/// Mailing list headers useful to agents.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ListHeaders {
  /// `List-Id` identifier (the part inside angle brackets).
  pub id: Option<String>,
  /// `List-Unsubscribe` URLs (`mailto:` and `https:`).
  pub unsubscribe: Vec<String>,
  /// `List-Unsubscribe-Post` (RFC 8058 one-click), usually `List-Unsubscribe=One-Click`.
  pub unsubscribe_post: Option<String>,
  /// `List-Post` URLs.
  pub post: Vec<String>,
  /// `List-Archive` URLs.
  pub archive: Vec<String>,
  /// `List-Help` URLs.
  pub help: Vec<String>,
}

/// Message headers, decoded and cleaned.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Headers {
  /// `Message-ID` without angle brackets.
  pub message_id: Option<String>,
  /// `In-Reply-To` ids without angle brackets.
  pub in_reply_to: Vec<String>,
  /// `References` ids without angle brackets, oldest first.
  pub references: Vec<String>,
  /// Decoded subject.
  pub subject: Option<String>,
  /// `Date` as seconds since the Unix epoch.
  pub date: Option<i64>,
  /// `From`.
  pub from: Vec<Address>,
  /// `Sender`, when it differs from `From`.
  pub sender: Option<Address>,
  /// `To`.
  pub to: Vec<Address>,
  /// `Cc`.
  pub cc: Vec<Address>,
  /// `Bcc` (only present on sent mail and drafts).
  pub bcc: Vec<Address>,
  /// `Reply-To`.
  pub reply_to: Vec<Address>,
  /// Mailing list headers.
  pub list: ListHeaders,
  /// `Auto-Submitted` (`auto-replied`, `auto-generated`): set on vacation replies and bounces.
  pub auto_submitted: Option<String>,
}

impl Headers {
  /// The date as RFC 3339 in UTC, such as `2026-11-20T15:00:00Z`.
  pub fn date_utc(&self) -> Option<String> {
    self.date.map(format_rfc3339)
  }
}

/// A part that is not body text, with its decoded bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
  /// IMAP section path.
  pub part_path: String,
  /// File name; generated from the type and path when the part has none.
  pub filename: String,
  /// Lowercase `type/subtype`.
  pub mime_type: String,
  /// Decoded size in bytes.
  pub size: u64,
  /// `Content-ID` without angle brackets; body Markdown refers to inline images as `attachment:<content_id>`.
  pub content_id: Option<String>,
  /// Displayed inline in the message rather than attached.
  pub inline: bool,
  /// Decoded bytes. For `message/rfc822` parts, the nested message's raw bytes (pass them to [`parse`]).
  pub bytes: Vec<u8>,
}

/// A fully parsed message.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParsedMessage {
  /// Headers.
  pub headers: Headers,
  /// Body as Markdown.
  pub body: Body,
  /// Summarized calendar invite.
  pub calendar: Option<CalendarInvite>,
  /// Attachments, inline images and nested messages.
  pub attachments: Vec<Attachment>,
  /// Short plain-text preview.
  pub snippet: String,
  /// Anything cut, skipped or decoded approximately.
  pub warnings: Vec<Warning>,
  /// The original HTML body, unsanitized: only for [`crate::export_html`], never for display.
  pub html_source: Option<String>,
  /// The original plain text body.
  pub plain_source: Option<String>,
}

fn check_size(raw: &[u8], limits: &Limits) -> Result<(), ContentError> {
  if raw.len() > limits.max_message_bytes {
    return Err(ContentError::MessageTooLarge {
      size: raw.len(),
      max: limits.max_message_bytes,
    });
  }
  Ok(())
}

/// Parses only the header section (for example `BODY.PEEK[HEADER]` bytes).
pub fn parse_headers(raw: &[u8], limits: &Limits) -> Result<(Headers, Vec<Warning>), ContentError> {
  check_size(raw, limits)?;
  let message = MessageParser::default()
    .parse_headers(raw)
    .ok_or(ContentError::NotAMessage)?;
  if message.parts.first().is_none_or(|root| root.headers.is_empty()) {
    return Err(ContentError::NotAMessage);
  }
  let mut warnings = Vec::new();
  let headers = extract_headers(&message, limits, &mut warnings);
  Ok((headers, warnings))
}

/// Parses a complete RFC 5322 message into headers, Markdown body and attachments.
pub fn parse(raw: &[u8], limits: &Limits) -> Result<ParsedMessage, ContentError> {
  check_size(raw, limits)?;
  let message = MessageParser::default().parse(raw).ok_or(ContentError::NotAMessage)?;
  if message.parts.first().is_none_or(|root| root.headers.is_empty()) {
    return Err(ContentError::NotAMessage);
  }
  let mut warnings = Vec::new();
  let headers = extract_headers(&message, limits, &mut warnings);

  let mut builder = TreeBuilder {
    message: &message,
    limits,
    contents: HashMap::new(),
    warnings: Vec::new(),
    visited: 0,
  };
  let root = builder.build(0, String::new(), 0);
  let mut contents = builder.contents;
  warnings.append(&mut builder.warnings);

  let plan = plan_parts(&root, limits);
  let mut texts: HashMap<String, String> = HashMap::new();
  let mut html_source = None;
  let mut plain_source = None;
  for part in plan.text_parts() {
    let Some(content) = contents.get(&part.part_path) else {
      continue;
    };
    let text = content.text(part.charset.as_deref(), &mut warnings);
    match part.kind {
      TextKind::Html if html_source.is_none() => html_source = Some(text.clone()),
      TextKind::Plain if plain_source.is_none() && plan.calendar.as_ref() != Some(part) => {
        plain_source = Some(text.clone());
      }
      _ => {}
    }
    texts.insert(part.part_path.clone(), text);
  }
  let outcome = build_body(&plan, &texts, headers.subject.as_deref(), limits);
  for warning in outcome.warnings {
    push_warning(&mut warnings, warning);
  }
  let attachments = plan
    .attachments
    .iter()
    .map(|info| {
      let bytes = contents
        .remove(&info.part_path)
        .map(Content::into_bytes)
        .unwrap_or_default();
      Attachment {
        part_path: info.part_path.clone(),
        filename: info.filename.clone(),
        mime_type: info.mime_type.clone(),
        size: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
        content_id: info.content_id.clone(),
        inline: info.inline,
        bytes,
      }
    })
    .collect();
  Ok(ParsedMessage {
    headers,
    body: outcome.body,
    calendar: outcome.calendar,
    attachments,
    snippet: outcome.snippet,
    warnings,
    html_source,
    plain_source,
  })
}

enum Content<'x> {
  Text(Cow<'x, str>),
  Bytes(Cow<'x, [u8]>),
}

impl Content<'_> {
  fn text(&self, charset: Option<&str>, warnings: &mut Vec<Warning>) -> String {
    match self {
      Self::Text(text) => text.to_string(),
      Self::Bytes(bytes) => decode_charset(bytes, charset, warnings).into_owned(),
    }
  }

  fn into_bytes(self) -> Vec<u8> {
    match self {
      Self::Text(text) => text.into_owned().into_bytes(),
      Self::Bytes(bytes) => bytes.into_owned(),
    }
  }
}

struct TreeBuilder<'m, 'x> {
  message: &'m Message<'x>,
  limits: &'m Limits,
  contents: HashMap<String, Content<'m>>,
  warnings: Vec<Warning>,
  visited: usize,
}

fn child_path(parent: &str, index: usize) -> String {
  if parent.is_empty() {
    (index + 1).to_string()
  } else {
    format!("{parent}.{}", index + 1)
  }
}

fn strip_angles(value: &str) -> String {
  value
    .trim()
    .trim_start_matches('<')
    .trim_end_matches('>')
    .trim()
    .to_string()
}

impl<'m> TreeBuilder<'m, '_> {
  /// Builds the node for part `id`; `path` is its IMAP path ("" for a multipart root).
  fn build(&mut self, id: u32, path: String, depth: usize) -> PartNode {
    self.visited += 1;
    let message = self.message;
    let Some(part) = message.parts.get(usize::try_from(id).unwrap_or(usize::MAX)) else {
      return PartNode::default();
    };
    let mut node = describe(part);
    let is_root_leaf = path.is_empty() && !matches!(part.body, PartType::Multipart(_));
    node.part_path = if is_root_leaf { "1".to_string() } else { path };
    if part.is_encoding_problem {
      push_warning(
        &mut self.warnings,
        Warning::EncodingProblem {
          part_path: node.part_path.clone(),
        },
      );
    }
    match &part.body {
      PartType::Multipart(children) => {
        if depth >= self.limits.max_mime_depth {
          push_warning(&mut self.warnings, Warning::MimeDepthLimit);
          return node;
        }
        for (index, child) in children.iter().enumerate() {
          if self.visited >= self.limits.max_parts {
            push_warning(&mut self.warnings, Warning::PartLimit);
            break;
          }
          let child_node = self.build(*child, child_path(&node.part_path, index), depth + 1);
          node.children.push(child_node);
        }
      }
      PartType::Text(text) | PartType::Html(text) => {
        node.size = u64::try_from(text.len()).unwrap_or(u64::MAX);
        self
          .contents
          .insert(node.part_path.clone(), Content::Text(Cow::Borrowed(text.as_ref())));
      }
      PartType::Binary(bytes) | PartType::InlineBinary(bytes) => {
        node.size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        self
          .contents
          .insert(node.part_path.clone(), Content::Bytes(Cow::Borrowed(bytes.as_ref())));
      }
      PartType::Message(nested) => {
        if node.mime_type.is_empty() || !node.mime_type.starts_with("message/") {
          node.mime_type = "message/rfc822".to_string();
        }
        let bytes = nested_message_bytes(message, part, nested);
        node.size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        self.contents.insert(node.part_path.clone(), Content::Bytes(bytes));
      }
    }
    node
  }
}

/// Raw bytes of a nested message: the part body as written when it was not transfer-encoded, otherwise the
/// decoded bytes `mail-parser` parsed.
fn nested_message_bytes<'m>(outer: &'m Message<'_>, part: &MessagePart<'_>, nested: &'m Message<'_>) -> Cow<'m, [u8]> {
  if part.encoding == mail_parser::Encoding::None {
    let start = usize::try_from(part.offset_body).unwrap_or(usize::MAX);
    let end = usize::try_from(part.offset_end).unwrap_or(usize::MAX);
    if let Some(slice) = outer.raw_message.get(start..end) {
      return Cow::Borrowed(slice);
    }
  }
  Cow::Borrowed(nested.raw_message.as_ref())
}

fn describe(part: &MessagePart<'_>) -> PartNode {
  let content_type = part.content_type();
  let mime_type = content_type.map_or_else(
    || "text/plain".to_string(),
    |ct| {
      let subtype = ct.subtype().unwrap_or(if ct.ctype().eq_ignore_ascii_case("text") {
        "plain"
      } else {
        "octet-stream"
      });
      format!("{}/{}", ct.ctype(), subtype).to_ascii_lowercase()
    },
  );
  let param = |name: &str| content_type.and_then(|ct| ct.attribute(name)).map(str::to_string);
  PartNode {
    part_path: String::new(),
    flowed: param("format").is_some_and(|format| format.eq_ignore_ascii_case("flowed")),
    delsp: param("delsp").is_some_and(|delsp| delsp.eq_ignore_ascii_case("yes")),
    charset: param("charset"),
    start: param("start").map(|start| strip_angles(&start)),
    transfer_encoding: part
      .content_transfer_encoding()
      .map(|encoding| encoding.trim().to_ascii_lowercase()),
    disposition: part
      .content_disposition()
      .map(|disposition| disposition.ctype().to_ascii_lowercase()),
    filename: part.attachment_name().map(str::to_string),
    content_id: part.content_id().map(strip_angles).filter(|cid| !cid.is_empty()),
    mime_type,
    size: 0,
    children: Vec::new(),
  }
}

fn addresses(value: Option<&ParsedAddress<'_>>, limits: &Limits, warnings: &mut Vec<Warning>) -> Vec<Address> {
  let Some(value) = value else {
    return Vec::new();
  };
  let mut out = Vec::new();
  let mut push = |addr: &mail_parser::Addr<'_>| {
    let Some(address) = addr
      .address
      .as_deref()
      .map(|address| clean_header_text(address, 254))
      .filter(|a| !a.is_empty())
    else {
      return;
    };
    if out.len() >= limits.max_addresses {
      push_warning(warnings, Warning::AddressLimit);
      return;
    }
    let name = addr
      .name
      .as_deref()
      .map(|name| clean_header_text(name, limits.max_header_chars));
    let name = name.filter(|name| !name.is_empty() && !name.eq_ignore_ascii_case(&address));
    out.push(Address { name, address });
  };
  match value {
    ParsedAddress::List(list) => list.iter().for_each(&mut push),
    ParsedAddress::Group(groups) => groups
      .iter()
      .flat_map(|group| group.addresses.iter())
      .for_each(&mut push),
  }
  out
}

fn is_valid_id(id: &str) -> bool {
  !id.is_empty()
    && id.len() <= 998
    && !id
      .chars()
      .any(|c| c.is_whitespace() || c.is_control() || c == '<' || c == '>')
}

fn ids(value: &HeaderValue<'_>, max: usize) -> Vec<String> {
  let list: Vec<String> = match value {
    HeaderValue::Text(text) => vec![text.to_string()],
    HeaderValue::TextList(list) => list.iter().map(ToString::to_string).collect(),
    _ => Vec::new(),
  };
  let mut out: Vec<String> = Vec::new();
  for id in list
    .into_iter()
    .map(|id| strip_angles(&id))
    .filter(|id| is_valid_id(id))
  {
    if !out.contains(&id) {
      out.push(id);
    }
  }
  crate::thread::bound_references(out, max)
}

/// URLs inside angle brackets, as in `List-Unsubscribe: <mailto:...>, <https://...>`.
fn bracketed_urls(raw: Option<&str>) -> Vec<String> {
  let Some(raw) = raw else {
    return Vec::new();
  };
  raw
    .split('<')
    .skip(1)
    .filter_map(|piece| piece.split_once('>').map(|(url, _)| url))
    .map(|url| {
      url
        .chars()
        .filter(|c| !c.is_whitespace() && !c.is_control())
        .collect::<String>()
    })
    .filter(|url| !url.is_empty() && url.len() <= 2048)
    .take(10)
    .collect()
}

fn extract_headers(message: &Message<'_>, limits: &Limits, warnings: &mut Vec<Warning>) -> Headers {
  let max = limits.max_header_chars;
  let raw_text = |name: &str| {
    message
      .header_raw(name)
      .map(|value| clean_header_text(value, max))
      .filter(|v| !v.is_empty())
  };
  let from = addresses(message.from(), limits, warnings);
  let sender = addresses(message.sender(), limits, warnings)
    .into_iter()
    .next()
    .filter(|sender| !from.iter().any(|from| from.is(&sender.address)));
  let list_id = raw_text("List-Id").map(|value| match value.rsplit_once('<') {
    Some((_, inner)) => inner.trim_end_matches('>').trim().to_string(),
    None => value,
  });
  Headers {
    message_id: message.message_id().map(strip_angles).filter(|id| is_valid_id(id)),
    in_reply_to: ids(message.in_reply_to(), limits.max_references),
    references: ids(message.references(), limits.max_references),
    subject: message
      .subject()
      .map(|subject| clean_header_text(subject, max))
      .filter(|s| !s.is_empty()),
    date: message
      .date()
      .filter(|date| date.is_valid())
      .map(mail_parser::DateTime::to_timestamp),
    from,
    sender,
    to: addresses(message.to(), limits, warnings),
    cc: addresses(message.cc(), limits, warnings),
    bcc: addresses(message.bcc(), limits, warnings),
    reply_to: addresses(message.reply_to(), limits, warnings),
    list: ListHeaders {
      id: list_id,
      unsubscribe: bracketed_urls(message.header_raw("List-Unsubscribe")),
      unsubscribe_post: raw_text("List-Unsubscribe-Post"),
      post: bracketed_urls(message.header_raw("List-Post")),
      archive: bracketed_urls(message.header_raw("List-Archive")),
      help: bracketed_urls(message.header_raw("List-Help")),
    },
    auto_submitted: raw_text("Auto-Submitted").map(|value| value.to_ascii_lowercase()),
  }
}
