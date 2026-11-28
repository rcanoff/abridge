//! MIME part trees, the body/attachment plan derived from them, and decoding of single fetched parts.
//!
//! The same [`PartNode`] tree describes a fully parsed message (built from `mail-parser`) and a structure the
//! network layer derived from `BODYSTRUCTURE`. [`plan_parts`] turns either into a [`PartPlan`]: which text parts
//! make up the body (with `multipart/alternative` choices kept open), which part is a calendar invite, and
//! which parts are attachments. A message fetched part by part is then rendered with [`crate::build_body`].

use std::borrow::Cow;

use mail_parser::decoders::base64::base64_decode;
use mail_parser::decoders::charsets::map::charset_decoder;
use mail_parser::decoders::quoted_printable::quoted_printable_decode;

use crate::error::{ContentError, Warning, push_warning};
use crate::limits::Limits;

/// One MIME part. Paths follow IMAP section numbering (`1`, `1.2`, ...); a multipart root has an empty path.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PartNode {
  /// IMAP section path; empty for a multipart root.
  pub part_path: String,
  /// Lowercase `type/subtype`.
  pub mime_type: String,
  /// `charset` parameter.
  pub charset: Option<String>,
  /// `format=flowed` on a `text/plain` part.
  pub flowed: bool,
  /// `delsp=yes` on a flowed part.
  pub delsp: bool,
  /// `Content-Transfer-Encoding`, lowercase.
  pub transfer_encoding: Option<String>,
  /// `Content-Disposition` type, lowercase: `inline` or `attachment`.
  pub disposition: Option<String>,
  /// File name from `Content-Disposition` or the `name` parameter.
  pub filename: Option<String>,
  /// `Content-ID` without angle brackets.
  pub content_id: Option<String>,
  /// `start` parameter of a `multipart/related`, without angle brackets.
  pub start: Option<String>,
  /// Decoded size in bytes (or the encoded size when only that is known).
  pub size: u64,
  /// Child parts of a multipart.
  pub children: Vec<PartNode>,
}

/// What a body text part contains.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextKind {
  /// `text/html`.
  Html,
  /// `text/plain` (or `text/enriched`, rendered as plain text).
  Plain,
  /// `message/delivery-status` of a bounce.
  DeliveryStatus,
}

/// A text part the body is built from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextPartRef {
  /// IMAP section path to fetch.
  pub part_path: String,
  /// Content kind.
  pub kind: TextKind,
  /// `charset` parameter, for [`decode_part`].
  pub charset: Option<String>,
  /// `Content-Transfer-Encoding`, for [`decode_part`].
  pub transfer_encoding: Option<String>,
  /// `format=flowed`.
  pub flowed: bool,
  /// `delsp=yes`.
  pub delsp: bool,
  /// Size in bytes.
  pub size: u64,
}

/// One element of the body, in reading order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodyItem {
  /// A text part.
  Text(TextPartRef),
  /// A `multipart/alternative`: each branch is one rendition; exactly one branch is rendered.
  Alternative(Vec<Vec<BodyItem>>),
}

/// A part that is not body text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentInfo {
  /// IMAP section path to fetch.
  pub part_path: String,
  /// File name; generated from the type and path when the part has none.
  pub filename: String,
  /// Lowercase `type/subtype`.
  pub mime_type: String,
  /// Size in bytes.
  pub size: u64,
  /// `Content-ID` without angle brackets, for `attachment:<content_id>` image references.
  pub content_id: Option<String>,
  /// Displayed inline (a `cid:` image or `inline` disposition) rather than attached.
  pub inline: bool,
  /// `Content-Transfer-Encoding`, for [`decode_part`].
  pub transfer_encoding: Option<String>,
}

/// Body text parts, calendar part and attachments of a message.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PartPlan {
  /// Body items in reading order.
  pub body: Vec<BodyItem>,
  /// The first `text/calendar` part, summarized at the top of the body. It is also listed in `attachments`.
  pub calendar: Option<TextPartRef>,
  /// Every part that is not body text, including inline images and nested messages.
  pub attachments: Vec<AttachmentInfo>,
  /// Limits hit while walking the tree.
  pub warnings: Vec<Warning>,
}

impl PartPlan {
  /// Every text part a renderer may need (all alternative branches, and the calendar part).
  pub fn text_parts(&self) -> Vec<&TextPartRef> {
    fn collect<'a>(items: &'a [BodyItem], out: &mut Vec<&'a TextPartRef>) {
      for item in items {
        match item {
          BodyItem::Text(part) => out.push(part),
          BodyItem::Alternative(branches) => branches.iter().for_each(|branch| collect(branch, out)),
        }
      }
    }
    let mut out = Vec::new();
    collect(&self.body, &mut out);
    if let Some(calendar) = &self.calendar {
      out.push(calendar);
    }
    out
  }
}

struct Planner<'a> {
  limits: &'a Limits,
  plan: PartPlan,
  visited: usize,
}

/// Plans which parts form the body and which are attachments.
pub fn plan_parts(root: &PartNode, limits: &Limits) -> PartPlan {
  let mut planner = Planner {
    limits,
    plan: PartPlan::default(),
    visited: 0,
  };
  let mut body = Vec::new();
  planner.walk(root, 0, &mut body);
  planner.plan.body = body;
  planner.plan
}

fn is_attachment_disposition(node: &PartNode) -> bool {
  node.disposition.as_deref() == Some("attachment")
}

fn text_ref(node: &PartNode, kind: TextKind) -> TextPartRef {
  TextPartRef {
    part_path: node.part_path.clone(),
    kind,
    charset: node.charset.clone(),
    transfer_encoding: node.transfer_encoding.clone(),
    flowed: node.flowed,
    delsp: node.delsp,
    size: node.size,
  }
}

fn extension_for(mime_type: &str) -> &'static str {
  match mime_type {
    "message/rfc822" | "message/global" => "eml",
    "text/calendar" | "application/ics" => "ics",
    "text/html" => "html",
    "text/plain" | "message/delivery-status" | "text/rfc822-headers" | "message/global-delivery-status" => "txt",
    "image/png" => "png",
    "image/jpeg" | "image/jpg" => "jpg",
    "image/gif" => "gif",
    "image/webp" => "webp",
    "application/pdf" => "pdf",
    "application/ms-tnef" | "application/vnd.ms-tnef" => "dat",
    "application/pkcs7-signature" | "application/x-pkcs7-signature" => "p7s",
    "application/pgp-signature" => "asc",
    _ => "bin",
  }
}

/// A safe display file name: UTF-8 read as Latin-1 repaired, directory components removed, control characters
/// dropped, bounded. Both the parsed message and `BODYSTRUCTURE` metadata go through here, so they agree.
pub(crate) fn clean_filename(name: &str) -> String {
  let name = crate::params::repair_mojibake(name);
  let base = name.rsplit(['/', '\\']).next().unwrap_or(&name);
  let cleaned: String = base.chars().filter(|c| !c.is_control()).collect();
  crate::text::truncate_chars(cleaned.trim(), 255)
}

fn filename_for(node: &PartNode) -> String {
  if let Some(name) = node
    .filename
    .as_deref()
    .map(clean_filename)
    .filter(|name| !name.is_empty())
  {
    return name;
  }
  let stem = match node.mime_type.as_str() {
    "message/rfc822" | "message/global" => "message".to_string(),
    "text/calendar" | "application/ics" => "invite".to_string(),
    "message/delivery-status" | "message/global-delivery-status" => "delivery-status".to_string(),
    "application/ms-tnef" | "application/vnd.ms-tnef" => "winmail".to_string(),
    _ => format!(
      "part-{}",
      if node.part_path.is_empty() {
        "1"
      } else {
        &node.part_path
      }
    ),
  };
  format!("{stem}.{}", extension_for(&node.mime_type))
}

impl Planner<'_> {
  fn attach(&mut self, node: &PartNode, inline_hint: bool) {
    let inline = !is_attachment_disposition(node)
      && (inline_hint || node.disposition.as_deref() == Some("inline") || node.content_id.is_some())
      && node.mime_type.starts_with("image/");
    self.plan.attachments.push(AttachmentInfo {
      part_path: node.part_path.clone(),
      filename: filename_for(node),
      mime_type: node.mime_type.clone(),
      size: node.size,
      content_id: node.content_id.clone(),
      inline,
      transfer_encoding: node.transfer_encoding.clone(),
    });
  }

  fn walk(&mut self, node: &PartNode, depth: usize, out: &mut Vec<BodyItem>) {
    self.visited += 1;
    if self.visited > self.limits.max_parts {
      push_warning(&mut self.plan.warnings, Warning::PartLimit);
      return;
    }
    let mime = node.mime_type.as_str();
    if let Some(subtype) = mime.strip_prefix("multipart/") {
      if depth >= self.limits.max_mime_depth {
        push_warning(&mut self.plan.warnings, Warning::MimeDepthLimit);
        return;
      }
      self.multipart(node, subtype, depth, out);
      return;
    }
    match mime {
      "text/html" | "text/plain" | "text/enriched" if !is_attachment_disposition(node) && node.filename.is_none() => {
        let kind = if mime == "text/html" {
          TextKind::Html
        } else {
          TextKind::Plain
        };
        out.push(BodyItem::Text(text_ref(node, kind)));
      }
      "text/calendar" | "application/ics" => {
        if self.plan.calendar.is_none() {
          self.plan.calendar = Some(text_ref(node, TextKind::Plain));
        }
        self.attach(node, false);
      }
      "message/delivery-status" | "message/global-delivery-status" => {
        out.push(BodyItem::Text(text_ref(node, TextKind::DeliveryStatus)));
        self.attach(node, false);
      }
      _ => self.attach(node, false),
    }
  }

  fn multipart(&mut self, node: &PartNode, subtype: &str, depth: usize, out: &mut Vec<BodyItem>) {
    match subtype {
      "alternative" => {
        let branches: Vec<Vec<BodyItem>> = node
          .children
          .iter()
          .map(|child| {
            let mut branch = Vec::new();
            self.walk(child, depth + 1, &mut branch);
            branch
          })
          .filter(|branch| !branch.is_empty())
          .collect();
        match branches.len() {
          0 => {}
          1 => out.extend(branches.into_iter().flatten()),
          _ => out.push(BodyItem::Alternative(branches)),
        }
      }
      "related" => {
        let root_index = node
          .start
          .as_deref()
          .and_then(|start| {
            node
              .children
              .iter()
              .position(|child| child.content_id.as_deref() == Some(start))
          })
          .unwrap_or(0);
        for (index, child) in node.children.iter().enumerate() {
          if index == root_index || child.mime_type.starts_with("multipart/") {
            self.walk(child, depth + 1, out);
          } else {
            self.visited += 1;
            self.attach(child, true);
          }
        }
      }
      "report" | "signed" => {
        for (index, child) in node.children.iter().enumerate() {
          let delivery_status = child.mime_type.ends_with("delivery-status");
          if index == 0 || delivery_status || child.mime_type.starts_with("multipart/") {
            self.walk(child, depth + 1, out);
          } else {
            self.visited += 1;
            self.attach(child, false);
          }
        }
      }
      _ => {
        for child in &node.children {
          self.walk(child, depth + 1, out);
        }
      }
    }
  }
}

/// A single part after transfer and charset decoding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedPart {
  /// Transfer-decoded bytes.
  pub bytes: Vec<u8>,
  /// Charset-decoded text for `text/*` and `message/*` parts (other than nested messages).
  pub text: Option<String>,
  /// Charset or encoding problems.
  pub warnings: Vec<Warning>,
}

/// Undoes a `Content-Transfer-Encoding` (`base64`, `quoted-printable`; `7bit`, `8bit`, `binary` pass through).
pub fn decode_transfer(bytes: &[u8], transfer_encoding: Option<&str>) -> Result<Vec<u8>, ContentError> {
  let encoding = transfer_encoding
    .map(|encoding| encoding.trim().to_ascii_lowercase())
    .unwrap_or_default();
  match encoding.as_str() {
    "base64" => {
      let compact: Vec<u8> = bytes
        .iter()
        .copied()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
      base64_decode(&compact).ok_or(ContentError::InvalidTransferEncoding { encoding })
    }
    "quoted-printable" => quoted_printable_decode(bytes).ok_or(ContentError::InvalidTransferEncoding { encoding }),
    _ => Ok(bytes.to_vec()),
  }
}

/// Decodes text in `charset` (UTF-8 when absent); unknown charsets decode as lossy UTF-8 with a warning.
pub(crate) fn decode_charset<'a>(bytes: &'a [u8], charset: Option<&str>, warnings: &mut Vec<Warning>) -> Cow<'a, str> {
  match charset.map(str::trim).filter(|charset| !charset.is_empty()) {
    Some(charset) => match charset_decoder(charset.as_bytes()) {
      Some(decoder) => Cow::Owned(decoder(bytes)),
      None => {
        if !matches!(
          charset.to_ascii_lowercase().as_str(),
          "utf-8" | "utf8" | "us-ascii" | "ascii"
        ) {
          push_warning(
            warnings,
            Warning::UnknownCharset {
              charset: crate::text::truncate_chars(charset, 40),
            },
          );
        }
        String::from_utf8_lossy(bytes)
      }
    },
    None => String::from_utf8_lossy(bytes),
  }
}

/// Decodes one lazily fetched part: transfer encoding first, then the charset for text parts.
pub fn decode_part(
  bytes: &[u8],
  transfer_encoding: Option<&str>,
  charset: Option<&str>,
  mime_type: &str,
  limits: &Limits,
) -> Result<DecodedPart, ContentError> {
  if bytes.len() > limits.max_message_bytes {
    return Err(ContentError::MessageTooLarge {
      size: bytes.len(),
      max: limits.max_message_bytes,
    });
  }
  let decoded = decode_transfer(bytes, transfer_encoding)?;
  let mime = mime_type.trim().to_ascii_lowercase();
  let textual = mime.starts_with("text/")
    || matches!(
      mime.as_str(),
      "message/delivery-status" | "message/global-delivery-status" | "application/ics"
    );
  let mut warnings = Vec::new();
  let text = textual.then(|| decode_charset(&decoded, charset, &mut warnings).into_owned());
  Ok(DecodedPart {
    bytes: decoded,
    text,
    warnings,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  fn leaf(path: &str, mime: &str) -> PartNode {
    PartNode {
      part_path: path.into(),
      mime_type: mime.into(),
      ..PartNode::default()
    }
  }

  #[test]
  fn plans_alternative_with_related_and_attachment() {
    let mut image = leaf("1.2.2", "image/png");
    image.content_id = Some("logo@example.com".into());
    let mut pdf = leaf("2", "application/pdf");
    pdf.disposition = Some("attachment".into());
    pdf.filename = Some("../../Invoice 42.pdf".into());
    let root = PartNode {
      mime_type: "multipart/mixed".into(),
      children: vec![
        PartNode {
          part_path: "1".into(),
          mime_type: "multipart/alternative".into(),
          children: vec![
            leaf("1.1", "text/plain"),
            PartNode {
              part_path: "1.2".into(),
              mime_type: "multipart/related".into(),
              children: vec![leaf("1.2.1", "text/html"), image],
              ..PartNode::default()
            },
          ],
          ..PartNode::default()
        },
        pdf,
      ],
      ..PartNode::default()
    };
    let plan = plan_parts(&root, &Limits::default());
    assert_eq!(
      plan
        .text_parts()
        .iter()
        .map(|part| part.part_path.as_str())
        .collect::<Vec<_>>(),
      vec!["1.1", "1.2.1"]
    );
    assert!(matches!(plan.body.as_slice(), [BodyItem::Alternative(branches)] if branches.len() == 2));
    assert_eq!(plan.attachments.len(), 2);
    assert!(plan.attachments[0].inline);
    assert_eq!(plan.attachments[1].filename, "Invoice 42.pdf");
    assert!(!plan.attachments[1].inline);
  }

  #[test]
  fn decodes_transfer_and_charset() {
    let part = decode_part(
      b"Ol=E1 mundo",
      Some("quoted-printable"),
      Some("iso-8859-1"),
      "text/plain",
      &Limits::default(),
    )
    .unwrap();
    assert_eq!(part.text.as_deref(), Some("Olá mundo"));
    let part = decode_part(
      b"aGVs\r\nbG8=",
      Some("base64"),
      None,
      "application/octet-stream",
      &Limits::default(),
    )
    .unwrap();
    assert_eq!(part.bytes, b"hello");
    assert_eq!(part.text, None);
    assert!(decode_part(b"@@@", Some("base64"), None, "text/plain", &Limits::default()).is_err());
  }
}
