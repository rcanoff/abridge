//! Sender, recipient, and subject filters, the `everywhere` scope, compact cards, and what zero-match and bulk
//! answers carry (top senders, other senders, the selection hint, the sync note).

use std::sync::Arc;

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

const SUPPORT: &str = "Apple Support <support@apple.example.com>";
const CARD: &str = "Apple Card Support <card@applecard.example.com>";

struct Env {
  h: Harness,
  mail: Arc<MailRuntime>,
}

impl Env {
  fn call(&self, operation: &str, arguments: Value) -> Result<Value, MailError> {
    crate::mail::tools::call(&self.mail, operation, &arguments, &NoProvider, false, None).map(|output| output.payload)
  }

  fn ok(&self, operation: &str, arguments: Value) -> Value {
    self.call(operation, arguments).unwrap()
  }
}

fn subjects(list: &Value, key: &str) -> Vec<String> {
  list[key]
    .as_array()
    .unwrap()
    .iter()
    .map(|card| card["subject"].as_str().unwrap().to_owned())
    .collect()
}

/// `loaded`: whether the first message-list load counts as finished.
fn env(loaded: bool, seed: impl FnOnce(&FakeServer)) -> Env {
  let server = FakeServer::new(true);
  server.change(|state| {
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
  if loaded {
    h.full_pass(&mut session);
  } else {
    h.rt
      .block_on(crate::mail::sync::metadata_pass(&h.account, &mut session))
      .unwrap();
  }
  let mail = MailRuntime::without_sync(vec![h.account.clone()]);
  Env { h, mail }
}

fn apple(server: &FakeServer) {
  server.add(
    "INBOX",
    &message("s1", SUPPORT, "Your repair is ready", "Pick it up.", 3),
    &[],
  );
  server.add(
    "INBOX",
    &message("s2", SUPPORT, "Your receipt", "Thanks for your order.", 4),
    &[],
  );
  server.add("INBOX", &message("c1", CARD, "Payment received", "Thanks.", 5), &[]);
  server.add(
    "INBOX",
    &message("w1", SUPPORT, "Warranty letter", "Keep your receipt for claims.", 6),
    &[],
  );
  server.add("INBOX", &message("r1", RILEY, "Lunch on Friday", "Noodles?", 7), &[]);
  server.add("Junk", &message("j1", RILEY, "Today's prize", "Claim it.", 8), &[]);
}

#[test]
fn senders_match_by_phrase_address_or_domain() {
  let env = env(true, apple);
  let phrase = env.ok("search_messages", json!({ "from": "Apple Support" }));
  assert_eq!(phrase["total"], 3, "{phrase}");
  assert!(!subjects(&phrase, "messages").contains(&"Payment received".to_owned()));
  let domain = env.ok("search_messages", json!({ "from": "@applecard.example.com" }));
  assert_eq!(subjects(&domain, "messages"), ["Payment received"]);
  let bare_domain = env.ok("search_messages", json!({ "from": "apple.example.com" }));
  assert_eq!(bare_domain["total"], 3);
  let address = env.ok("search_messages", json!({ "from": "RBrooks@example.com" }));
  assert_eq!(subjects(&address, "messages"), ["Lunch on Friday"]);
  let word = env.ok("search_messages", json!({ "from": "apple" }));
  assert_eq!(word["total"], 4, "one word still matches every Apple sender");
  let threads = env.ok("list_threads", json!({ "from": "Apple Support" }));
  assert_eq!(threads["total"], 3);
}

#[test]
fn subject_filters_skip_body_mentions() {
  let env = env(true, apple);
  let receipts = env.ok(
    "search_messages",
    json!({ "subject": "receipt", "from": "Apple Support", "sort": "newest" }),
  );
  assert_eq!(subjects(&receipts, "messages"), ["Your receipt"], "{receipts}");
  let threads = env.ok("list_threads", json!({ "subject": "repair" }));
  assert_eq!(subjects(&threads, "threads"), ["Your repair is ready"]);
  let selected = env.ok(
    "delete_messages",
    json!({ "search": { "subject": "receipt" }, "dry_run": true }),
  );
  assert_eq!(selected["matched"], 1, "subject narrows a bulk selection");
}

#[test]
fn everywhere_includes_junk_and_cards_trim_scope_keys() {
  let env = env(true, apple);
  let today = |mailbox: &str| {
    env.ok(
      "list_threads",
      json!({ "mailbox": mailbox, "after": "2026-11-08", "time_zone": "UTC" }),
    )
  };
  assert!(subjects(&today("all"), "threads").is_empty());
  let everywhere = today("everywhere");
  assert_eq!(subjects(&everywhere, "threads"), ["Today's prize"]);
  assert_eq!(everywhere["threads"][0]["mailboxes"][0]["role"], "junk");
  let inbox = env.ok("list_threads", json!({}));
  let card = &inbox["threads"][0];
  assert!(card.get("account").is_none(), "one account: no account key");
  assert!(card.get("mailboxes").is_none(), "one mailbox asked: no mailboxes key");
  assert!(card.get("snippet").is_some());
}

#[test]
fn compact_cards_are_small() {
  let env = env(true, apple);
  let compact = env.ok("list_threads", json!({ "compact": true, "limit": 150 }));
  let card = &compact["threads"][0];
  for absent in ["snippet", "attachments", "participants", "account"] {
    assert!(card.get(absent).is_none(), "{absent} in {card}");
  }
  assert_eq!(card["from"], RILEY);
  assert!(card["thread_identifier"].is_string() && card["last_date"].is_string());
  let full = env.ok("list_threads", json!({}));
  assert!(compact.to_string().len() < full.to_string().len());
  let hits = env.ok("search_messages", json!({ "from": "apple", "compact": true }));
  let hit = &hits["messages"][0];
  assert!(hit.get("snippet").is_none() && hit.get("attachments").is_none());
  assert!(hit["from"].is_string());
}

#[test]
fn zero_matches_name_the_senders_in_scope() {
  let env = env(true, apple);
  let none = env.ok("search_messages", json!({ "from": "verizon" }));
  assert_eq!(none["total"], 0);
  assert_eq!(none["senders_in_scope"][0]["sender"], SUPPORT, "{none}");
  assert_eq!(none["senders_in_scope"][0]["count"], 3);
  let unfiltered = env.ok("search_messages", json!({ "subject": "nothing like this" }));
  assert!(
    unfiltered.get("senders_in_scope").is_none(),
    "only from/to searches list senders"
  );
  let error = env
    .call(
      "delete_messages",
      json!({ "search": { "from": "verizon", "mailbox": "inbox" } }),
    )
    .unwrap_err();
  assert_eq!(error.code, "nothing_matched");
  let details = error.details.clone().unwrap();
  assert!(details["senders_in_scope"].as_array().unwrap().len() >= 3);
  let text = error.json_text();
  assert!(text.contains("senders_in_scope") && text.contains("not matches"));
  let bare = env
    .call(
      "delete_messages",
      json!({ "search": { "subject": "nothing like this" } }),
    )
    .unwrap_err();
  assert!(bare.details.is_none());
}

#[test]
fn sender_counts_sum_to_matched() {
  let env = env(true, |server| {
    for n in 0..12_u32 {
      server.add(
        "INBOX",
        &message(
          &format!("n{n}"),
          &format!("Shop {n} <shop{n}@store.example.com>"),
          "Your order",
          "Thanks.",
          1 + n,
        ),
        &[],
      );
    }
  });
  let dry = env.ok(
    "delete_messages",
    json!({ "search": { "from": "store.example.com" }, "dry_run": true }),
  );
  assert_eq!(dry["matched"], 12);
  let listed: u64 = dry["by_sender"]
    .as_array()
    .unwrap()
    .iter()
    .map(|entry| entry["count"].as_u64().unwrap())
    .sum();
  assert_eq!(listed + dry["other_senders"].as_u64().unwrap(), 12, "{dry}");
}

#[test]
fn bulk_answers_carry_the_sync_note_while_loading() {
  let env = env(false, apple);
  let dry = env.ok(
    "delete_messages",
    json!({ "search": { "from": "Apple Support" }, "dry_run": true }),
  );
  assert!(
    dry["sync_note"]
      .as_str()
      .unwrap()
      .starts_with("message list still loading"),
    "{dry}"
  );
  let by_ids = env.ok(
    "update_messages",
    json!({ "message_identifiers": [format!("acct0001.m{}", env.h.row(abridge_mail_store::MailboxRole::Inbox, 1).unwrap())], "read": true }),
  );
  assert!(by_ids.get("sync_note").is_none(), "identifier selections need no note");
}

#[test]
fn deleted_messages_are_not_readable() {
  let env = env(true, apple);
  let draft = env.ok(
    "create_draft",
    json!({ "to": [RILEY], "subject": "Plans", "body": "Friday?" }),
  );
  let message = draft["message_identifier"].as_str().unwrap().to_owned();
  let thread = draft["thread_identifier"].as_str().unwrap().to_owned();
  env.ok("delete_draft", json!({ "message_identifier": message }));
  let read = env
    .call("get_message", json!({ "message_identifier": message }))
    .unwrap_err();
  assert_eq!(read.code, "message_not_found");
  assert!(read.message.contains("deleted"), "{}", read.message);
  let by_message = env
    .call("get_thread", json!({ "message_identifier": message }))
    .unwrap_err();
  assert_eq!(by_message.code, "message_not_found");
  let by_thread = env
    .call("get_thread", json!({ "thread_identifier": thread }))
    .unwrap_err();
  assert_eq!(by_thread.code, "thread_not_found");
}

#[test]
fn flags_follow_the_listed_mailbox() {
  let note = format!(
    "Message-ID: <self@example.com>\nDate: 09 Nov 2026 10:00:00 +0000\nFrom: {JORDAN}\nTo: {JORDAN}\nSubject: Note to self\nMIME-Version: 1.0\nContent-Type: text/plain; charset=utf-8\n\nBuy milk.\n"
  );
  let sent_only = format!(
    "Message-ID: <sent-only@example.com>\nDate: 10 Nov 2026 10:00:00 +0000\nFrom: {JORDAN}\nTo: {RILEY}\nSubject: Sent only\nMIME-Version: 1.0\nContent-Type: text/plain; charset=utf-8\n\nSee you.\n"
  );
  let env = env(true, |server| {
    server.add("INBOX", &note, &[]);
    server.add("Sent", &note, &["\\Seen"]);
    server.add("Sent", &sent_only, &["\\Seen"]);
  });
  let sent = env.ok(
    "search_messages",
    json!({ "mailbox": "sent", "from": "jpark@example.com", "subject": "self" }),
  );
  assert_eq!(sent["total"], 1, "{sent}");
  assert!(
    sent["messages"][0].get("unread").is_none(),
    "the Sent copy is read: {sent}"
  );
  let both = env.ok(
    "search_messages",
    json!({ "from": "jpark@example.com", "subject": "self" }),
  );
  assert_eq!(both["messages"][0]["unread"], true, "the Inbox copy is not: {both}");
  let sent_threads = env.ok("list_threads", json!({ "mailbox": "sent" }));
  let self_card = sent_threads["threads"]
    .as_array()
    .unwrap()
    .iter()
    .find(|card| card["subject"] == "Note to self")
    .unwrap();
  assert!(self_card.get("unread_count").is_none(), "{self_card}");
  let filtered = env.ok(
    "list_threads",
    json!({ "mailbox": "sent", "subject": "\"Note to self\"" }),
  );
  assert_eq!(filtered["threads"].as_array().unwrap().len(), 1, "{filtered}");
  assert!(filtered["threads"][0].get("unread_count").is_none(), "{filtered}");
  let inbox = env.ok(
    "list_threads",
    json!({ "mailbox": "inbox", "subject": "\"Note to self\"" }),
  );
  assert_eq!(inbox["threads"][0]["unread_count"], 1, "{inbox}");
  for arguments in [
    json!({ "mailbox": "sent", "unread_only": true }),
    json!({ "mailbox": "sent", "unread_only": true, "subject": "\"Note to self\"" }),
  ] {
    let unread = env.ok("list_threads", arguments.clone());
    assert!(
      !subjects(&unread, "threads").contains(&"Note to self".to_owned()),
      "{arguments}: {unread}"
    );
  }
  let all = env.ok("list_threads", json!({ "mailbox": "all" }));
  let card = all["threads"]
    .as_array()
    .unwrap()
    .iter()
    .find(|card| card["subject"] == "Sent only")
    .unwrap();
  assert!(card.get("unread_count").is_none(), "only a read Sent copy: {card}");
}

#[test]
fn self_sent_mail_says_an_inbox_copy_is_expected() {
  let env = env(true, apple);
  let sent = env.ok(
    "send_message",
    json!({ "to": [JORDAN], "subject": "Reminder", "body": "Renew the passport." }),
  );
  assert_eq!(sent["inbox_copy"], true);
  let other = env.ok(
    "send_message",
    json!({ "to": [RILEY], "subject": "Lunch", "body": "Friday?" }),
  );
  assert!(other.get("inbox_copy").is_none());
  let dry = env.ok(
    "delete_messages",
    json!({ "search": { "from": "Apple Support" }, "dry_run": true }),
  );
  assert_eq!(dry["other_senders"], 0, "present even when every sender is listed");
}
