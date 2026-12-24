//! List cards and search hits against the fake server with bodies not cached yet: post-prefetch reads, missing
//! text flagged with a reason, the uncached-body note, compact triage bodies, field weights, one attachment size,
//! and the thread list's date and size filters.

use std::sync::Arc;

use abridge_mail_store::MailboxRole;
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

const USPS: &str = "USPS Informed Delivery <digest@informeddelivery.usps.example.com>";
const MIXED_STRUCTURE: &str = "((\"text\" \"plain\" (\"charset\" \"utf-8\") NIL NIL \"7bit\" 37 1 NIL NIL NIL NIL)(\"text\" \"plain\" (\"charset\" \"utf-8\" \"name\" \"totals.txt\") NIL NIL \"base64\" 300 4 NIL (\"attachment\" (\"filename\" \"totals.txt\")) NIL NIL) \"mixed\" (\"boundary\" \"b1\") NIL NIL NIL)";

fn mixed() -> String {
  format!(
    "Message-ID: <totals@example.com>\nDate: 11 Nov 2026 10:00:00 +0000\nFrom: {RILEY}\nTo: {JORDAN}\nSubject: Quarter totals\nMIME-Version: 1.0\nContent-Type: multipart/mixed; boundary=\"b1\"\n\n--b1\nContent-Type: text/plain; charset=utf-8\n\nThe totals are attached for review.\n--b1\nContent-Type: text/plain; charset=utf-8; name=\"totals.txt\"\nContent-Disposition: attachment; filename=\"totals.txt\"\nContent-Transfer-Encoding: base64\n\nUXVhcnRlcmx5IHRvdGFsczogNDIK\n--b1--\n"
  )
}

fn lunch_reply() -> String {
  format!(
    "Message-ID: <lunch-re@example.com>\nIn-Reply-To: <lunch@example.com>\nReferences: <lunch@example.com>\nDate: 13 Nov 2026 10:00:00 +0000\nFrom: {JORDAN}\nTo: {RILEY}\nSubject: Re: Lunch on Friday\nMIME-Version: 1.0\nContent-Type: text/plain; charset=utf-8\n\nYes: the [new place](https://maps.example.com/x?y=1) ![map](https://img.example.com/m.png)\n\n\n\nMenu at https://www.example.org/menu.\n"
  )
}

struct Env {
  h: Harness,
  mail: Arc<MailRuntime>,
}

/// Five INBOX messages (a two-message lunch thread, a USPS digest, a package notice, a file) with only their
/// metadata cached; `bodies` also runs the body backlog.
fn env(bodies: bool) -> Env {
  let server = FakeServer::new(true);
  server.add("INBOX", &message("lunch", RILEY, "Lunch on Friday", "Noodles?", 9), &[]);
  server.add(
    "INBOX",
    &message("pkg", RILEY, "Your package", "Out for delivery today.", 10),
    &[],
  );
  server.add_with(
    "INBOX",
    &mixed(),
    &[],
    Some(MIXED_STRUCTURE),
    vec![
      ("1", "The totals are attached for review.\n"),
      ("2", "UXVhcnRlcmx5IHRvdGFsczogNDIK\n"),
    ],
  );
  server.add(
    "INBOX",
    &message("usps", USPS, "Your Daily Digest", "No mail today.", 12),
    &[],
  );
  server.add("INBOX", &lunch_reply(), &["\\Seen"]);
  let h = Harness::new(server, tuning());
  let mut session = h.session();
  h.full_pass_metadata_only(&mut session);
  if bodies {
    h.body_pass(&mut session);
  }
  let mail = MailRuntime::without_sync(vec![h.account.clone()]);
  Env { h, mail }
}

impl Env {
  fn call(&self, operation: &str, arguments: Value) -> Value {
    crate::mail::tools::call(&self.mail, operation, &arguments, &NoProvider, false, None)
      .unwrap()
      .payload
  }

  fn row(&self, uid: u32) -> i64 {
    self.h.row(MailboxRole::Inbox, uid).unwrap()
  }

  fn thread_of(&self, uid: u32) -> String {
    let row = self.row(uid);
    let thread = self.h.read(|s| s.message(row)).unwrap().thread_id;
    format!("acct0001.t{thread}")
  }
}

fn card<'a>(list: &'a Value, key: &str, thread: &str) -> &'a Value {
  list[key]
    .as_array()
    .unwrap()
    .iter()
    .find(|card| card["thread_identifier"] == thread)
    .unwrap_or_else(|| panic!("{thread} not in {list}"))
}

#[test]
fn missing_text_is_flagged_and_fetched_text_is_used() {
  let env = env(false);
  let searched = env.call("search_messages", json!({ "query": "lunch" }));
  assert_eq!(
    searched["sync_note"],
    "bodies of 0 of 5 messages are cached; body matches in uncached mail are missing; subject, sender, and \
     attachment-name matches are complete"
  );
  let package = env.row(2);
  env.h.account.cache.write(|s| s.mark_body_failed(package)).unwrap();
  env.h.server.expunge("INBOX", 4);

  let list = env.call("list_threads", json!({ "include_body": true }));
  let lunch = card(&list, "threads", &env.thread_of(1));
  assert_eq!(lunch["body"], "Yes: the new place\n\nMenu at example.org.", "{lunch}");
  assert!(lunch.get("body_unavailable").is_none());
  let failed = card(&list, "threads", &env.thread_of(2));
  assert_eq!(failed["body_unavailable"], true);
  assert_eq!(failed["body_unavailable_reason"], "fetch_failed");
  assert!(failed.get("body").is_none());
  let gone = card(&list, "threads", &env.thread_of(4));
  assert_eq!(gone["body_unavailable_reason"], "not_cached_yet", "{gone}");
  assert!(
    list["body_unavailable_hint"]
      .as_str()
      .unwrap()
      .contains("mail_get_message")
  );

  let hits = env.call("search_messages", json!({ "query": "package", "include_body": true }));
  assert_eq!(hits["messages"][0]["body_unavailable_reason"], "fetch_failed");
  assert!(
    hits["sync_note"].as_str().unwrap().starts_with("bodies of 2 of "),
    "{hits}"
  );
  let filters = env.call("search_messages", json!({ "unread": false }));
  assert!(filters.get("sync_note").is_none(), "only text queries carry the note");
}

#[test]
fn sender_matches_rank_below_body_matches() {
  let env = env(true);
  let found = env.call("search_messages", json!({ "query": "delivery" }));
  let subjects: Vec<&str> = found["messages"]
    .as_array()
    .unwrap()
    .iter()
    .map(|hit| hit["subject"].as_str().unwrap())
    .collect();
  assert_eq!(subjects, ["Your package", "Your Daily Digest"], "{found}");
  assert!(found.get("sync_note").is_none());
  let from = env.call("search_messages", json!({ "from": "delivery" }));
  assert_eq!(from["messages"][0]["subject"], "Your Daily Digest");
}

#[test]
fn attachment_size_is_read_after_the_prefetch() {
  let env = env(false);
  let row = env.row(3);
  let estimate = env.h.read(|s| s.message(row)).unwrap().attachments[0].size;
  assert_ne!(
    estimate,
    Some(21),
    "the structure estimate differs before the body is fetched"
  );
  let hits = env.call("search_messages", json!({ "attachment_kind": "text" }));
  assert_eq!(hits["messages"][0]["attachments"][0]["file_size"], 21, "{hits}");
  let list = env.call("list_threads", json!({}));
  assert_eq!(
    card(&list, "threads", &env.thread_of(3))["attachments"][0]["file_size"],
    21
  );
}

#[test]
fn threads_filter_by_date_and_size() {
  let env = env(true);
  let titles = |list: &Value| -> Vec<String> {
    list["threads"]
      .as_array()
      .unwrap()
      .iter()
      .map(|card| card["subject"].as_str().unwrap().to_owned())
      .collect()
  };
  let conversations = env.call("list_threads", json!({ "min_message_count": 2 }));
  assert_eq!(titles(&conversations), ["Lunch on Friday"]);
  assert_eq!(conversations["total"], 1);
  let recent = env.call(
    "list_threads",
    json!({ "mailbox": "all", "after": "2026-11-12", "time_zone": "UTC" }),
  );
  assert_eq!(titles(&recent), ["Lunch on Friday", "Your Daily Digest"]);
  let older = env.call("list_threads", json!({ "before": "2026-11-11T00:00:00Z" }));
  assert_eq!(titles(&older), ["Your package"]);
  let refused = crate::mail::tools::call(
    &env.mail,
    "list_threads",
    &json!({ "after": "2026-11-12T08:00:00" }),
    &NoProvider,
    false,
    None,
  )
  .unwrap_err();
  assert_eq!(refused.code, "invalid_arguments");
}
