//! Sync visibility and counting: `sync_note` phases on every list, one store counter, newest-first ordering of
//! sender-only matches, trashed drafts left out of threads, and the search candidate cap.

use std::sync::Arc;

use abridge_mail_store::{MailboxRole, StoreStats};
use serde_json::{Value, json};

use super::fixture::{Harness, JORDAN, RILEY, message, tuning};
use crate::config::{ProviderRequest, ProviderResponse};
use crate::mail::fake::FakeServer;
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

fn call(mail: &MailRuntime, operation: &str, arguments: Value) -> Value {
  crate::mail::tools::call(mail, operation, &arguments, &NoProvider, false)
    .unwrap()
    .payload
}

fn setup(seed: impl FnOnce(&FakeServer)) -> (Harness, Arc<MailRuntime>) {
  let server = FakeServer::new(true);
  seed(&server);
  let h = Harness::new(server, tuning());
  let mail = MailRuntime::without_sync(vec![h.account.clone()]);
  (h, mail)
}

fn two_messages(server: &FakeServer) {
  server.add("INBOX", &message("lunch", RILEY, "Lunch on Friday", "Noodles?", 9), &[]);
  server.add(
    "INBOX",
    &message("train", RILEY, "Train times", "The 8:15 is late.", 10),
    &[],
  );
}

#[test]
fn notes_name_the_sync_phase() {
  let (h, mail) = setup(two_messages);
  let accounts = call(&mail, "list_accounts", json!({}));
  assert_eq!(
    accounts["accounts"][0]["sync_note"],
    "initial sync starting: no messages are listed yet, so an empty result is not final"
  );
  let empty = call(&mail, "list_threads", json!({}));
  assert!(
    empty["sync_note"]
      .as_str()
      .unwrap()
      .starts_with("initial sync starting")
  );

  let mut session = h.session();
  h.rt
    .block_on(crate::mail::sync::metadata_pass(&h.account, &mut session))
    .unwrap();
  let accounts = call(&mail, "list_accounts", json!({}));
  assert_eq!(
    accounts["accounts"][0]["sync_note"],
    "message list still loading (2 so far); results may be incomplete"
  );
  let searched = call(&mail, "search_messages", json!({ "query": "lunch" }));
  assert!(
    searched["sync_note"]
      .as_str()
      .unwrap()
      .starts_with("message list still loading")
  );
  let loading = call(&mail, "list_threads", json!({ "unread_only": true, "limit": 1 }));
  assert_eq!(
    loading["sync_note"],
    "message list still loading (2 so far); results may be incomplete"
  );

  h.account.status.set_headers_loaded();
  let accounts = call(&mail, "list_accounts", json!({}));
  let note = accounts["accounts"][0]["sync_note"].as_str().unwrap();
  assert!(
    note.starts_with("bodies of 1 of 2"),
    "the listed page's body was fetched: {note}"
  );
  let bodies = call(&mail, "list_threads", json!({ "limit": 1 }));
  assert!(
    bodies["sync_note"].as_str().unwrap().starts_with("bodies of 1 of 2"),
    "{bodies}"
  );
  let filters = call(&mail, "search_messages", json!({ "unread": true }));
  assert!(filters.get("sync_note").is_none());

  h.body_pass(&mut session);
  let done = call(&mail, "list_threads", json!({}));
  assert!(done.get("sync_note").is_none(), "{done}");
  assert!(
    call(&mail, "list_accounts", json!({}))["accounts"][0]
      .get("sync_note")
      .is_none()
  );
}

#[test]
fn counts_come_from_the_store() {
  let (h, mail) = setup(two_messages);
  let mut session = h.session();
  h.full_pass(&mut session);
  h.account.status.set_counts(StoreStats::default());
  let account = &call(&mail, "list_accounts", json!({}))["accounts"][0];
  assert_eq!(account["message_count"], 2);
  assert_eq!(account["bodies_cached_count"], 2);
  assert_eq!(
    mail.statuses()[0].indexed_count,
    2,
    "the FFI status reads the same counter"
  );
}

#[test]
fn newest_lists_sender_only_matches_last() {
  let (h, mail) = setup(|server| {
    server.add(
      "INBOX",
      &message("pkg", RILEY, "Your package", "Out for delivery today.", 10),
      &[],
    );
    for day in [11, 12] {
      server.add(
        "INBOX",
        &message(
          &format!("usps{day}"),
          "USPS Informed Delivery <digest@usps.example.com>",
          "Your Daily Digest",
          "No mail today.",
          day,
        ),
        &[],
      );
    }
  });
  let mut session = h.session();
  h.full_pass(&mut session);
  let found = call(
    &mail,
    "search_messages",
    json!({ "query": "shipment | delivery", "sort": "newest" }),
  );
  let order: Vec<&str> = found["messages"]
    .as_array()
    .unwrap()
    .iter()
    .map(|hit| hit["date"].as_str().unwrap())
    .collect();
  assert_eq!(found["messages"][0]["subject"], "Your package", "{found}");
  assert_eq!(order.len(), 3);
  assert!(order[1] > order[2], "sender-only hits follow, newest first");
  let from = call(
    &mail,
    "search_messages",
    json!({ "from": "delivery", "sort": "newest" }),
  );
  assert_eq!(from["messages"].as_array().unwrap().len(), 2);
}

#[test]
fn trashed_drafts_stay_out_of_threads() {
  let draft = format!(
    "Message-ID: <draft@example.com>\nIn-Reply-To: <lunch@example.com>\nReferences: <lunch@example.com>\nDate: 09 Nov 2026 11:00:00 +0000\nFrom: {JORDAN}\nTo: {RILEY}\nSubject: Re: Lunch on Friday\nMIME-Version: 1.0\nContent-Type: text/plain; charset=utf-8\n\nDraft that was thrown away.\n"
  );
  let sent = format!(
    "Message-ID: <sent@example.com>\nIn-Reply-To: <lunch@example.com>\nReferences: <lunch@example.com>\nDate: 09 Nov 2026 11:02:00 +0000\nFrom: {JORDAN}\nTo: {RILEY}\nSubject: Re: Lunch on Friday\nMIME-Version: 1.0\nContent-Type: text/plain; charset=utf-8\n\nNoodles it is.\n"
  );
  let (h, mail) = setup(|server| {
    server.add("INBOX", &message("lunch", RILEY, "Lunch on Friday", "Noodles?", 9), &[]);
    server.add("Sent", &sent, &["\\Seen"]);
    server.add("Trash", &draft, &["\\Seen", "\\Draft"]);
  });
  let mut session = h.session();
  h.full_pass(&mut session);
  let inbox = h.mailbox(MailboxRole::Inbox);
  let row = h.read(|s| s.message_at(inbox.id, 1)).unwrap();
  let thread_id = h.read(|s| s.message(row)).unwrap().thread_id;
  let thread = format!("acct0001.t{thread_id}");
  let read = call(&mail, "get_thread", json!({ "thread_identifier": thread }));
  let bodies: Vec<String> = read["messages"]
    .as_array()
    .unwrap()
    .iter()
    .map(|message| message["body"].as_str().unwrap_or_default().to_owned())
    .collect();
  assert_eq!(bodies.len(), 2, "{read}");
  assert!(bodies.iter().all(|body| !body.contains("thrown away")));
  let listed = call(&mail, "list_threads", json!({}));
  assert_eq!(listed["threads"][0]["message_count"], 2, "{listed}");
  let trash = call(&mail, "list_threads", json!({ "mailbox": "trash" }));
  assert_eq!(trash["threads"].as_array().unwrap().len(), 1, "trash still lists it");
}

#[test]
fn capped_totals_are_flagged() {
  let (h, mail) = setup(|server| {
    for n in 0..505 {
      server.add(
        "INBOX",
        &message(&format!("r{n}"), RILEY, &format!("Receipt {n}"), "Thanks.", 1 + n % 28),
        &["\\Seen"],
      );
    }
    server.add("INBOX", &message("one", RILEY, "Odd invoice", "Once.", 2), &[]);
  });
  let mut session = h.session();
  h.full_pass_metadata_only(&mut session);
  let broad = call(&mail, "search_messages", json!({ "query": "receipt" }));
  assert_eq!(broad["total_capped"], true, "{}", broad["total"]);
  let narrow = call(&mail, "search_messages", json!({ "query": "invoice" }));
  assert!(narrow.get("total_capped").is_none());
  assert_eq!(narrow["total"], 1);
}
