//! Sync visibility and counting: `sync_note` phases on every list, safe failure reasons, one store counter,
//! newest-first ordering of sender-only matches, trashed drafts left out of threads, and paging through a large inbox.

use std::sync::Arc;

use abridge_mail_net::MailNetError;
use abridge_mail_store::{MailboxRole, StoreStats};
use serde_json::{Value, json};

use super::fixture::{Harness, JORDAN, RILEY, message, tuning};
use crate::config::{ProviderRequest, ProviderResponse};
use crate::mail::fake::{FakeServer, PASSWORD};
use crate::mail::runtime::MailRuntime;
use crate::mail::status::MailAccountState;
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
  crate::mail::tools::call(mail, operation, &arguments, &NoProvider, false, None)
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
fn failures_never_quote_the_server() {
  let (h, mail) = setup(|_| {});
  let hostile = || "SENTINEL password=made-up-secret Subject: Private lunch".to_owned();
  let timeout = ("timed out", "Check your connection");
  let tls = ("secure connection failed", "Check the server name and certificate");
  let unreachable = ("Cannot reach", "Check your network and server settings");
  let unsupported = ("does not support this connection", "Check the IMAP settings");
  let cases = [
    (
      MailNetError::CommandRejected {
        command: "LIST",
        reason: hostile(),
      },
      MailAccountState::Error,
      ("refused a sync request", "Check account access with your provider"),
    ),
    (
      MailNetError::Throttled { reason: hostile() },
      MailAccountState::Offline,
      ("limiting requests", "retry automatically"),
    ),
    (
      MailNetError::TlsFailed {
        host: hostile(),
        reason: hostile(),
      },
      MailAccountState::Error,
      tls,
    ),
    (MailNetError::StartTlsUnavailable, MailAccountState::Error, tls),
    (
      MailNetError::ConnectTimeout {
        host: hostile(),
        port: 993,
        seconds: 30,
      },
      MailAccountState::Offline,
      timeout,
    ),
    (
      MailNetError::CommandTimeout {
        command: "FETCH",
        seconds: 60,
      },
      MailAccountState::Offline,
      timeout,
    ),
    (
      MailNetError::NetworkUnreachable {
        host: hostile(),
        port: 993,
        reason: hostile(),
      },
      MailAccountState::Offline,
      unreachable,
    ),
    (MailNetError::ConnectionClosed, MailAccountState::Offline, unreachable),
    (
      MailNetError::ProtocolError { reason: hostile() },
      MailAccountState::Offline,
      ("Unexpected mail server response", "Verify the IMAP settings"),
    ),
    (
      MailNetError::AuthUnsupported { reason: hostile() },
      MailAccountState::Error,
      unsupported,
    ),
    (
      MailNetError::Unsupported { capability: "MOVE" },
      MailAccountState::Error,
      unsupported,
    ),
    (
      MailNetError::MailboxNotFound { mailbox: hostile() },
      MailAccountState::Error,
      ("mailbox is unavailable", "Check mailbox access with your provider"),
    ),
    // Last, because a rejected login is terminal.
    (
      MailNetError::AuthFailed,
      MailAccountState::AuthFailed,
      ("rejected the login", "check the username and password"),
    ),
  ];
  for (error, state, (reason, action)) in cases {
    h.account.status.set_network_failure(&error);
    let status = mail.statuses().remove(0);
    assert_eq!(status.state, state, "{}", error.code());
    let listed = &call(&mail, "list_accounts", json!({}))["accounts"][0];
    assert_eq!(listed["last_error"], json!(status.last_error));
    let shown = format!("{status:?} {listed}");
    for private in ["SENTINEL", "made-up-secret", "Private lunch"] {
      assert!(!shown.contains(private), "{}: {shown}", error.code());
    }
    let message = status.last_error.unwrap();
    assert!(message.contains(reason), "{}: {message}", error.code());
    assert!(message.contains(action), "{}: {message}", error.code());
  }
}

fn on_demand_login_error(h: &Harness) -> &'static str {
  h.account
    .block_on(async { h.account.connected_session().await.map(|_| ()) })
    .unwrap_err()
    .code
}

#[test]
fn rejected_login_on_demand_is_safe() {
  let (h, mail) = setup(|server| server.change(|state| state.password = "rotated-secret".into()));
  assert_eq!(on_demand_login_error(&h), "auth_failed");

  let status = mail.statuses().remove(0);
  assert_eq!(status.state, MailAccountState::AuthFailed);
  let listed = &call(&mail, "list_accounts", json!({}))["accounts"][0];
  assert_eq!(listed["state"], "auth_failed");
  let shown = format!("{status:?} {listed}");
  assert!(
    !shown.contains(PASSWORD) && !shown.contains("rotated-secret"),
    "{shown}"
  );
  let message = status.last_error.unwrap();
  assert!(message.contains("check the username and password"), "{message}");
}

#[test]
fn rejected_login_outlasts_an_open_session() {
  let (h, mail) = setup(two_messages);
  let mut background = h.session();
  h.account.status.set_synced(StoreStats::default(), 1_767_225_600);
  h.server.change(|state| state.password = "rotated-secret".into());
  assert_eq!(on_demand_login_error(&h), "auth_failed");
  let attempts = h.server.login_attempts();

  h.full_pass(&mut background);
  h.account.status.set_network_failure(&MailNetError::ConnectionClosed);
  let status = mail.statuses().remove(0);
  assert_eq!(status.state, MailAccountState::AuthFailed);
  assert_eq!((status.message_count, status.indexed_count), (2, 2));
  assert_eq!(status.last_sync_utc.as_deref(), Some("2026-01-01T00:00:00Z"));
  let listed = &call(&mail, "list_accounts", json!({}))["accounts"][0];
  assert_eq!(listed["state"], "auth_failed");
  assert_eq!(listed["last_sync"], "2026-01-01T00:00:00Z");
  assert_eq!(listed["last_error"], json!(status.last_error));
  let message = status.last_error.unwrap();
  assert!(message.contains("rejected the login"), "{message}");

  h.server.change(|state| state.password = PASSWORD.into());
  assert_eq!(on_demand_login_error(&h), "auth_failed");
  assert_eq!(
    h.server.login_attempts(),
    attempts,
    "no login after the rejection until the account is replaced"
  );
}

#[test]
fn completed_pass_clears_the_failure() {
  let (h, mail) = setup(|_| {});
  h.account.status.set_network_failure(&MailNetError::ConnectionClosed);
  assert!(mail.statuses()[0].last_error.is_some());

  h.account.status.set_synced(StoreStats::default(), 1_767_225_600);
  let status = mail.statuses().remove(0);
  assert_eq!(status.state, MailAccountState::Idle);
  assert_eq!(status.last_error, None);
  let listed = &call(&mail, "list_accounts", json!({}))["accounts"][0];
  assert_eq!(listed["state"], "idle");
  assert_eq!(listed["last_sync"], "2026-01-01T00:00:00Z");
  assert!(listed.get("last_error").is_none(), "{listed}");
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
fn paging_reaches_the_last_36_of_536() {
  let (h, mail) = setup(|server| {
    for n in 1..=536 {
      let raw = message(&format!("r{n}"), RILEY, &format!("Receipt {n:03}"), "Thanks.", 5)
        .replace("10:00:00", &format!("10:{:02}:{:02}", n / 60, n % 60));
      server.add("INBOX", &raw, &["\\Seen"]);
    }
  });
  let mut session = h.session();
  h.full_pass_metadata_only(&mut session);
  for (operation, key, mut args) in [
    ("search_messages", "messages", json!({ "from": "rbrooks@example.com" })),
    ("search_messages", "messages", json!({ "query": "receipt" })),
    ("list_threads", "threads", json!({})),
    ("list_threads", "threads", json!({ "subject": "receipt" })),
  ] {
    args["compact"] = json!(true);
    args["limit"] = json!(100);
    args["offset"] = json!(400);
    let before = call(&mail, operation, args.clone());
    assert_eq!(before["total"], 536, "{operation}: {args}");
    assert_eq!(before["next_offset"], 500);
    assert_eq!(before[key][99]["subject"], "Receipt 037");
    args["offset"] = before["next_offset"].clone();
    let last = call(&mail, operation, args.clone());
    assert_eq!(last["total"], 536, "{operation}: {args}");
    assert!(last.get("total_capped").is_none());
    assert!(last.get("next_offset").is_none());
    let rows = last[key].as_array().unwrap();
    assert_eq!(rows.len(), 36);
    for (row, n) in rows.iter().zip((1..=36).rev()) {
      assert_eq!(row["subject"], format!("Receipt {n:03}"), "{operation}: {args}");
    }
    args["offset"] = json!(536);
    let past = call(&mail, operation, args);
    assert_eq!(past["total"], 536);
    assert_eq!(past[key], json!([]));
    assert!(past.get("next_offset").is_none());
  }

  let server = FakeServer::new(true);
  server.add("INBOX", &message("other", RILEY, "Another receipt", "Newer.", 6), &[]);
  let mut other = Harness::new(server, tuning());
  Arc::get_mut(&mut other.account).unwrap().settings.identifier = "acct0002".into();
  other.full_pass_metadata_only(&mut other.session());
  let merged = MailRuntime::without_sync(vec![h.account.clone(), other.account.clone()]);
  for (operation, key) in [("search_messages", "messages"), ("list_threads", "threads")] {
    let tail = call(
      &merged,
      operation,
      json!({ "mailbox": "inbox", "compact": true, "offset": 501, "limit": 100 }),
    );
    assert_eq!(tail["total"], 537);
    assert_eq!(tail[key][0]["subject"], "Receipt 036");
    assert_eq!(tail[key][35]["subject"], "Receipt 001");
    assert!(tail.get("next_offset").is_none());
  }
}

#[test]
fn paging_counts_threads_once_and_sorts_by_the_latest_reply() {
  let (h, mail) = setup(|server| {
    server.add("INBOX", &message("old", RILEY, "Receipt A", "Oldest.", 1), &[]);
    server.add("INBOX", &message("other", RILEY, "Receipt B", "Middle.", 2), &[]);
    let reply =
      message("reply", JORDAN, "Re: Receipt A", "Latest.", 3).replace("Date:", "In-Reply-To: <old@example.com>\nDate:");
    server.add("INBOX", &reply, &[]);
  });
  h.full_pass_metadata_only(&mut h.session());
  let first = call(
    &mail,
    "list_threads",
    json!({ "from": "rbrooks@example.com", "limit": 1, "compact": true }),
  );
  assert_eq!(first["total"], 2);
  assert_eq!(first["threads"][0]["subject"], "Receipt A");
  let last = call(
    &mail,
    "list_threads",
    json!({ "subject": "receipt", "limit": 1, "offset": 1, "compact": true }),
  );
  assert_eq!(last["total"], 2);
  assert_eq!(last["threads"][0]["subject"], "Receipt B");
  assert!(last.get("next_offset").is_none());
}

#[test]
fn paging_applies_scoped_unread_before_offset() {
  let (h, mail) = setup(|server| {
    let duplicate = message("duplicate", JORDAN, "Self copy", "Read in Inbox.", 3);
    server.add("INBOX", &duplicate, &["\\Seen"]);
    server.add("Sent", &duplicate, &[]);
    server.add("INBOX", &message("two", RILEY, "Second", "Unread.", 2), &[]);
    server.add("INBOX", &message("one", RILEY, "First", "Unread.", 1), &[]);
  });
  h.full_pass_metadata_only(&mut h.session());
  for (offset, expected) in [(0, "Second"), (1, "First")] {
    let page = call(
      &mail,
      "list_threads",
      json!({ "unread_only": true, "compact": true, "limit": 1, "offset": offset }),
    );
    assert_eq!(page["total"], 2);
    assert_eq!(page["threads"][0]["subject"], expected);
    assert_eq!(page.get("next_offset").is_some(), offset == 0);
  }
}

#[test]
fn unread_thread_date_includes_read_replies_in_scope() {
  let (h, mail) = setup(|server| {
    server.add("INBOX", &message("question", RILEY, "Travel", "When?", 2), &[]);
    let reply = message("answer", JORDAN, "Re: Travel", "Wednesday.", 4)
      .replace("Date:", "In-Reply-To: <question@example.com>\nDate:");
    server.add("Sent", &reply, &["\\Seen"]);
    server.add("INBOX", &message("middle", RILEY, "Lunch", "Where?", 3), &[]);
  });
  h.full_pass_metadata_only(&mut h.session());
  let mut args = json!({
    "mailbox": "all", "unread_only": true, "from": "rbrooks@example.com",
    "after": "2026-11-03T00:00:00Z", "compact": true, "limit": 1,
  });
  let all = call(&mail, "list_threads", args.clone());
  assert_eq!(all["total"], 2);
  assert_eq!(all["threads"][0]["subject"], "Travel");
  assert_eq!(all["next_offset"], 1);
  args["mailbox"] = json!("inbox");
  let inbox = call(&mail, "list_threads", args);
  assert_eq!(inbox["total"], 1);
  assert_eq!(inbox["threads"][0]["subject"], "Lunch");
}
