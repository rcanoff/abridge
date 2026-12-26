//! The tool layer on a Gmail account (fake server in Gmail mode): `archive` as All Mail without INBOX, `all_mail`,
//! All Mail left out of card mailboxes when a message has another label, archiving by removing INBOX, group
//! senders in `participants`, and the server-filed Sent copy.

use std::sync::Arc;

use abridge_mail_store::MailboxRole;
use serde_json::{Value, json};

use super::fixture::{Harness, JORDAN, RILEY, message, tuning};
use crate::config::{ProviderRequest, ProviderResponse};
use crate::mail::error::MailError;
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

  fn id_of(&self, subject: &str) -> String {
    let found = self.ok(
      "search_messages",
      json!({ "subject": format!("\"{subject}\""), "mailbox": "everywhere" }),
    );
    found["messages"][0]["message_identifier"].as_str().unwrap().to_owned()
  }
}

fn subjects(list: &Value, key: &str) -> Vec<String> {
  let mut names: Vec<String> = list[key]
    .as_array()
    .unwrap()
    .iter()
    .map(|card| card["subject"].as_str().unwrap().to_owned())
    .collect();
  names.sort();
  names
}

fn group_post(id: &str, name: &str, day: u32) -> String {
  format!(
    "Message-ID: <{id}@example.com>\nIn-Reply-To: <g0@example.com>\nReferences: <g0@example.com>\nDate: {day:02} Nov 2026 10:00:00 +0000\nFrom: {name} <group@lists.example.com>\nTo: {JORDAN}\nSubject: Re: Hiking plans\nMIME-Version: 1.0\nContent-Type: text/plain; charset=utf-8\n\nCount me in.\n"
  )
}

fn env() -> Env {
  let server = FakeServer::gmail();
  server.add_label_mailbox("Work/Clients");
  server.gmail_add(
    &["INBOX"],
    &message("in1", RILEY, "Lunch on Friday", "Noodles?", 9),
    &[],
  );
  server.gmail_add(&[], &message("ar1", RILEY, "Old receipt", "Thanks.", 3), &["\\Seen"]);
  server.gmail_add(
    &["Work/Clients"],
    &message("wk1", RILEY, "Client brief", "Attached.", 5),
    &[],
  );
  let opener = server.gmail_add(
    &[],
    &format!(
      "Message-ID: <g0@example.com>\nDate: 01 Nov 2026 10:00:00 +0000\nFrom: {JORDAN}\nTo: Group <group@lists.example.com>\nSubject: Hiking plans\nMIME-Version: 1.0\nContent-Type: text/plain; charset=utf-8\n\nWho is in?\n"
    ),
    &["\\Seen"],
  );
  let thread = server.gmail_thread_of(opener);
  for (n, name) in ["Avery Lane via Hikers", "Sam Ortiz via Hikers", "Kai Moss via Hikers"]
    .iter()
    .enumerate()
  {
    server.gmail_add_in_thread(
      &[],
      &group_post(&format!("g{}", n + 1), name, 2 + n as u32),
      &["\\Seen"],
      thread,
    );
  }
  let h = Harness::new(server, tuning());
  let mut session = h.session();
  h.full_pass(&mut session);
  let mail = MailRuntime::without_sync(vec![h.account.clone()]);
  Env { h, mail }
}

#[test]
fn archive_means_all_mail_without_inbox() {
  let env = env();
  let archived = env.ok("list_threads", json!({ "mailbox": "archive" }));
  let names = subjects(&archived, "threads");
  assert!(
    names.contains(&"Old receipt".to_owned()) && names.contains(&"Client brief".to_owned()),
    "{names:?}"
  );
  assert!(!names.contains(&"Lunch on Friday".to_owned()));
  let whole = env.ok("list_threads", json!({ "mailbox": "all_mail" }));
  assert!(subjects(&whole, "threads").contains(&"Lunch on Friday".to_owned()));
  let searched = env.ok(
    "search_messages",
    json!({ "mailbox": "archive", "from": "rbrooks@example.com" }),
  );
  assert_eq!(subjects(&searched, "messages"), ["Client brief", "Old receipt"]);
}

#[test]
fn cards_leave_out_all_mail_beside_other_labels() {
  let env = env();
  let all = env.ok("list_threads", json!({ "mailbox": "all" }));
  let card = |subject: &str| {
    all["threads"]
      .as_array()
      .unwrap()
      .iter()
      .find(|card| card["subject"] == subject)
      .unwrap()
      .clone()
  };
  assert_eq!(
    card("Lunch on Friday")["mailboxes"],
    json!([{ "mailbox": "INBOX", "role": "inbox" }])
  );
  assert_eq!(
    card("Client brief")["mailboxes"],
    json!([{ "mailbox": "Work/Clients" }]),
    "a label, without All Mail"
  );
  let only = card("Old receipt")["mailboxes"].clone();
  assert_eq!(only[0]["role"], "all_mail", "{only}");
}

#[test]
fn all_mail_path_and_role_both_archive_inbox() {
  for destination in ["all_mail", "[Gmail]/All Mail"] {
    let env = env();
    let lunch = env.id_of("Lunch on Friday");
    let moved = env.ok(
      "move_messages",
      json!({"message_identifiers":[lunch], "mailbox":destination}),
    );
    assert_eq!(moved["moved"], json!([lunch]), "{moved}");
    assert!(moved["archive_meaning"].is_string());
    assert!(env.h.server.uids("INBOX").is_empty());
    env.ok("move_messages", moved["undo"]["arguments"].clone());
    assert_eq!(env.h.server.uids("INBOX").len(), 1);
  }
}

#[test]
fn archiving_removes_inbox_and_says_so() {
  let env = env();
  let lunch = env.id_of("Lunch on Friday");
  let receipt = env.id_of("Old receipt");
  let dry = env.ok(
    "move_messages",
    json!({ "message_identifiers": [lunch, receipt], "mailbox": "archive", "dry_run": true }),
  );
  assert_eq!(dry["would_be_moved"], 1, "{dry}");
  assert_eq!(dry["would_be_unchanged"], 1);
  assert!(dry["archive_meaning"].as_str().unwrap().contains("All Mail"));
  let moved = env.ok(
    "move_messages",
    json!({ "message_identifiers": [lunch, receipt], "mailbox": "archive" }),
  );
  assert_eq!(moved["moved"], json!([lunch]), "{moved}");
  assert_eq!(moved["unchanged"], json!([receipt]));
  assert!(
    moved["archive_meaning"]
      .as_str()
      .unwrap()
      .contains("removes a message from INBOX")
  );
  assert!(env.h.server.uids("INBOX").is_empty());
}

#[test]
fn group_senders_with_different_names_are_all_participants() {
  let env = env();
  let found = env.ok(
    "search_messages",
    json!({ "subject": "\"Hiking plans\"", "mailbox": "all_mail" }),
  );
  let thread = found["messages"][0]["thread_identifier"].as_str().unwrap().to_owned();
  let read = env.ok("get_thread", json!({ "thread_identifier": thread }));
  let people = read["participants"].as_array().unwrap();
  assert_eq!(people.len(), 4, "{people:?}");
  for name in ["Avery Lane via Hikers", "Sam Ortiz via Hikers", "Kai Moss via Hikers"] {
    assert!(
      people.iter().any(|person| person.as_str().unwrap().starts_with(name)),
      "{name}"
    );
  }
}

#[test]
fn gmail_files_the_sent_copy_itself() {
  let env = env();
  let sent = env.ok(
    "send_message",
    json!({ "to": [RILEY], "subject": "Trailhead", "body": "Meet at 8." }),
  );
  assert_eq!(sent["sent_copy"], "server", "{sent}");
}

#[test]
fn gmail_draft_still_present_after_expunge_is_not_reported_removed() {
  let env = env();
  let saved = env.ok(
    "create_draft",
    json!({ "to": [RILEY], "subject": "Trailhead", "body": "Meet at 8." }),
  );
  let drafts = env.h.server.uids("[Gmail]/Drafts");
  assert_eq!(drafts.len(), 1);
  let cached = env.h.row(MailboxRole::Drafts, drafts[0]);
  assert!(cached.is_some());
  env.h.server.state().ignore_expunge = true;

  let error = env
    .call(
      "delete_draft",
      json!({ "message_identifier": saved["message_identifier"] }),
    )
    .unwrap_err();

  assert_eq!(error.code, "draft_removal_unconfirmed");
  // The UID is still there, only marked deleted, so the cache keeps the draft too.
  assert_eq!(env.h.server.uids("[Gmail]/Drafts"), drafts);
  let flags = env.h.server.flags_of("[Gmail]/Drafts", drafts[0]).unwrap();
  assert!(flags.iter().any(|flag| flag == "\\Deleted"), "{flags:?}");
  assert_eq!(env.h.row(MailboxRole::Drafts, drafts[0]), cached);
}

#[test]
fn zero_outcome_counts_stay_and_gmail_undo_explains_labels() {
  let env = env();
  let lunch = env.id_of("Lunch on Friday");
  let archived = env.ok(
    "move_messages",
    json!({ "message_identifiers": [lunch], "mailbox": "archive" }),
  );
  assert_eq!(archived["unchanged"], json!([]), "{archived}");
  let dry = env.ok(
    "delete_messages",
    json!({ "search": { "from": "rbrooks@example.com" }, "dry_run": true }),
  );
  assert_eq!(dry["would_be_unchanged"], 0, "{dry}");
  let deleted = env.ok(
    "delete_messages",
    json!({ "search": { "subject": "\"Client brief\"" } }),
  );
  assert_eq!(deleted["unchanged"], 0, "{deleted}");
  let note = deleted["undo"]["note"].as_str().unwrap();
  assert!(
    note.contains("re-applies its own labels") && note.contains("not restored"),
    "{note}"
  );
}
