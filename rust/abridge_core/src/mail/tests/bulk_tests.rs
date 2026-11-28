//! Bulk management and compose additions against the fake server with iCloud's mailbox names (`Deleted Messages`,
//! `Junk`): search selections, dry runs, the narrowing rule, the cap, undo, `create_mailbox`, attached messages
//! and files, replying to a thread, and the attachment size limit.

use std::sync::Arc;

use abridge_mail_store::MailboxRole;
use serde_json::{Value, json};

use super::fixture::{Harness, JORDAN, RILEY, message, tuning};
use crate::config::{ProviderRequest, ProviderResponse};
use crate::mail::error::MailError;
use crate::mail::fake::{FakeMailbox, FakeServer};
use crate::mail::runtime::MailRuntime;
use crate::providers::ProviderBridge;

struct NoProvider;

impl ProviderBridge for NoProvider {
  fn call_provider(&self, _request: ProviderRequest) -> ProviderResponse {
    ProviderResponse {
      ok: false,
      payload_json: "{}".into(),
      error_json: None,
    }
  }
}

const VERIZON: &str = "Verizon Wireless <bill@verizon.example.com>";
const PRIZE: &str = "Prize Desk <winner@prize.example.net>";

struct Env {
  h: Harness,
  mail: Arc<MailRuntime>,
}

impl Env {
  fn call(&self, operation: &str, arguments: Value) -> Result<Value, MailError> {
    crate::mail::tools::call(&self.mail, operation, &arguments, &NoProvider, false).map(|output| output.payload)
  }

  fn ok(&self, operation: &str, arguments: Value) -> Value {
    self.call(operation, arguments).unwrap()
  }

  fn count(&self, mailbox: &str) -> usize {
    self.h.server.uids(mailbox).len()
  }

  fn inbox_id(&self, uid: u32) -> String {
    format!("acct0001.m{}", self.h.row(MailboxRole::Inbox, uid).unwrap())
  }
}

/// iCloud's names: Trash is `Deleted Messages`, spam is `Junk`.
fn env(seed: impl FnOnce(&FakeServer)) -> Env {
  let server = FakeServer::new(true);
  server.change(|state| {
    if let Some(trash) = state.mailbox_mut("Trash") {
      trash.name = "Deleted Messages".to_owned();
    }
    state.mailboxes.push(FakeMailbox {
      name: "Junk".to_owned(),
      attributes: vec!["\\HasNoChildren".to_owned(), "\\Junk".to_owned()],
      uidvalidity: 600,
      uidnext: 1,
      highestmodseq: 1,
      messages: Vec::new(),
      expunged: Vec::new(),
    });
  });
  seed(&server);
  let h = Harness::new(server, tuning());
  let mut session = h.session();
  h.full_pass(&mut session);
  let mail = MailRuntime::without_sync(vec![h.account.clone()]);
  Env { h, mail }
}

fn inbox(server: &FakeServer) {
  server.add(
    "INBOX",
    &message("v1", VERIZON, "Your bill is ready", "Amount due: 80.", 3),
    &[],
  );
  server.add(
    "INBOX",
    &message("v2", VERIZON, "Autopay scheduled", "We will charge 80.", 5),
    &[],
  );
  server.add("INBOX", &message("p1", PRIZE, "You won a cruise", "Claim now.", 6), &[]);
  server.add("INBOX", &message("lunch", RILEY, "Lunch on Friday", "Noodles?", 7), &[]);
}

#[test]
fn delete_all_from_a_sender_then_recover_from_trash() {
  let env = env(inbox);
  let dry = env.ok(
    "delete_messages",
    json!({ "search": { "from": "verizon" }, "dry_run": true }),
  );
  assert_eq!(dry["dry_run"], true);
  assert_eq!(dry["matched"], 2);
  assert_eq!(dry["would_be_deleted"], 2);
  assert_eq!(dry["by_sender"][0]["count"], 2);
  assert_eq!(env.count("INBOX"), 4, "a dry run changes nothing");

  let deleted = env.ok("delete_messages", json!({ "search": { "from": "verizon" } }));
  assert_eq!(deleted["deleted"], 2, "{deleted}");
  assert_eq!(deleted["deletion"], "trash");
  assert_eq!(deleted["sample"].as_array().unwrap().len(), 2);
  assert_eq!(deleted["date_range"]["oldest"], "2026-11-03T10:00:00Z");
  assert_eq!(env.count("Deleted Messages"), 2);
  let undo = &deleted["undo"];
  assert_eq!(undo["tool"], "mail_move_messages");
  assert_eq!(undo["arguments"]["search"]["mailbox"], "trash");
  assert_eq!(undo["arguments"]["mailbox"], "INBOX");

  let restored = env.ok("move_messages", undo["arguments"].clone());
  assert_eq!(restored["moved"], 2, "{restored}");
  assert_eq!(env.count("Deleted Messages"), 0);
  assert_eq!(env.count("INBOX"), 4);
}

#[test]
fn spam_review_moves_threads_both_ways() {
  let env = env(inbox);
  let cards = env.ok("list_threads", json!({}));
  let prize = cards["threads"]
    .as_array()
    .unwrap()
    .iter()
    .find(|card| card["subject"] == "You won a cruise")
    .unwrap()
    .clone();
  assert_eq!(prize["from"], PRIZE);
  let moved = env.ok(
    "move_messages",
    json!({ "thread_identifiers": [prize["thread_identifier"]], "mailbox": "junk" }),
  );
  assert_eq!(moved["moved"].as_array().unwrap().len(), 1, "{moved}");
  assert!(
    moved["junk_note"]
      .as_str()
      .unwrap()
      .contains("tells the mail provider it is spam")
  );
  assert_eq!(env.count("Junk"), 1);
  let back = env.ok(
    "move_messages",
    json!({ "search": { "mailbox": "junk", "query": "cruise" }, "mailbox": "inbox" }),
  );
  assert_eq!(back["moved"], 1, "{back}");
  assert_eq!(env.count("Junk"), 0);
  assert!(back.get("junk_note").is_none(), "moving out of junk is not into it");
}

#[test]
fn search_selection_must_narrow_and_one_way_only() {
  let env = env(inbox);
  let unbounded = env
    .call("delete_messages", json!({ "search": { "mailbox": "inbox" } }))
    .unwrap_err();
  assert_eq!(unbounded.code, "invalid_arguments");
  assert!(unbounded.message.contains("narrow") && unbounded.message.contains("nothing was changed"));
  let both = env
    .call(
      "delete_messages",
      json!({ "search": { "from": "verizon" }, "message_identifiers": [env.inbox_id(1)] }),
    )
    .unwrap_err();
  assert_eq!(both.code, "invalid_arguments");
  assert_eq!(env.count("INBOX"), 4);
  let none = env
    .call("delete_messages", json!({ "search": { "from": "nobody-here" } }))
    .unwrap_err();
  assert_eq!(none.code, "nothing_matched");
}

#[test]
fn updates_by_search_report_counts_and_undo() {
  let env = env(inbox);
  let updated = env.ok(
    "update_messages",
    json!({ "search": { "from": "verizon" }, "read": true }),
  );
  assert_eq!(updated["updated"], 2);
  assert_eq!(updated["undo"]["tool"], "mail_update_messages");
  assert_eq!(updated["undo"]["arguments"]["read"], false);
  assert!(
    env
      .h
      .server
      .flags_of("INBOX", 1)
      .unwrap()
      .contains(&"\\Seen".to_owned())
  );
}

#[test]
fn move_creates_a_missing_mailbox_on_request() {
  let env = env(inbox);
  let missing = env
    .call(
      "move_messages",
      json!({ "message_identifiers": [env.inbox_id(4)], "mailbox": "Friends/Lunch" }),
    )
    .unwrap_err();
  assert_eq!(missing.code, "mailbox_not_found");
  let created = env.ok(
    "move_messages",
    json!({ "message_identifiers": [env.inbox_id(4)], "mailbox": "Friends/Lunch", "create_mailbox": true }),
  );
  assert_eq!(created["moved"].as_array().unwrap().len(), 1, "{created}");
  assert_eq!(env.count("Friends/Lunch"), 1);
}

#[test]
fn large_selections_are_capped_with_remaining() {
  let selection = crate::mail::tools::selection::SELECTION_CAP;
  let env = env(|server| {
    for n in 0..(selection + 3) {
      server.add(
        "INBOX",
        &message(
          &format!("n{n}"),
          VERIZON,
          &format!("Notice {n}"),
          "x",
          1 + (n % 28) as u32,
        ),
        &[],
      );
    }
  });
  let dry = env.ok(
    "delete_messages",
    json!({ "search": { "from": "verizon" }, "dry_run": true }),
  );
  assert_eq!(dry["matched"], selection + 3);
  assert_eq!(dry["would_be_deleted"], selection);
  assert_eq!(dry["selection_capped"], true);
  assert_eq!(dry["remaining"], 3);
  assert!(dry["selection_hint"].as_str().unwrap().contains("repeat the same call"));
}

#[test]
fn compose_attaches_messages_and_files_and_replies_to_threads() {
  let with_file = format!(
    "Message-ID: <files@example.com>\r\nDate: 08 Nov 2026 10:00:00 +0000\r\nFrom: {RILEY}\r\nTo: {JORDAN}\r\nSubject: Trip notes\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b1\"\r\n\r\n--b1\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nAttached.\r\n--b1\r\nContent-Type: text/plain; name=\"packing-list.txt\"\r\nContent-Disposition: attachment; filename=\"packing-list.txt\"\r\n\r\nTent, stove, map.\r\n--b1--\r\n"
  );
  let mine = format!(
    "Message-ID: <mine@example.com>\r\nIn-Reply-To: <lunch@example.com>\r\nReferences: <lunch@example.com>\r\nDate: 08 Nov 2026 12:00:00 +0000\r\nFrom: {JORDAN}\r\nTo: {RILEY}\r\nSubject: Re: Lunch on Friday\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nSure.\r\n"
  );
  let env = env(|server| {
    inbox(server);
    server.add("INBOX", &with_file, &[]);
    server.add("Sent", &mine, &["\\Seen"]);
  });
  let file = {
    let row = env.h.row(MailboxRole::Inbox, 5).unwrap();
    let detail = env.h.read(|s| s.message(row)).unwrap();
    format!("acct0001.f{}", detail.attachments[0].id)
  };
  let draft = env.ok(
    "create_draft",
    json!({
      "to": ["Lawyer <counsel@example.com>"],
      "subject": "Records",
      "body": "Attached as requested.",
      "attach_message_identifiers": [env.inbox_id(1)],
      "attach_attachment_identifiers": [file],
    }),
  );
  assert!(draft["review_hint"].as_str().unwrap().contains("mail_send_draft"));
  let raw = {
    let state = env.h.server.state();
    let drafts = state.mailboxes.iter().find(|m| m.name == "Drafts").unwrap();
    String::from_utf8_lossy(&drafts.messages[0].raw).into_owned()
  };
  assert!(
    raw.contains("message/rfc822") && raw.contains("Your bill is ready.eml"),
    "{raw}"
  );
  assert!(raw.contains("packing-list.txt"));

  let lunch_row = env.h.row(MailboxRole::Inbox, 4).unwrap();
  let thread = env.h.read(|s| s.message(lunch_row)).unwrap().thread_id;
  env.ok(
    "create_draft",
    json!({ "reply_to_thread_identifier": format!("acct0001.t{thread}"), "body": "Friday at noon." }),
  );
  let reply = {
    let state = env.h.server.state();
    let drafts = state.mailboxes.iter().find(|m| m.name == "Drafts").unwrap();
    String::from_utf8_lossy(&drafts.messages[1].raw).into_owned()
  };
  assert!(
    reply.contains("In-Reply-To: <lunch@example.com>"),
    "answers Riley, not my own reply: {reply}"
  );
  assert!(reply.contains("rbrooks@example.com"));
}

#[test]
fn oversized_attachments_name_sizes_and_the_limit() {
  let env = env(inbox);
  let dir = tempfile::tempdir().unwrap();
  let paths: Vec<String> = (0..2)
    .map(|n| {
      let path = dir.path().join(format!("scan{n}.bin"));
      std::fs::write(&path, vec![7_u8; 10 * 1024 * 1024]).unwrap();
      path.to_str().unwrap().to_owned()
    })
    .collect();
  let error = env
    .call(
      "create_draft",
      json!({ "to": [RILEY], "subject": "Scans", "body": "x", "attachment_paths": paths }),
    )
    .unwrap_err();
  assert_eq!(error.code, "attachments_too_large");
  assert!(
    error.message.contains("20.0 MiB") && error.message.contains("18.0 MiB"),
    "{}",
    error.message
  );
  assert!(error.message.contains("several messages"));
  assert_eq!(env.count("Drafts"), 0);
}
