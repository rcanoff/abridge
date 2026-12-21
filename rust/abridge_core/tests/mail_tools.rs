//! The mail tools through the MCP HTTP surface, against the in-process IMAP/SMTP fake (`test-sync` feature).
#![cfg(feature = "test-sync")]

#[path = "mail_tools/bot_access.rs"]
mod bot_access;
mod support;

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use abridge_core::test_sync::mail::{FakeMailServer, unroute_mail_dir};
use abridge_core::{
  MailAccountConfig, MailSecret, MailSmtpSecurity, ProviderBridge, ProviderConfig, ProviderRequest, ProviderResponse,
  ServerConfig, ServerHandle, create_server, start_server, stop_server,
};
use serde_json::{Value, json};
use support::port::{allocate_test_port, http_post_json};

const TOKEN: &str = "mail-integration-token";
const KEY_HEX: &str = "8f1c2b3a4d5e6f708192a3b4c5d6e7f80112233445566778899aabbccddeeff0";
const ALL_MAIL: [&str; 6] = [
  "mail.read",
  "mail.search",
  "mail.draft",
  "mail.send",
  "mail.edit",
  "mail.delete",
];

/// Answers `webkit`/`render_pdf` with a tiny PDF; everything else fails.
struct PdfBridge;

impl ProviderBridge for PdfBridge {
  fn call_provider(&self, request: ProviderRequest) -> ProviderResponse {
    if request.provider == "webkit" && request.operation == "render_pdf" {
      let html: Value = serde_json::from_str(&request.payload_json).unwrap();
      assert!(html["html"].as_str().unwrap().contains("Content-Security-Policy"));
      return ProviderResponse {
        ok: true,
        payload_json: json!({ "pdf_data": "JVBERi0xLjQK" }).to_string(),
        error_json: None,
      };
    }
    ProviderResponse {
      ok: false,
      payload_json: String::new(),
      error_json: Some(json!({ "code": "unknown_provider" }).to_string()),
    }
  }
}

fn account(identifier: &str, address: &str, allow: bool) -> MailAccountConfig {
  MailAccountConfig {
    identifier: identifier.into(),
    address: address.into(),
    display_name: "Jordan Park".into(),
    sender_name: String::new(),
    aliases: Vec::new(),
    imap_host: "imap.example.com".into(),
    imap_port: 993,
    smtp_host: "smtp.example.com".into(),
    smtp_port: 587,
    smtp_security: MailSmtpSecurity::StartTls,
    username: address.into(),
    password: MailSecret::new(FakeMailServer::password().into()),
    database_key: MailSecret::new(KEY_HEX.into()),
    allow_write: allow,
    allow_send: allow,
  }
}

fn message(id: &str, from: &str, subject: &str, body: &str, day: u32) -> String {
  format!(
    "Message-ID: <{id}@example.com>\nDate: {day:02} Nov 2026 10:00:00 +0000\nFrom: {from}\nTo: Jordan Park <jpark@example.com>\nSubject: {subject}\nMIME-Version: 1.0\nContent-Type: text/plain; charset=utf-8\n\n{body}\n"
  )
}

fn reply(id: &str, parent: &str, subject: &str, body: &str, day: u32) -> String {
  format!(
    "Message-ID: <{id}@example.com>\nIn-Reply-To: <{parent}@example.com>\nReferences: <{parent}@example.com>\nDate: {day:02} Nov 2026 12:00:00 +0000\nFrom: Jordan Park <jpark@example.com>\nTo: Riley Brooks <rbrooks@example.com>\nSubject: Re: {subject}\nMIME-Version: 1.0\nContent-Type: text/plain; charset=utf-8\n\n{body}\n\nOn {day} Nov 2026, Riley Brooks wrote:\n> earlier text\n"
  )
}

fn with_attachment() -> String {
  "Message-ID: <budget@example.com>\nDate: 05 Nov 2026 09:00:00 +0000\nFrom: Riley Brooks <rbrooks@example.com>\nTo: Jordan Park <jpark@example.com>\nSubject: Budget figures\nMIME-Version: 1.0\nContent-Type: multipart/mixed; boundary=\"b1\"\n\n--b1\nContent-Type: text/plain; charset=utf-8\n\nSee the attached figures.\n--b1\nContent-Type: text/plain; charset=utf-8; name=\"figures.txt\"\nContent-Disposition: attachment; filename=\"figures.txt\"\n\nQuarterly zephyrine totals: 42\n--b1--\n".into()
}

/// A receipt with a PDF and a photo (base64 parts), filed in Archive on Nov 1.
fn with_files() -> String {
  "Message-ID: <invoice@example.com>\nDate: 01 Nov 2026 09:00:00 +0000\nFrom: Riley Brooks <rbrooks@example.com>\nTo: Jordan Park <jpark@example.com>\nSubject: Your order\nMIME-Version: 1.0\nContent-Type: multipart/mixed; boundary=\"b2\"\n\n--b2\nContent-Type: text/plain; charset=utf-8\n\nThanks for your order.\n--b2\nContent-Type: application/pdf; name=\"InvoiceINV-US691283.pdf\"\nContent-Disposition: attachment; filename=\"InvoiceINV-US691283.pdf\"\nContent-Transfer-Encoding: base64\n\nJVBERi0xLjQK\n--b2\nContent-Type: image/jpeg; name=\"WP_20130629_010.jpg\"\nContent-Disposition: attachment; filename=\"WP_20130629_010.jpg\"\nContent-Transfer-Encoding: base64\n\n/9j/4AAQSkZJRgABAQ==\n--b2--\n".into()
}

struct Mail {
  handle: Arc<ServerHandle>,
  token: &'static str,
  port: u16,
  dir: tempfile::TempDir,
  fake: FakeMailServer,
  next_id: std::cell::Cell<u64>,
  transcript: std::cell::RefCell<String>,
}

impl Mail {
  fn start(accounts: Vec<MailAccountConfig>, capabilities: &[&str], seed: impl FnOnce(&FakeMailServer)) -> Self {
    let bots = support::mail_bots(TOKEN, &accounts);
    Self::start_with_bots(accounts, capabilities, bots, seed)
  }

  fn start_with_bots(
    accounts: Vec<MailAccountConfig>,
    capabilities: &[&str],
    bots: Vec<abridge_core::BotAccess>,
    seed: impl FnOnce(&FakeMailServer),
  ) -> Self {
    let fake = FakeMailServer::new();
    fake.add_mailbox("Drafts", &["\\HasNoChildren", "\\Drafts"], 500);
    fake.add_mailbox("Junk", &["\\HasNoChildren", "\\Junk"], 600);
    fake.add_mailbox("Finances", &["\\HasNoChildren"], 700);
    seed(&fake);
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().to_str().unwrap().to_owned();
    fake.route_mail_dir(&data_dir);
    let port = allocate_test_port();
    let config = ServerConfig {
      host: "127.0.0.1".into(),
      port,
      bots,
      app_version: "1.0.0".into(),
      enabled_providers: ["mail", "notes", "webkit"]
        .iter()
        .map(|name| ProviderConfig {
          name: (*name).into(),
          enabled: true,
        })
        .collect(),
      enabled_capabilities: capabilities.iter().map(|c| (*c).to_owned()).collect(),
      mail_accounts: accounts,
      mail_data_dir: data_dir,
    };
    let handle = create_server(config, Box::new(PdfBridge)).unwrap();
    start_server(handle.clone()).unwrap();
    Self {
      handle,
      token: TOKEN,
      port,
      dir,
      fake,
      next_id: std::cell::Cell::new(1),
      transcript: std::cell::RefCell::new(String::new()),
    }
  }

  fn rpc(&self, method: &str, params: Value) -> Value {
    let id = self.next_id.get();
    self.next_id.set(id + 1);
    let body = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string();
    let (status, response) = http_post_json("/mcp", "127.0.0.1", self.port, &body, self.token);
    assert_eq!(status, 200, "{response}");
    self.transcript.borrow_mut().push_str(&response);
    serde_json::from_str(&response).unwrap()
  }

  /// `(is_error, parsed first text item, every content item)`.
  fn call(&self, name: &str, arguments: Value) -> (bool, Value, Vec<Value>) {
    let envelope = self.rpc("tools/call", json!({ "name": name, "arguments": arguments }));
    let result = &envelope["result"];
    let content = result["content"].as_array().cloned().unwrap_or_default();
    let text = content[0]["text"].as_str().unwrap();
    (
      result["isError"] == json!(true),
      serde_json::from_str(text).unwrap(),
      content,
    )
  }

  fn ok(&self, name: &str, arguments: Value) -> Value {
    let (is_error, payload, _) = self.call(name, arguments);
    assert!(!is_error, "{name}: {payload}");
    payload
  }

  fn error(&self, name: &str, arguments: Value) -> Value {
    let (is_error, payload, _) = self.call(name, arguments);
    assert!(is_error, "{name} should fail: {payload}");
    payload
  }

  fn tool_names(&self) -> Vec<String> {
    let envelope = self.rpc("tools/list", json!({}));
    envelope["result"]["tools"]
      .as_array()
      .unwrap()
      .iter()
      .map(|tool| tool["name"].as_str().unwrap().to_owned())
      .collect()
  }

  /// Waits until every account is idle with `indexed` bodies cached.
  fn synced(&self, indexed: u64) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
      let statuses = self.handle.mail_account_statuses();
      if statuses
        .iter()
        .all(|status| status.indexed_count >= indexed && status.last_sync_utc.is_some())
      {
        return;
      }
      assert!(Instant::now() < deadline, "mail never synced: {statuses:?}");
      std::thread::sleep(Duration::from_millis(50));
    }
  }

  /// Runs `check` until it returns `Some`, or fails after a deadline (the cache follows the server asynchronously).
  fn eventually<T>(&self, what: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
      if let Some(value) = check() {
        return value;
      }
      assert!(Instant::now() < deadline, "timed out waiting for {what}");
      std::thread::sleep(Duration::from_millis(100));
    }
  }

  fn assert_no_secrets(&self) {
    let audit = format!("{:?}", self.handle.usage_audit_entries());
    for text in [self.transcript.borrow().as_str(), audit.as_str()] {
      assert!(!text.contains(FakeMailServer::password()), "password leaked");
      assert!(!text.contains(KEY_HEX), "database key leaked");
    }
  }
}

impl Drop for Mail {
  fn drop(&mut self) {
    let _ = stop_server(self.handle.clone());
    unroute_mail_dir(self.dir.path().to_str().unwrap_or_default());
  }
}

fn seed(fake: &FakeMailServer) {
  fake.add_message(
    "INBOX",
    &message(
      "plan",
      "Riley Brooks <rbrooks@example.com>",
      "Launch plan",
      "The launch moves to Thursday.",
      2,
    ),
    &[],
  );
  fake.add_message(
    "INBOX",
    &reply("plan-re", "plan", "Launch plan", "Thursday works for me.", 3),
    &["\\Seen"],
  );
  fake.add_message("INBOX", &with_attachment(), &[]);
  fake.add_message("Archive", &with_files(), &[]);
  fake.add_message(
    "INBOX",
    &message(
      "lunch",
      "Riley Brooks <rbrooks@example.com>",
      "Lunch",
      "Tacos on Friday?",
      4,
    ),
    &["\\Seen"],
  );
}

fn strings(value: &Value) -> Vec<String> {
  value
    .as_array()
    .unwrap()
    .iter()
    .map(|item| item.as_str().unwrap().to_owned())
    .collect()
}

#[test]
fn tools_are_hidden_without_accounts() {
  let mail = Mail::start(vec![], &ALL_MAIL, |_| {});
  assert!(mail.tool_names().iter().all(|name| !name.starts_with("mail_")));
  let error = mail.error("mail_list_accounts", json!({}));
  assert_eq!(error["code"], "mail_not_configured");
}

#[test]
fn tools_are_gated_per_capability() {
  let mail = Mail::start(
    vec![account("acct0001", "jpark@example.com", true)],
    &["mail.read"],
    seed,
  );
  let names = mail.tool_names();
  let listed: Vec<&str> = names
    .iter()
    .map(String::as_str)
    .filter(|name| name.starts_with("mail_"))
    .collect();
  assert_eq!(
    listed,
    [
      "mail_list_accounts",
      "mail_list_mailboxes",
      "mail_list_threads",
      "mail_get_thread",
      "mail_get_message",
      "mail_get_attachment",
      "mail_export_messages"
    ]
  );
  let error = mail.error(
    "mail_send_message",
    json!({ "to": ["rbrooks@example.com"], "subject": "x", "body": "y" }),
  );
  assert_eq!(error["code"], "capability_disabled");
}

#[test]
fn every_tool_on_its_main_path() {
  let mail = Mail::start(vec![account("acct0001", "jpark@example.com", true)], &ALL_MAIL, seed);
  assert_eq!(
    mail
      .tool_names()
      .iter()
      .filter(|name| name.starts_with("mail_"))
      .count(),
    15
  );
  mail.synced(5);

  // Unread across mailboxes: the default with unread_only, and the hint when one mailbox's list is short.
  let unread = mail.ok(
    "mail_list_threads",
    json!({ "unread_only": true, "include_body": true }),
  );
  assert_eq!(unread["total"], 3);
  let order = unread["threads"]
    .as_array()
    .unwrap()
    .iter()
    .find(|thread| thread["subject"] == "Your order")
    .expect("the unread Archive thread");
  assert_eq!(order["mailboxes"], json!([{ "mailbox": "Archive", "role": "archive" }]));
  assert_eq!(order["body"], "Thanks for your order.");
  assert_eq!(order["snippet"], "Thanks for your order.");
  let files = order["attachments"].as_array().unwrap();
  assert_eq!(files.len(), 2);
  assert_eq!(files[0]["file_name"], "InvoiceINV-US691283.pdf");
  assert_eq!(files[0]["kind"], "pdf");
  assert_eq!(files[1]["kind"], "photo");
  let inbox_unread = mail.ok("mail_list_threads", json!({ "mailbox": "inbox", "unread_only": true }));
  assert_eq!(inbox_unread["total"], 2);
  assert_eq!(inbox_unread["unread_elsewhere"], 1);
  let photos = mail.ok(
    "mail_list_threads",
    json!({ "mailbox": "all", "attachment_kind": "photo" }),
  );
  assert_eq!(photos["total"], 1);
  assert_eq!(photos["threads"][0]["subject"], "Your order");

  // File names, whole and by parts, and file kinds.
  for query in ["InvoiceINV-US691283.pdf", "us691283", "'jpg", "jpg | png"] {
    let found = mail.ok("mail_search_messages", json!({ "query": query }));
    assert_eq!(found["messages"].as_array().unwrap().len(), 1, "{query}: {found}");
    let hit = &found["messages"][0];
    assert_eq!(hit["subject"], "Your order", "{query}");
    let matched = &hit["matches"][0];
    assert!(
      matched["field"].as_str().unwrap().starts_with("attachment: "),
      "{query}: {matched}"
    );
    assert!(matched.get("attachment_identifier").is_some(), "{query}");
  }
  let pdfs = mail.ok("mail_search_messages", json!({ "attachment_kind": "pdf" }));
  assert_eq!(pdfs["total"], 1);
  assert_eq!(pdfs["messages"][0]["attachments"][0]["kind"], "pdf");
  assert_eq!(pdfs["messages"][0]["snippet"], "Thanks for your order.");
  let newest = mail.ok(
    "mail_search_messages",
    json!({ "query": "plan | order | lunch", "sort": "newest" }),
  );
  assert_eq!(newest["messages"][0]["subject"], "Lunch");
  let paged = mail.ok("mail_search_messages", json!({ "from": "rbrooks", "limit": 1 }));
  assert_eq!(paged["total"], 4);
  assert_eq!(paged["next_offset"], 1);
  // Short terms must start a word: `unch` does not match inside "Launch"; a longer in-word term still does.
  let short = mail.ok("mail_search_messages", json!({ "query": "unch" }));
  assert_eq!(short["total"], 0);

  let accounts = mail.ok("mail_list_accounts", json!({}));
  let first = &accounts["accounts"][0];
  assert_eq!(first["account_identifier"], "acct0001");
  assert_eq!(first["can_send"], true);
  assert_eq!(first["bodies_cached_count"], first["message_count"]);
  assert!(first.get("indexed_count").is_none() && first.get("sync_note").is_none());

  let mailboxes = mail.ok("mail_list_mailboxes", json!({ "account": "JPARK@example.com" }));
  let inbox = mailboxes["mailboxes"]
    .as_array()
    .unwrap()
    .iter()
    .find(|mailbox| mailbox["role"] == "inbox")
    .unwrap();
  assert_eq!(inbox["total"], 4);
  assert_eq!(inbox["unread"], 2);

  // Loose arguments: a number and a boolean as strings.
  let threads = mail.ok("mail_list_threads", json!({ "limit": "10", "unread_only": "false" }));
  let list = threads["threads"].as_array().unwrap();
  assert_eq!(threads["total"], 3);
  assert_eq!(list[0]["subject"], "Budget figures");
  let plan = list.iter().find(|thread| thread["subject"] == "Launch plan").unwrap();
  assert_eq!(plan["message_count"], 2);
  let thread_id = plan["thread_identifier"].as_str().unwrap().to_owned();

  let thread = mail.ok("mail_get_thread", json!({ "thread_identifier": thread_id }));
  let messages = thread["messages"].as_array().unwrap();
  assert_eq!(messages.len(), 2);
  assert!(messages[0]["body"].as_str().unwrap().contains("Thursday"));
  assert_eq!(messages[1]["body"], "Thursday works for me.");
  assert_eq!(messages[1]["has_quoted"], true);
  assert!(messages[1].get("quoted").is_none());
  let quoted = mail.ok(
    "mail_get_thread",
    json!({ "thread_identifier": thread_id, "include_quoted": true, "last": 1 }),
  );
  assert_eq!(quoted["messages"].as_array().unwrap().len(), 1);
  assert_eq!(quoted["message_count"], 2);
  assert_eq!(quoted["omitted_messages"], 1);
  assert!(quoted["omitted_hint"].as_str().unwrap().contains("larger last"));
  assert!(
    quoted["messages"][0]["quoted"]
      .as_str()
      .unwrap()
      .contains("earlier text")
  );
  let reply_id = messages[1]["message_identifier"].as_str().unwrap().to_owned();
  let wrong = mail.error(
    "mail_get_thread",
    json!({ "thread_identifier": thread_id, "message_identifier": "acct0001.m999" }),
  );
  assert_eq!(wrong["code"], "message_not_in_thread");
  assert!(wrong["message"].as_str().unwrap().contains(&reply_id));
  let single = mail.ok(
    "mail_get_thread",
    json!({ "thread_identifier": thread_id, "message_identifier": reply_id }),
  );
  assert_eq!(single["omitted_messages"], 1);
  assert!(
    single["omitted_hint"]
      .as_str()
      .unwrap()
      .contains("omit message_identifier")
  );

  let detail = mail.ok("mail_get_message", json!({ "message_identifier": reply_id }));
  assert_eq!(detail["from"], json!(["Jordan Park <jpark@example.com>"]));
  assert_eq!(detail["mailboxes"], json!([{ "mailbox": "INBOX", "role": "inbox" }]));
  for (format, magic) in [("eml", "Message-ID"), ("html", "<html"), ("pdf", "%PDF")] {
    let export = mail.ok(
      "mail_get_message",
      json!({ "message_identifier": reply_id, "format": format }),
    );
    assert_eq!(export["kind"], format);
    let path = std::path::Path::new(export["file_path"].as_str().unwrap());
    let bytes = std::fs::read(path).unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains(magic), "{format}");
    assert_eq!(export["file_size"], bytes.len());
    assert_eq!(std::fs::metadata(path).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(
      std::fs::metadata(path.parent().unwrap()).unwrap().permissions().mode() & 0o777,
      0o700
    );
  }

  let found = mail.ok("mail_search_messages", json!({ "query": "zephyrine" }));
  let hit = &found["messages"][0];
  assert_eq!(hit["subject"], "Budget figures");
  assert_eq!(hit["mailboxes"], json!([{ "mailbox": "INBOX", "role": "inbox" }]));
  let attachment_match = hit["matches"]
    .as_array()
    .unwrap()
    .iter()
    .find(|matched| matched.get("attachment_identifier").is_some())
    .expect("attachment match");
  assert!(attachment_match["excerpt"].as_str().unwrap().contains("«zephyrine»"));
  let attachment_id = attachment_match["attachment_identifier"].as_str().unwrap().to_owned();
  let inside_word = mail.ok("mail_search_messages", json!({ "query": "aunch", "unread": "true" }));
  assert_eq!(inside_word["messages"][0]["subject"], "Launch plan");
  let filtered = mail.ok(
    "mail_search_messages",
    json!({ "from": "rbrooks", "has_attachment": true }),
  );
  assert_eq!(filtered["messages"].as_array().unwrap().len(), 2);
  let zoneless = mail.error("mail_search_messages", json!({ "after": "2026-11-28T00:00:00" }));
  assert_eq!(zoneless["code"], "invalid_arguments");
  assert!(zoneless["message"].as_str().unwrap().contains("time_zone"));
  let dated = mail.ok(
    "mail_search_messages",
    json!({ "after": "2026-11-04", "before": "2026-11-05T00:00:00", "time_zone": "UTC" }),
  );
  assert_eq!(dated["messages"][0]["subject"], "Lunch");
  assert_eq!(dated["messages"].as_array().unwrap().len(), 1);
  let finances = mail.ok("mail_list_threads", json!({ "mailbox": " finances " }));
  assert_eq!(finances["total"], 0);

  let text = mail.ok("mail_get_attachment", json!({ "attachment_identifier": attachment_id }));
  assert!(text["content"].as_str().unwrap().contains("zephyrine"));

  let across = mail.ok("abridge_search_items", json!({ "query": "tacos", "stores": ["mail"] }));
  let order_hit = mail.ok(
    "abridge_search_items",
    json!({ "query": "us691283", "stores": ["mail"] }),
  );
  assert_eq!(order_hit["items"][0]["attachment_count"], 2);
  let by_message = mail.ok(
    "mail_get_thread",
    json!({ "message_identifier": order_hit["items"][0]["message_identifier"] }),
  );
  assert_eq!(
    by_message["subject"], "Your order",
    "message_identifier alone reads its thread"
  );
  assert!(by_message.get("omitted_messages").is_none());
  let one = mail.ok(
    "mail_get_message",
    json!({ "thread_identifier": order_hit["items"][0]["thread_identifier"] }),
  );
  assert_eq!(one["subject"], "Your order");
  let many = mail.error("mail_get_message", json!({ "thread_identifier": thread_id }));
  assert!(many["message"].as_str().unwrap().contains(&reply_id));
  assert_eq!(across["items"][0]["store"], "mail");
  assert_eq!(across["items"][0]["title"], "Lunch");
  assert_eq!(across["items"][0]["mailbox"], "INBOX");

  // Writes: drafts, sending, flags, moves, trash.
  let draft = mail.ok(
    "mail_create_draft",
    json!({ "to": "Riley Brooks <rbrooks@example.com>; jpark@example.com", "subject": "Agenda", "body": "**Items** below" }),
  );
  let draft_id = draft["message_identifier"]
    .as_str()
    .expect("draft identifier")
    .to_owned();
  let sent = mail.ok("mail_send_draft", json!({ "message_identifier": draft_id }));
  assert_eq!(sent["status"], "sent");
  let reply_sent = mail.ok(
    "mail_send_message",
    json!({ "reply_to_message_identifier": reply_id, "body": "See you then." }),
  );
  assert_eq!(reply_sent["status"], "sent");
  let outbox = mail.fake.sent();
  assert_eq!(outbox.len(), 2);
  assert!(
    outbox[1]
      .recipients
      .iter()
      .any(|recipient| recipient == "rbrooks@example.com")
  );

  let second = mail.ok(
    "mail_create_draft",
    json!({ "bcc": ["rbrooks@example.com"], "subject": "Scratch", "body": "x" }),
  );
  let second_id = second["message_identifier"].as_str().unwrap().to_owned();
  let deleted = mail.ok("mail_delete_draft", json!({ "message_identifier": second_id }));
  assert_eq!(deleted["deleted"], second_id.as_str());

  let lunch = list.iter().find(|thread| thread["subject"] == "Lunch").unwrap();
  let lunch_thread = lunch["thread_identifier"].as_str().unwrap().to_owned();
  let updated = mail.ok(
    "mail_update_messages",
    json!({ "thread_identifiers": lunch_thread, "flagged": "true" }),
  );
  assert_eq!(strings(&updated["updated"]).len(), 1);
  let lunch_uid = *mail.fake.uids("INBOX").last().unwrap();
  assert!(
    mail
      .fake
      .flags_of("INBOX", lunch_uid)
      .unwrap()
      .iter()
      .any(|flag| flag == "\\Flagged")
  );

  let moved = mail.ok(
    "mail_move_messages",
    json!({ "thread_identifiers": [lunch_thread], "mailbox": "archive" }),
  );
  assert_eq!(strings(&moved["moved"]).len(), 1);
  let trashed = mail.ok("mail_delete_messages", json!({ "message_identifiers": [reply_id] }));
  assert_eq!(trashed["deletion"], "trash");
  mail.eventually("the reply in Trash", || {
    (!mail.fake.uids("Trash").is_empty()).then_some(())
  });

  mail.assert_no_secrets();
}

#[test]
fn errors_name_choices_and_accounts_refuse_writes() {
  let mail = Mail::start(vec![account("acct0002", "rbrooks@example.com", false)], &ALL_MAIL, seed);
  mail.synced(5);
  let threads = mail.ok("mail_list_threads", json!({}));
  let thread = threads["threads"][0]["thread_identifier"].as_str().unwrap().to_owned();

  let refused = mail.error(
    "mail_update_messages",
    json!({ "thread_identifiers": [thread], "read": true }),
  );
  assert_eq!(refused["code"], "account_write_disabled");
  let unsent = mail.error(
    "mail_send_message",
    json!({ "to": ["jpark@example.com"], "subject": "Hi", "body": "Hello" }),
  );
  assert_eq!(unsent["code"], "account_send_disabled");
  assert!(mail.fake.sent().is_empty());

  let mailbox = mail.error("mail_list_threads", json!({ "mailbox": "Receipts" }));
  assert_eq!(mailbox["code"], "mailbox_not_found");
  assert!(mailbox["message"].as_str().unwrap().contains("archive"));
  let identifier = mail.error("mail_get_message", json!({ "message_identifier": thread }));
  assert_eq!(identifier["code"], "invalid_identifier");
  let missing = mail.error(
    "mail_get_attachment",
    json!({ "attachment_identifier": "acct0002.f999999" }),
  );
  assert_eq!(missing["code"], "attachment_not_found");
  let text = missing["message"].as_str().unwrap();
  assert!(text.contains("acct0002.f999999") && !text.contains("row id"), "{text}");
  let unknown = mail.error("mail_list_threads", json!({ "folder": "inbox" }));
  assert_eq!(unknown["code"], "invalid_arguments");
  let account = mail.error("mail_list_threads", json!({ "account": "nobody@example.com" }));
  assert_eq!(account["code"], "account_not_found");
  let compose = mail.error(
    "mail_create_draft",
    json!({ "reply_to_message_identifier": "acct0002.m1", "subject": "x", "body": "y" }),
  );
  assert_eq!(compose["code"], "invalid_arguments");
  mail.assert_no_secrets();
}

#[test]
fn list_accounts_reports_label_and_sender_name() {
  let mut config = account("acct0001", "jpark@example.com", true);
  config.display_name = "Personal".into();
  let mail = Mail::start(vec![config], &ALL_MAIL, |fake| {
    fake.add_message(
      "Sent",
      &message(
        "mine",
        "Jordan A Park <jpark@example.com>",
        "Notes",
        "Here are the notes.",
        5,
      ),
      &["\\Seen"],
    );
  });
  mail.synced(1);
  let accounts = mail.ok("mail_list_accounts", json!({}));
  let first = &accounts["accounts"][0];
  assert_eq!(first["display_name"], "Personal");
  assert_eq!(first["sender_name"], "Jordan A Park");
}

#[test]
fn bulk_writes_select_by_search_over_http() {
  let mail = Mail::start(vec![account("acct0001", "jpark@example.com", true)], &ALL_MAIL, seed);
  mail.synced(5);
  let dry = mail.ok(
    "mail_delete_messages",
    json!({ "search": { "from": "riley", "query": "launch" }, "dry_run": true }),
  );
  assert_eq!(dry["dry_run"], true);
  assert!(dry["matched"].as_u64().unwrap() >= 1, "{dry}");
  assert_eq!(
    dry["message_identifiers"].as_array().unwrap().len(),
    dry["matched"].as_u64().unwrap() as usize
  );
  let empty = mail.error("mail_delete_messages", json!({ "search": { "subject": "!!!" } }));
  assert_eq!(empty["code"], "invalid_arguments");
  assert_eq!(mail.fake.uids("Trash").len(), 0, "a dry run changes nothing");
  let refused = mail.error("mail_delete_messages", json!({ "search": { "mailbox": "inbox" } }));
  assert_eq!(refused["code"], "invalid_arguments");
  let unknown = mail.error(
    "mail_move_messages",
    json!({ "search": { "sender": "riley" }, "mailbox": "archive" }),
  );
  assert_eq!(
    unknown["code"], "invalid_arguments",
    "the search object is validated against its schema"
  );
  let deleted = mail.ok("mail_delete_messages", json!({ "search": { "query": "lunch" } }));
  assert_eq!(deleted["deleted"], 1, "{deleted}");
  let undo = &deleted["undo"];
  assert_eq!(
    undo["arguments"]["message_identifiers"],
    json!([deleted["sample"][0]["message_identifier"]])
  );
  let restored = mail.ok("mail_move_messages", undo["arguments"].clone());
  assert_eq!(restored["moved"], undo["arguments"]["message_identifiers"]);
  assert!(mail.fake.uids("Trash").is_empty());
}
