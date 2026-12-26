//! Outgoing mail: Markdown to `multipart/alternative` MIME, replies, forwards, attachments, recipients.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};

use mail_builder::MessageBuilder;
use mail_builder::headers::address::Address as BuilderAddress;
use mail_builder::headers::date::Date;
use mail_builder::headers::message_id::MessageId;
use mail_builder::mime::{BodyPart, MimePart};

use crate::address::{Address, is_host_name};
use crate::datetime::format_human;
use crate::error::{AddressError, ComposeError};
use crate::message::{Headers, ParsedMessage};
use crate::render::{escape_html, html_document, markdown_to_html_fragment, quote_style};
use crate::text::{error_echo, is_header_breaking};
use crate::thread::{bound_references, forward_subject, reply_subject};
use crate::{Limits, parts::clean_filename};

/// A file to attach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutgoingAttachment {
  /// File name shown to recipients; directory components are removed.
  pub filename: String,
  /// `type/subtype`; empty means `application/octet-stream`.
  pub mime_type: String,
  /// File contents.
  pub bytes: Vec<u8>,
}

/// The message being answered.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReplyContext {
  /// Its `Message-ID`, without angle brackets.
  pub message_id: Option<String>,
  /// Its `References`.
  pub references: Vec<String>,
  /// Its `In-Reply-To`, used for `References` when it has none.
  pub in_reply_to: Vec<String>,
  /// Its sender, for the attribution line.
  pub from: Option<Address>,
  /// Its date, for the attribution line.
  pub date: Option<i64>,
  /// Its text as Markdown, quoted below the reply.
  pub body_markdown: String,
}

impl ReplyContext {
  /// Reply context from a parsed message, quoting its full text (body, signature, quoted history).
  pub fn from_message(message: &ParsedMessage) -> Self {
    Self {
      message_id: message.headers.message_id.clone(),
      references: message.headers.references.clone(),
      in_reply_to: message.headers.in_reply_to.clone(),
      from: message.headers.from.first().cloned(),
      date: message.headers.date,
      body_markdown: message.body.full_markdown(),
    }
  }
}

/// The message being forwarded.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ForwardContext {
  /// Its `From`.
  pub from: Vec<Address>,
  /// Its `To`.
  pub to: Vec<Address>,
  /// Its `Cc`.
  pub cc: Vec<Address>,
  /// Its date.
  pub date: Option<i64>,
  /// Its subject.
  pub subject: Option<String>,
  /// Its text as Markdown, included below the forwarded header block.
  pub body_markdown: String,
  /// Its attachments to send along; empty to forward the text only.
  pub attachments: Vec<OutgoingAttachment>,
}

impl ForwardContext {
  /// Forward context from a parsed message; `include_attachments` carries its non-inline attachments along.
  pub fn from_message(message: &ParsedMessage, include_attachments: bool) -> Self {
    let attachments = if include_attachments {
      message
        .attachments
        .iter()
        .filter(|attachment| !attachment.inline)
        .map(|attachment| OutgoingAttachment {
          filename: attachment.filename.clone(),
          mime_type: attachment.mime_type.clone(),
          bytes: attachment.bytes.clone(),
        })
        .collect()
    } else {
      Vec::new()
    };
    Self {
      from: message.headers.from.clone(),
      to: message.headers.to.clone(),
      cc: message.headers.cc.clone(),
      date: message.headers.date,
      subject: message.headers.subject.clone(),
      body_markdown: message.body.full_markdown(),
      attachments,
    }
  }
}

/// What the composed bytes are for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Purpose {
  /// Sent at once: needs a recipient, and the `Bcc` header is left out (Bcc goes in the envelope only).
  #[default]
  Send,
  /// Saved to Drafts: recipients optional, and the `Bcc` header is kept so the draft remembers it. Send it with
  /// [`prepare_draft_for_sending`], which removes `Bcc` again.
  Draft,
}

/// A message to compose.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Outgoing {
  /// Sender.
  pub from: Address,
  /// To.
  pub to: Vec<Address>,
  /// Cc.
  pub cc: Vec<Address>,
  /// Bcc.
  pub bcc: Vec<Address>,
  /// Subject. For a reply or forward pass the original subject: `Re:`/`Fwd:` is added once.
  pub subject: String,
  /// Body as Markdown.
  pub body_markdown: String,
  /// Set to answer a message.
  pub reply: Option<ReplyContext>,
  /// Set to forward a message.
  pub forward: Option<ForwardContext>,
  /// Files to attach.
  pub attachments: Vec<OutgoingAttachment>,
  /// `Date` as seconds since the Unix epoch.
  pub date: i64,
  /// Domain for the generated `Message-ID`, normally the sender's domain.
  pub message_id_domain: String,
  /// Send or draft.
  pub purpose: Purpose,
}

/// A composed message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Composed {
  /// RFC 5322 message bytes, CRLF line endings.
  pub bytes: Vec<u8>,
  /// Generated `Message-ID`, without angle brackets.
  pub message_id: String,
  /// The final subject.
  pub subject: String,
  /// Envelope recipients: every distinct To, Cc and Bcc address.
  pub recipients: Vec<String>,
}

/// To and Cc for a reply.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReplyRecipients {
  /// To.
  pub to: Vec<Address>,
  /// Cc.
  pub cc: Vec<Address>,
}

/// Recipients for a reply, as mail clients choose them: `Reply-To` (else `From`); with `reply_all`, also the
/// other `To` recipients and `Cc`. The user's own addresses are removed unless nobody else is left. Replying to
/// one's own sent message goes to its original recipients.
pub fn reply_recipients(original: &Headers, own_addresses: &[String], reply_all: bool) -> ReplyRecipients {
  let is_own = |address: &Address| own_addresses.iter().any(|own| address.is(own));
  let from_self = original.from.iter().any(is_own);
  let primary: Vec<Address> = if from_self {
    original.to.clone()
  } else if !original.reply_to.is_empty() {
    original.reply_to.clone()
  } else {
    original.from.clone()
  };
  let mut to: Vec<Address> = Vec::new();
  let mut cc: Vec<Address> = Vec::new();
  let mut seen: Vec<String> = Vec::new();
  let mut add = |list: &mut Vec<Address>, address: &Address| {
    let key = address.address.to_ascii_lowercase();
    if !seen.contains(&key) {
      seen.push(key);
      list.push(address.clone());
    }
  };
  for address in &primary {
    add(&mut to, address);
  }
  if reply_all {
    if !from_self {
      for address in &original.to {
        add(&mut to, address);
      }
    }
    for address in &original.cc {
      add(&mut cc, address);
    }
  }
  let own_fallback = to
    .iter()
    .chain(cc.iter())
    .chain(original.from.iter())
    .find(|address| is_own(address))
    .cloned();
  to.retain(|address| !is_own(address));
  cc.retain(|address| !is_own(address));
  if to.is_empty() && !cc.is_empty() {
    to = std::mem::take(&mut cc);
  }
  if to.is_empty()
    && let Some(own) = own_fallback
  {
    to.push(own);
  }
  ReplyRecipients { to, cc }
}

fn check_header(field: &'static str, value: &str, limits: &Limits) -> Result<(), ComposeError> {
  if value.chars().any(is_header_breaking) {
    return Err(ComposeError::HeaderInjection { field });
  }
  let chars = value.chars().count();
  if chars > limits.max_header_chars {
    return Err(ComposeError::HeaderTooLong {
      field,
      chars,
      max: limits.max_header_chars,
    });
  }
  Ok(())
}

fn check_address(field: &'static str, address: &Address) -> Result<(), ComposeError> {
  match address.validate() {
    Ok(()) => Ok(()),
    Err(AddressError::ControlCharacter) => Err(ComposeError::HeaderInjection { field }),
    Err(reason) => Err(ComposeError::InvalidAddress {
      field,
      value: error_echo(&address.to_string()),
      reason,
    }),
  }
}

fn check_message_id(field: &'static str, id: &str) -> Result<(), ComposeError> {
  let valid = !id.is_empty()
    && id.len() <= 998
    && id.contains('@')
    && !id
      .chars()
      .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | '"' | '\\'));
  if valid {
    Ok(())
  } else {
    Err(ComposeError::HeaderInjection { field })
  }
}

fn check_mime_type(index: usize, mime_type: &str) -> Result<String, ComposeError> {
  let mime_type = mime_type.trim();
  if mime_type.is_empty() {
    return Ok("application/octet-stream".to_string());
  }
  let token = |part: &str| {
    !part.is_empty()
      && part.len() <= 127
      && part
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "!#$&-^_.+".contains(c))
  };
  match mime_type.split_once('/') {
    Some((kind, subtype)) if token(kind) && token(subtype) => Ok(mime_type.to_ascii_lowercase()),
    _ => Err(ComposeError::InvalidAttachmentType {
      index,
      mime_type: error_echo(mime_type),
    }),
  }
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// 128 unpredictable bits from the standard library's randomly keyed hasher.
fn unique_token(date: i64) -> String {
  let count = COUNTER.fetch_add(1, Ordering::Relaxed);
  let mut halves = [0u64; 2];
  for (index, half) in halves.iter_mut().enumerate() {
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_i64(date);
    hasher.write_u64(count);
    hasher.write_usize(index);
    *half = hasher.finish();
  }
  format!("{:016x}{:016x}", halves[0], halves[1])
}

/// A new unique `Message-ID` at `domain`, without angle brackets.
fn new_message_id(date: i64, domain: &str) -> String {
  format!("{}@{}", unique_token(date), domain.to_ascii_lowercase())
}

fn builder_address(address: &Address) -> BuilderAddress<'static> {
  BuilderAddress::new_address(address.name.clone(), address.address.clone())
}

fn builder_list(addresses: &[Address]) -> BuilderAddress<'static> {
  BuilderAddress::new_list(addresses.iter().map(builder_address).collect())
}

fn quote_plain(markdown: &str) -> String {
  markdown
    .lines()
    .map(|line| {
      if line.is_empty() {
        ">".to_string()
      } else {
        format!("> {line}")
      }
    })
    .collect::<Vec<_>>()
    .join("\n")
}

fn attribution(reply: &ReplyContext) -> String {
  let who = reply
    .from
    .as_ref()
    .map_or_else(|| "someone".to_string(), ToString::to_string);
  match reply.date {
    Some(date) => format!("On {}, {who} wrote:", format_human(date)),
    None => format!("{who} wrote:"),
  }
}

fn address_line(addresses: &[Address]) -> String {
  addresses.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
}

fn forward_header_lines(forward: &ForwardContext) -> Vec<String> {
  let mut lines = vec!["---------- Forwarded message ---------".to_string()];
  if !forward.from.is_empty() {
    lines.push(format!("From: {}", address_line(&forward.from)));
  }
  if let Some(date) = forward.date {
    lines.push(format!("Date: {}", format_human(date)));
  }
  if let Some(subject) = &forward.subject {
    lines.push(format!("Subject: {subject}"));
  }
  if !forward.to.is_empty() {
    lines.push(format!("To: {}", address_line(&forward.to)));
  }
  if !forward.cc.is_empty() {
    lines.push(format!("Cc: {}", address_line(&forward.cc)));
  }
  lines
}

/// Plain and HTML renditions of the body, with the quoted reply or forwarded message.
fn renditions(outgoing: &Outgoing) -> (String, String) {
  let body = outgoing.body_markdown.replace("\r\n", "\n");
  let body = body.trim_end();
  let mut plain = body.to_string();
  let mut html = markdown_to_html_fragment(body);
  if let Some(reply) = &outgoing.reply {
    let line = attribution(reply);
    let original = reply.body_markdown.replace("\r\n", "\n");
    let original = original.trim();
    plain.push_str(&format!("\n\n{line}\n{}", quote_plain(original)));
    html.push_str(&format!(
      "<div><br></div><div>{}</div><blockquote type=\"cite\" style=\"{}\">{}</blockquote>",
      escape_html(&line),
      quote_style(),
      markdown_to_html_fragment(original)
    ));
  }
  if let Some(forward) = &outgoing.forward {
    let lines = forward_header_lines(forward);
    let original = forward.body_markdown.replace("\r\n", "\n");
    let original = original.trim();
    plain.push_str(&format!("\n\n{}\n\n{original}", lines.join("\n")));
    let header_html = lines
      .iter()
      .map(|line| escape_html(line))
      .collect::<Vec<_>>()
      .join("<br>");
    html.push_str(&format!(
      "<div><br></div><div>{header_html}</div><div><br></div>{}",
      markdown_to_html_fragment(original)
    ));
  }
  plain.push('\n');
  (plain.trim_start().to_string(), html_document(&html))
}

/// Builds the MIME message. Every header value and address is checked first; on error nothing is built.
pub fn compose(outgoing: &Outgoing, limits: &Limits) -> Result<Composed, ComposeError> {
  check_address("from", &outgoing.from)?;
  for (field, list) in [("to", &outgoing.to), ("cc", &outgoing.cc), ("bcc", &outgoing.bcc)] {
    for address in list {
      check_address(field, address)?;
    }
  }
  if !is_host_name(&outgoing.message_id_domain) {
    return Err(ComposeError::InvalidMessageIdDomain);
  }
  let subject = match (&outgoing.reply, &outgoing.forward) {
    (Some(_), _) => reply_subject(&outgoing.subject),
    (None, Some(_)) => forward_subject(&outgoing.subject),
    (None, None) => outgoing.subject.trim().to_string(),
  };
  check_header("subject", &subject, limits)?;

  let mut recipients: Vec<String> = Vec::new();
  for address in outgoing.to.iter().chain(&outgoing.cc).chain(&outgoing.bcc) {
    if !recipients.iter().any(|known| address.is(known)) {
      recipients.push(address.address.clone());
    }
  }
  if recipients.is_empty() && outgoing.purpose == Purpose::Send {
    return Err(ComposeError::NoRecipients);
  }
  if recipients.len() > limits.max_recipients {
    return Err(ComposeError::TooManyRecipients {
      count: recipients.len(),
      max: limits.max_recipients,
    });
  }

  let (in_reply_to, references) = match &outgoing.reply {
    Some(reply) => {
      let mut references: Vec<String> = if reply.references.is_empty() {
        reply.in_reply_to.clone()
      } else {
        reply.references.clone()
      };
      if let Some(id) = &reply.message_id
        && !references.contains(id)
      {
        references.push(id.clone());
      }
      for id in reply.message_id.iter().chain(&references) {
        check_message_id("references", id)?;
      }
      (
        reply.message_id.clone(),
        bound_references(references, limits.max_references),
      )
    }
    None => (None, Vec::new()),
  };

  let mut attachments: Vec<(String, String, &[u8])> = Vec::new();
  let extra = outgoing.forward.iter().flat_map(|forward| forward.attachments.iter());
  for (index, attachment) in outgoing.attachments.iter().chain(extra).enumerate() {
    check_header("attachment filename", &attachment.filename, limits)?;
    let mime_type = check_mime_type(index, &attachment.mime_type)?;
    let filename = clean_filename(&attachment.filename);
    let filename = if filename.is_empty() {
      "attachment".to_string()
    } else {
      filename
    };
    attachments.push((mime_type, filename, attachment.bytes.as_slice()));
  }
  let estimated: usize = attachments
    .iter()
    .map(|(_, _, bytes)| bytes.len() / 3 * 4)
    .sum::<usize>()
    + outgoing.body_markdown.len() * 3;
  if estimated > limits.max_outgoing_bytes {
    return Err(ComposeError::MessageTooLarge {
      size: estimated,
      max: limits.max_outgoing_bytes,
    });
  }

  let message_id = new_message_id(outgoing.date, &outgoing.message_id_domain);
  let (plain, html) = renditions(outgoing);
  let mut builder = MessageBuilder::new()
    .from(builder_address(&outgoing.from))
    .subject(subject.clone())
    .date(Date::new(outgoing.date))
    .message_id(message_id.clone());
  if !outgoing.to.is_empty() {
    builder = builder.to(builder_list(&outgoing.to));
  }
  if !outgoing.cc.is_empty() {
    builder = builder.cc(builder_list(&outgoing.cc));
  }
  if outgoing.purpose == Purpose::Draft && !outgoing.bcc.is_empty() {
    builder = builder.bcc(builder_list(&outgoing.bcc));
  }
  if let Some(id) = in_reply_to {
    builder = builder.in_reply_to(MessageId::new(id));
  }
  if !references.is_empty() {
    builder = builder.references(MessageId::new_list(references.into_iter()));
  }
  let alternative = MimePart::new(
    "multipart/alternative",
    vec![MimePart::new("text/plain", plain), MimePart::new("text/html", html)],
  );
  let body = if attachments.is_empty() {
    alternative
  } else {
    let mut parts = vec![alternative];
    for (mime_type, filename, bytes) in attachments {
      parts.push(MimePart::new(mime_type, BodyPart::Binary(bytes.into())).attachment(filename));
    }
    MimePart::new("multipart/mixed", parts)
  };
  let mut bytes = Vec::new();
  builder.body(body).serialize(&mut bytes);
  if bytes.len() > limits.max_outgoing_bytes {
    return Err(ComposeError::MessageTooLarge {
      size: bytes.len(),
      max: limits.max_outgoing_bytes,
    });
  }
  Ok(Composed {
    bytes,
    message_id,
    subject,
    recipients,
  })
}

/// A saved draft ready to hand to SMTP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendableMessage {
  /// The draft bytes with every `Bcc` header field removed. [`prepare_gmail_draft_for_sending`] also replaces
  /// `Message-ID`; nothing else changed.
  pub bytes: Vec<u8>,
  /// The exact headers used to build the envelope, including Bcc before it is stripped.
  pub headers: Headers,
  /// Envelope recipients: every distinct To, Cc and Bcc address.
  pub recipients: Vec<String>,
}

/// Prepares a saved draft for sending exactly as saved: collects To, Cc and Bcc as envelope recipients and
/// removes the `Bcc` header so Bcc recipients stay hidden.
pub fn prepare_draft_for_sending(raw: &[u8], limits: &Limits) -> Result<SendableMessage, crate::ContentError> {
  let (headers, recipients) = draft_envelope(raw, limits)?;
  Ok(SendableMessage {
    bytes: rewrite_header(raw, &["bcc"], b""),
    headers,
    recipients,
  })
}

/// Like [`prepare_draft_for_sending`], but the sent bytes carry a fresh `Message-ID` in place of the draft's own, so
/// Gmail does not take the sent message for the saved draft. `headers` still holds the draft's original
/// `Message-ID`; the fresh one is only in `bytes`.
pub fn prepare_gmail_draft_for_sending(raw: &[u8], limits: &Limits) -> Result<SendableMessage, crate::ContentError> {
  let (headers, recipients) = draft_envelope(raw, limits)?;
  // A draft without a usable From stays sendable; the domain only has to make a valid id.
  let domain = headers
    .from
    .first()
    .and_then(|from| from.address.rsplit_once('@'))
    .map(|(_, domain)| domain)
    .filter(|domain| is_host_name(domain))
    .unwrap_or("gmail.com");
  let message_id = new_message_id(headers.date.unwrap_or_default(), domain);
  let field = format!("Message-ID: <{message_id}>\r\n");
  let bytes = rewrite_header(raw, &["bcc", "message-id"], field.as_bytes());
  if bytes.len() > limits.max_outgoing_bytes {
    return Err(crate::ContentError::MessageTooLarge {
      size: bytes.len(),
      max: limits.max_outgoing_bytes,
    });
  }
  Ok(SendableMessage {
    bytes,
    headers,
    recipients,
  })
}

/// The draft's headers as saved, and every distinct To, Cc and Bcc address.
fn draft_envelope(raw: &[u8], limits: &Limits) -> Result<(Headers, Vec<String>), crate::ContentError> {
  let (headers, _) = crate::parse_headers(raw, limits)?;
  let mut recipients: Vec<String> = Vec::new();
  for address in headers.to.iter().chain(&headers.cc).chain(&headers.bcc) {
    if crate::address::validate_addr_spec(&address.address).is_ok() && !recipients.iter().any(|known| address.is(known))
    {
      recipients.push(address.address.clone());
    }
  }
  if recipients.is_empty() {
    return Err(crate::ContentError::NoRecipients);
  }
  Ok((headers, recipients))
}

/// Removes every occurrence of the `removed` header fields (with their folded continuation lines) and puts `added`,
/// complete header lines or nothing, at the end of the header section.
fn rewrite_header(raw: &[u8], removed: &[&str], added: &[u8]) -> Vec<u8> {
  let mut out = Vec::with_capacity(raw.len() + added.len());
  let mut index = 0;
  let mut dropping = false;
  while index < raw.len() {
    let end = raw
      .get(index..)
      .and_then(|rest| rest.iter().position(|byte| *byte == b'\n'))
      .map_or(raw.len(), |p| index + p + 1);
    let line = raw.get(index..end).unwrap_or_default();
    let content = line.strip_suffix(b"\n").unwrap_or(line);
    let content = content.strip_suffix(b"\r").unwrap_or(content);
    if content.is_empty() {
      out.extend_from_slice(added);
      out.extend_from_slice(raw.get(index..).unwrap_or_default());
      return out;
    }
    let continuation = line.first().is_some_and(|byte| *byte == b' ' || *byte == b'\t');
    if !continuation {
      dropping = content
        .iter()
        .position(|byte| *byte == b':')
        .and_then(|colon| content.get(..colon))
        .is_some_and(|field| {
          let field = field.trim_ascii();
          removed.iter().any(|name| field.eq_ignore_ascii_case(name.as_bytes()))
        });
    }
    if !dropping {
      out.extend_from_slice(line);
    }
    index = end;
  }
  if !added.is_empty() {
    if !out.ends_with(b"\n") {
      out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(added);
  }
  out
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn removes_folded_bcc() {
    let raw =
      b"From: a@example.com\r\nBcc: x@example.com,\r\n y@example.com\r\nTo: b@example.com\r\n\r\nBcc: body stays\r\n";
    assert_eq!(
      rewrite_header(raw, &["bcc"], b""),
      b"From: a@example.com\r\nTo: b@example.com\r\n\r\nBcc: body stays\r\n".to_vec()
    );
  }

  #[test]
  fn reply_recipients_follow_client_rules() {
    let jordan = Address::new(Some("Jordan Park"), "jpark@example.com");
    let riley = Address::new(Some("Riley Brooks"), "rbrooks@example.com");
    let me = Address::new(Some("Me"), "me@example.com");
    let list = Address::new(None, "team@example.com");
    let headers = Headers {
      from: vec![jordan.clone()],
      to: vec![me.clone(), riley.clone()],
      cc: vec![list.clone(), jordan.clone()],
      ..Headers::default()
    };
    let own = vec!["ME@example.com".to_string()];
    assert_eq!(
      reply_recipients(&headers, &own, false),
      ReplyRecipients {
        to: vec![jordan.clone()],
        cc: vec![]
      }
    );
    assert_eq!(
      reply_recipients(&headers, &own, true),
      ReplyRecipients {
        to: vec![jordan.clone(), riley.clone()],
        cc: vec![list.clone()]
      }
    );
    let with_reply_to = Headers {
      reply_to: vec![list.clone()],
      ..headers.clone()
    };
    assert_eq!(reply_recipients(&with_reply_to, &own, false).to, vec![list.clone()]);
    let to_self = Headers {
      from: vec![me.clone()],
      to: vec![me.clone()],
      ..Headers::default()
    };
    assert_eq!(reply_recipients(&to_self, &own, true).to, vec![me.clone()]);
    let sent = Headers {
      from: vec![me.clone()],
      to: vec![riley.clone()],
      ..Headers::default()
    };
    assert_eq!(reply_recipients(&sent, &own, false).to, vec![riley]);
  }
}
