//! `mail_get_attachment` against a running mail runtime on the in-process fake IMAP server.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use abridge_mail_store::{AttachmentInfo, MailboxRole};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use super::attachment::get_attachment;
use super::attachment_image::{ImageChoice, image_choice};
use super::attachment_text::IMAGE_HINT;
use crate::config::{ProviderRequest, ProviderResponse};
use crate::mail::fake::{FakeServer, FakeTransport, PASSWORD};
use crate::mail::runtime::MailRuntime;
use crate::mail::sync::SyncTuning;
use crate::mail::tests::fixture::{JORDAN, KEY_HEX, RILEY, account_config, eventually, runtime, tuning};
use crate::providers::ProviderBridge;
use crate::tool_output::ToolOutput;

const QUARTZ_PDF: &[u8] = include_bytes!("../../attachment/quartz_total_due.pdf");
const PNG: &[u8] = b"\x89PNG\r\n\x1a\nnot really pixels";

struct Mail {
  rt: tokio::runtime::Runtime,
  _dir: tempfile::TempDir,
  server: Arc<FakeServer>,
  mail: Arc<MailRuntime>,
}

impl Mail {
  fn start(server: Arc<FakeServer>, tuning: SyncTuning, messages: u32) -> Self {
    let rt = runtime();
    let dir = tempfile::tempdir().unwrap();
    let mail = MailRuntime::start_with(
      vec![account_config("acct0001", PASSWORD, KEY_HEX)],
      dir.path().to_str().unwrap(),
      rt.handle(),
      Arc::new(FakeTransport { server: server.clone() }),
      tuning,
    )
    .unwrap();
    let this = Self {
      rt,
      _dir: dir,
      server,
      mail,
    };
    assert!(
      eventually(Duration::from_secs(10), || this.attachments().len() as u32 >= messages),
      "attachments never synced"
    );
    this
  }

  fn attachments(&self) -> Vec<AttachmentInfo> {
    let account = self.mail.account("acct0001").unwrap();
    account
      .read(|store| {
        let Some(inbox) = store.mailbox_by_role(MailboxRole::Inbox)? else {
          return Ok(Vec::new());
        };
        let mut found = Vec::new();
        for uid in 1..=inbox.uidnext.unwrap_or(1) {
          if let Some(row) = store.message_at(inbox.id, uid)?
            && let Some(detail) = store.message(row)?
          {
            found.extend(detail.attachments);
          }
        }
        Ok(found)
      })
      .unwrap_or_default()
  }

  fn identifier(&self, file_name: &str) -> String {
    let info = self
      .attachments()
      .into_iter()
      .find(|info| info.filename.as_deref() == Some(file_name))
      .unwrap_or_else(|| panic!("no attachment {file_name}"));
    format!("acct0001.f{}", info.id)
  }

  fn get(&self, arguments: Value, bridge: &Script, vision: bool) -> Result<ToolOutput, crate::mail::error::MailError> {
    get_attachment(&self.mail, &arguments, bridge, vision)
  }
}

impl Drop for Mail {
  fn drop(&mut self) {
    let mail = self.mail.clone();
    let _ = self
      .rt
      .block_on(async { tokio::time::timeout(Duration::from_secs(5), mail.shutdown()).await });
  }
}

/// A message from Riley with one attachment, `body` already in `encoding`.
fn with_attachment(id: &str, mime: &str, name: &str, encoding: &str, body: &str) -> String {
  format!(
    "Message-ID: <{id}@example.com>\nDate: 13 Nov 2026 10:00:00 +0000\nFrom: {RILEY}\nTo: {JORDAN}\nSubject: Files for {name}\nMIME-Version: 1.0\nContent-Type: multipart/mixed; boundary=\"b1\"\n\n--b1\nContent-Type: text/plain; charset=utf-8\n\nSee attached.\n--b1\nContent-Type: {mime}; name=\"{name}\"\nContent-Disposition: attachment; filename=\"{name}\"\nContent-Transfer-Encoding: {encoding}\n\n{body}\n--b1--\n"
  )
}

fn base64_lines(bytes: &[u8]) -> String {
  let encoded = STANDARD.encode(bytes);
  encoded
    .as_bytes()
    .chunks(76)
    .map(|line| String::from_utf8_lossy(line).into_owned())
    .collect::<Vec<_>>()
    .join("\n")
}

const TOTALS: &str = "Quarterly totals: 42\nRegion north: 17\n";

fn files() -> Mail {
  let server = FakeServer::new(true);
  let inner = format!(
    "Message-ID: <inner@example.com>\nDate: 10 Nov 2026 08:00:00 +0000\nFrom: {JORDAN}\nTo: {RILEY}\nSubject: Train times\nMIME-Version: 1.0\nContent-Type: text/plain; charset=utf-8\n\nThe 8:15 is cancelled.\n"
  );
  let messages = [
    with_attachment(
      "m1",
      "text/plain",
      "totals.txt",
      "base64",
      &base64_lines(TOTALS.as_bytes()),
    ),
    with_attachment(
      "m2",
      "application/pdf",
      "invoice.pdf",
      "base64",
      &base64_lines(QUARTZ_PDF),
    ),
    with_attachment("m3", "message/rfc822", "forwarded.eml", "7bit", &inner),
    with_attachment("m4", "image/png", "receipt.png", "base64", &base64_lines(PNG)),
  ];
  for raw in &messages {
    server.add("INBOX", raw, &[]);
  }
  Mail::start(server, tuning(), messages.len() as u32)
}

struct Script {
  text: &'static str,
  fail: bool,
  calls: Mutex<Vec<ProviderRequest>>,
}

impl Script {
  fn new(text: &'static str) -> Self {
    Self {
      text,
      fail: false,
      calls: Mutex::new(Vec::new()),
    }
  }

  fn failing() -> Self {
    Self {
      fail: true,
      ..Self::new("")
    }
  }

  fn calls(&self) -> usize {
    self.calls.lock().unwrap().len()
  }
}

impl ProviderBridge for Script {
  fn call_provider(&self, request: ProviderRequest) -> ProviderResponse {
    self.calls.lock().unwrap().push(request);
    if self.fail {
      return ProviderResponse {
        ok: false,
        payload_json: "{}".into(),
        error_json: Some(r#"{"code":"vision_error","message":"vision failed"}"#.into()),
      };
    }
    ProviderResponse {
      ok: true,
      payload_json: json!({ "results": [{ "candidates": [{ "string": self.text }] }] }).to_string(),
      error_json: None,
    }
  }
}

#[test]
fn reads_and_pages_a_text_attachment() {
  let mail = files();
  let id = mail.identifier("totals.txt");
  let none = Script::new("");
  let full = mail.get(json!({ "attachment_identifier": id }), &none, false).unwrap();
  assert!(full.file.is_none());
  let payload = &full.payload;
  assert_eq!(payload["attachment_identifier"], id.as_str());
  assert!(
    payload["message_identifier"]
      .as_str()
      .unwrap()
      .starts_with("acct0001.m")
  );
  assert_eq!(payload["kind"], "text");
  assert_eq!(payload["format"], "markdown");
  assert_eq!(payload["text_source"], "document");
  assert_eq!(payload["content"], TOTALS.trim());
  assert!(payload.get("content_truncated").is_none());

  let first = mail
    .get(
      json!({ "attachment_identifier": id, "max_characters": 9 }),
      &none,
      false,
    )
    .unwrap();
  assert_eq!(first.payload["content"], "Quarterly");
  assert_eq!(first.payload["content_truncated"], true);
  assert_eq!(first.payload["next_offset"], 9);
  let rest = mail
    .get(json!({ "attachment_identifier": id, "offset": 9 }), &none, false)
    .unwrap();
  assert!(rest.payload["content"].as_str().unwrap().starts_with(" totals: 42"));
  assert!(rest.payload.get("next_offset").is_none());
}

#[test]
fn reads_pdf_text_and_a_nested_message() {
  let mail = files();
  let none = Script::new("");
  let pdf = mail
    .get(
      json!({ "attachment_identifier": mail.identifier("invoice.pdf") }),
      &none,
      false,
    )
    .unwrap();
  assert_eq!(pdf.payload["kind"], "pdf");
  assert_eq!(pdf.payload["text_source"], "document");
  assert_eq!(pdf.payload["page_count"], 1);
  assert!(pdf.payload["content"].as_str().unwrap().contains("Total due: $128.40"));

  let nested = mail
    .get(
      json!({ "attachment_identifier": mail.identifier("forwarded.eml") }),
      &none,
      false,
    )
    .unwrap();
  assert_eq!(nested.payload["kind"], "message");
  assert_eq!(nested.payload["text_source"], "message");
  let content = nested.payload["content"].as_str().unwrap();
  assert!(
    content.contains("**From:** Jordan Park <jpark@example.com>"),
    "{content}"
  );
  assert!(content.contains("**Subject:** Train times"), "{content}");
  assert!(content.contains("The 8:15 is cancelled."), "{content}");
  assert!(!content.contains("Message-ID"), "{content}");
}

#[test]
fn text_source_rules_follow_notes() {
  let mail = files();
  let png = mail.identifier("receipt.png");
  let text = mail.identifier("totals.txt");
  let bridge = Script::new("Receipt total 42");
  let allowed = crate::mcp::attachment_vision_allowed(&["mail.read".into(), "vision.text".into()], true);
  let no_text = crate::mcp::attachment_vision_allowed(&["mail.read".into(), "vision.document".into()], true);
  let automatic = mail
    .get(json!({ "attachment_identifier": png }), &bridge, allowed)
    .unwrap();
  assert_eq!(automatic.payload["kind"], "photo");
  assert_eq!(automatic.payload["text_source"], "vision");
  assert_eq!(automatic.payload["content"], "Receipt total 42");
  assert_eq!(bridge.calls(), 1);

  let saved = mail
    .get(
      json!({ "attachment_identifier": png, "text_source": "saved" }),
      &bridge,
      true,
    )
    .unwrap();
  assert_eq!(saved.payload["content"], IMAGE_HINT);
  assert!(saved.payload.get("text_source").is_none());
  let disabled = mail
    .get(json!({ "attachment_identifier": png }), &bridge, no_text)
    .unwrap();
  assert_eq!(disabled.payload["content"], IMAGE_HINT);
  assert_eq!(bridge.calls(), 1);

  for args in [
    json!({ "attachment_identifier": png, "text_source": "vision" }),
    json!({ "attachment_identifier": mail.identifier("invoice.pdf"), "page": 1 }),
  ] {
    assert_eq!(mail.get(args, &bridge, no_text).unwrap_err().code, "vision_unavailable");
  }
  assert_eq!(bridge.calls(), 1);
  let failed = mail
    .get(
      json!({ "attachment_identifier": png, "text_source": "vision" }),
      &Script::failing(),
      true,
    )
    .unwrap_err();
  assert_eq!(failed.code, "vision_failed");
  assert!(failed.message.contains("vision failed"), "{}", failed.message);

  for arguments in [
    json!({ "attachment_identifier": text, "text_source": "vision" }),
    json!({ "attachment_identifier": png, "page": 1, "text_source": "saved" }),
    json!({ "attachment_identifier": png, "format": "image", "text_source": "vision" }),
    json!({ "attachment_identifier": png, "format": "original", "page": 1 }),
    json!({ "attachment_identifier": text, "page": 1 }),
  ] {
    let error = mail.get(arguments.clone(), &bridge, true).unwrap_err();
    assert_eq!(error.code, "invalid_arguments", "{arguments}");
  }
  assert_eq!(bridge.calls(), 1);
}

#[test]
fn image_choice_picks_page_rendition_or_raw() {
  assert_eq!(
    image_choice("pdf", "application/pdf", 10, None).unwrap(),
    ImageChoice::PdfPage(1)
  );
  assert_eq!(
    image_choice("pdf", "application/pdf", 10, Some(3)).unwrap(),
    ImageChoice::PdfPage(3)
  );
  assert_eq!(image_choice("photo", "image/png", 10, None).unwrap(), ImageChoice::Raw);
  assert_eq!(
    image_choice("photo", "image/heic", 10, None).unwrap(),
    ImageChoice::Rendition
  );
  assert_eq!(
    image_choice("photo", "image/jpeg", 8 * 1024 * 1024, None).unwrap(),
    ImageChoice::Rendition
  );
  assert_eq!(
    image_choice("photo", "image/png", 10, Some(2)).unwrap_err().code,
    "invalid_arguments"
  );
  assert_eq!(
    image_choice("text", "text/plain", 10, None).unwrap_err().code,
    "attachment_not_viewable"
  );
}

#[test]
fn serves_a_small_image_and_exports_the_original() {
  let mail = files();
  let png = mail.identifier("receipt.png");
  let none = Script::new("");
  let image = mail
    .get(json!({ "attachment_identifier": png, "format": "image" }), &none, false)
    .unwrap();
  let file = image.file.unwrap();
  assert_eq!((file.bytes.as_slice(), file.mime_type), (PNG, "image/png"));
  assert!(image.payload.get("rendition").is_none());

  let original = mail
    .get(
      json!({ "attachment_identifier": png, "format": "original" }),
      &none,
      false,
    )
    .unwrap();
  let path = std::path::PathBuf::from(original.payload["file_path"].as_str().unwrap());
  assert!(
    path.ends_with(format!("mail-item-{png}/original/receipt.png")),
    "{}",
    path.display()
  );
  assert_eq!(std::fs::read(&path).unwrap(), PNG);
  use std::os::unix::fs::PermissionsExt;
  assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
  assert!(original.file.unwrap().uri.starts_with("file://"));
}

const MIXED_STRUCTURE: &str = "((\"text\" \"plain\" (\"charset\" \"utf-8\") NIL NIL \"7bit\" 37 1 NIL NIL NIL NIL)(\"text\" \"plain\" (\"charset\" \"utf-8\" \"name\" \"totals.txt\") NIL NIL \"base64\" 30 1 NIL (\"attachment\" (\"filename\" \"totals.txt\")) NIL NIL) \"mixed\" (\"boundary\" \"b1\") NIL NIL NIL)";

#[test]
fn fetches_an_uncached_attachment_once() {
  let server = FakeServer::new(true);
  let raw = with_attachment(
    "m5",
    "text/plain",
    "totals.txt",
    "base64",
    "UXVhcnRlcmx5IHRvdGFsczogNDIK",
  );
  server.add_with(
    "INBOX",
    &raw,
    &[],
    Some(MIXED_STRUCTURE),
    vec![("1", "See attached.\n"), ("2", "UXVhcnRlcmx5IHRvdGFsczogNDIK\n")],
  );
  let mut small = tuning();
  small.full_body_max = 64;
  let mail = Mail::start(server, small, 1);
  assert!(!mail.attachments()[0].has_bytes);
  let id = mail.identifier("totals.txt");
  let none = Script::new("");
  for _ in 0..2 {
    let output = mail.get(json!({ "attachment_identifier": id }), &none, false).unwrap();
    assert_eq!(output.payload["content"], "Quarterly totals: 42");
  }
  assert_eq!(mail.server.commands_matching("BODY.PEEK[2]"), 1);
}

#[test]
fn refuses_bad_identifiers() {
  let mail = files();
  let none = Script::new("");
  for (text, code) in [
    ("nope", "invalid_identifier"),
    ("acct0001.m1", "invalid_identifier"),
    ("acct0001.f999999", "attachment_not_found"),
  ] {
    let error = mail
      .get(json!({ "attachment_identifier": text }), &none, false)
      .unwrap_err();
    assert_eq!(error.code, code, "{text}");
  }
  let other = mail
    .get(json!({ "attachment_identifier": "zz99zz99.f1" }), &none, false)
    .unwrap_err();
  assert!(other.message.contains("zz99zz99"), "{}", other.message);
}
