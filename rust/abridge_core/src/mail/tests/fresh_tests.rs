//! Freshness against the fake server: the mailbox probe (LIST-STATUS or STATUS each), syncing only mailboxes that
//! changed, the refresh before a read of one mailbox (and its time budget), the periodic probe of the sync task, and
//! a probe during a body backlog.

use std::time::{Duration, Instant};

use abridge_mail_store::{MailboxRole, Store};
use serde_json::{Value, json};

use super::fixture::{Harness, RILEY, eventually, message, tuning};
use crate::config::{ProviderRequest, ProviderResponse};
use crate::mail::fake::FakeServer;
use crate::mail::runtime::MailRuntime;
use crate::mail::sync::{SyncTuning, probe_pass};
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

/// Inbox mail plus one unread message in Archive.
fn seeded() -> std::sync::Arc<FakeServer> {
  let server = FakeServer::new(true);
  server.add("INBOX", &message("i1", RILEY, "Lunch on Friday", "Noodles?", 9), &[]);
  server.add(
    "INBOX",
    &message("i2", RILEY, "Budget review", "Numbers are in.", 10),
    &["\\Seen"],
  );
  server.add("Archive", &message("a1", RILEY, "Old invoice", "Paid in full.", 5), &[]);
  server
}

/// A read refreshes the mailbox it targets whenever asked (no freshness window).
fn eager() -> SyncTuning {
  SyncTuning {
    read_freshness: Duration::ZERO,
    ..tuning()
  }
}

fn synced(server: std::sync::Arc<FakeServer>, tuning: SyncTuning) -> Harness {
  let h = Harness::new(server, tuning);
  let mut session = h.session();
  h.full_pass(&mut session);
  h
}

fn call(mail: &MailRuntime, operation: &str, arguments: Value) -> Value {
  crate::mail::tools::call(mail, operation, &arguments, &NoProvider, false, None)
    .unwrap()
    .payload
}

fn archive_unread(h: &Harness) -> u64 {
  h.mailbox(MailboxRole::Archive).unread
}

fn selects(server: &FakeServer) -> Vec<String> {
  server
    .state()
    .commands
    .iter()
    .filter(|line| line.starts_with("SELECT"))
    .cloned()
    .collect()
}

#[test]
fn probe_uses_list_status_in_one_command() {
  let server = seeded();
  let h = synced(server.clone(), tuning());
  server.state().commands.clear();
  let mut session = h.session();
  let outcome = h.rt.block_on(probe_pass(&h.account, &mut session)).unwrap();
  assert!(outcome.synced.is_empty(), "nothing changed: {outcome:?}");
  assert_eq!(server.commands_matching("RETURN (STATUS"), 1);
  assert_eq!(server.commands_matching("STATUS \""), 0);
  assert!(selects(&server).is_empty(), "unchanged mailboxes were selected");
}

#[test]
fn probe_falls_back_to_status_each() {
  let server = seeded();
  server.state().list_status = false;
  let h = synced(server.clone(), tuning());
  server.state().commands.clear();
  let mut session = h.session();
  h.rt.block_on(probe_pass(&h.account, &mut session)).unwrap();
  assert_eq!(server.commands_matching("RETURN (STATUS"), 0);
  assert_eq!(server.commands_matching("STATUS \""), 4, "one STATUS per mailbox");
  assert!(selects(&server).is_empty());
}

#[test]
fn probe_syncs_only_the_mailbox_that_changed() {
  let server = seeded();
  let h = synced(server.clone(), tuning());
  let uid = server.uids("Archive")[0];
  server.set_flags("Archive", uid, &["\\Seen"]);
  server.state().commands.clear();
  let mut session = h.session();
  let outcome = h.rt.block_on(probe_pass(&h.account, &mut session)).unwrap();
  assert_eq!(outcome.synced, vec!["Archive".to_owned()]);
  let selected = selects(&server);
  assert_eq!(selected.len(), 1, "{selected:?}");
  assert!(selected[0].starts_with("SELECT \"Archive\""), "{selected:?}");

  // A second probe with nothing new selects nothing.
  server.state().commands.clear();
  h.rt.block_on(probe_pass(&h.account, &mut session)).unwrap();
  assert!(selects(&server).is_empty());
}

#[test]
fn probe_without_condstore_uses_counts() {
  let server = FakeServer::new(false);
  server.add("INBOX", &message("i1", RILEY, "Hello", "Hi.", 9), &[]);
  server.add("Archive", &message("a1", RILEY, "Old", "Kept.", 5), &[]);
  let h = synced(server.clone(), tuning());
  let mut session = h.session();
  server.state().commands.clear();
  h.rt.block_on(probe_pass(&h.account, &mut session)).unwrap();
  assert!(
    selects(&server).is_empty(),
    "counts match the cache: {:?}",
    selects(&server)
  );
  let uid = server.uids("Archive")[0];
  server.set_flags("Archive", uid, &["\\Seen"]);
  let outcome = h.rt.block_on(probe_pass(&h.account, &mut session)).unwrap();
  assert_eq!(outcome.synced, vec!["Archive".to_owned()]);
  assert_eq!(archive_unread(&h), 0);
}

#[test]
fn mailbox_read_sees_a_flag_change_from_another_device() {
  let server = seeded();
  let h = synced(server.clone(), eager());
  let mail = MailRuntime::without_sync(vec![h.account.clone()]);
  let before = call(&mail, "list_threads", json!({ "mailbox": "archive" }));
  assert_eq!(before["threads"][0]["unread_count"], 1, "{before}");

  let uid = server.uids("Archive")[0];
  server.set_flags("Archive", uid, &["\\Seen"]);
  let after = call(&mail, "list_threads", json!({ "mailbox": "archive" }));
  assert!(after["threads"][0].get("unread_count").is_none(), "{after}");
  let listed = call(&mail, "list_mailboxes", json!({}));
  let archive = listed["mailboxes"]
    .as_array()
    .unwrap()
    .iter()
    .find(|m| m["mailbox"] == "Archive")
    .unwrap()
    .clone();
  assert_eq!(archive["unread"], 0, "{archive}");
}

#[test]
fn fresh_mailbox_is_not_probed_again() {
  let server = seeded();
  let h = synced(server.clone(), tuning());
  let mail = MailRuntime::without_sync(vec![h.account.clone()]);
  server.state().commands.clear();
  // The full pass just checked every mailbox: a read within the window answers from the cache.
  call(&mail, "list_threads", json!({ "mailbox": "archive" }));
  assert_eq!(server.commands_matching("STATUS"), 0);
  assert!(selects(&server).is_empty());
}

#[test]
fn mailbox_read_finds_a_new_message() {
  let server = seeded();
  let h = synced(server.clone(), eager());
  let mail = MailRuntime::without_sync(vec![h.account.clone()]);
  server.add(
    "Archive",
    &message("a2", RILEY, "Shipping update", "It left the warehouse.", 12),
    &[],
  );
  let listed = call(&mail, "list_threads", json!({ "mailbox": "archive" }));
  assert_eq!(listed["threads"][0]["subject"], "Shipping update", "{listed}");
  let hits = call(
    &mail,
    "search_messages",
    json!({ "query": "warehouse", "mailbox": "archive" }),
  );
  assert_eq!(hits["messages"][0]["subject"], "Shipping update", "{hits}");
}

#[test]
fn slow_server_read_answers_within_budget_and_refresh_finishes_later() {
  let server = seeded();
  let tuning = SyncTuning {
    read_refresh_budget: Duration::from_millis(300),
    ..eager()
  };
  let h = synced(server.clone(), tuning);
  let mail = MailRuntime::without_sync(vec![h.account.clone()]);
  let uid = server.uids("Archive")[0];
  server.set_flags("Archive", uid, &["\\Seen"]);
  server.state().command_delay = Duration::from_millis(250);
  let start = Instant::now();
  call(&mail, "list_threads", json!({ "mailbox": "archive" }));
  let waited = start.elapsed();
  assert!(waited < Duration::from_millis(900), "read waited {waited:?}");
  assert_eq!(archive_unread(&h), 1, "the refresh cannot have finished yet");
  assert!(eventually(Duration::from_secs(10), || archive_unread(&h) == 0));
}

#[test]
fn periodic_probe_updates_other_mailboxes_for_all_reads() {
  let server = seeded();
  let tuning = SyncTuning {
    probe_interval: Duration::from_millis(100),
    ..tuning()
  };
  let h = Harness::new(server.clone(), tuning);
  let task = h.rt.spawn(crate::mail::sync::run_account(h.account.clone()));
  assert!(eventually(Duration::from_secs(10), || h
    .read(Store::stats)
    .indexed_count
    == 3));
  let mail = MailRuntime::without_sync(vec![h.account.clone()]);
  let uid = server.uids("Archive")[0];
  server.set_flags("Archive", uid, &["\\Seen"]);
  // The inbox IDLE does not cover Archive; the probe does.
  assert!(eventually(Duration::from_secs(10), || archive_unread(&h) == 0));
  let all = call(&mail, "list_threads", json!({ "mailbox": "all" }));
  let invoice = all["threads"]
    .as_array()
    .unwrap()
    .iter()
    .find(|card| card["subject"] == "Old invoice")
    .unwrap();
  assert!(invoice.get("unread_count").is_none(), "{invoice}");
  assert!(server.commands_matching("RETURN (STATUS") >= 1);
  task.abort();
}

#[test]
fn all_scoped_read_requests_a_background_probe() {
  let server = seeded();
  let tuning = SyncTuning {
    probe_interval: Duration::from_secs(3_600),
    read_freshness: Duration::ZERO,
    ..tuning()
  };
  let h = Harness::new(server.clone(), tuning);
  let task = h.rt.spawn(crate::mail::sync::run_account(h.account.clone()));
  assert!(eventually(Duration::from_secs(10), || h
    .read(Store::stats)
    .indexed_count
    == 3));
  let mail = MailRuntime::without_sync(vec![h.account.clone()]);
  let uid = server.uids("Archive")[0];
  server.set_flags("Archive", uid, &["\\Seen"]);
  let start = Instant::now();
  call(&mail, "list_threads", json!({ "mailbox": "all" }));
  assert!(
    start.elapsed() < Duration::from_secs(1),
    "an all-scoped read must not wait"
  );
  assert!(eventually(Duration::from_secs(10), || archive_unread(&h) == 0));
  task.abort();
}

#[test]
fn probe_during_body_backlog_keeps_the_backlog_going() {
  let server = FakeServer::new(true);
  for n in 0..200u32 {
    let raw = message(&format!("b{n}"), RILEY, &format!("Update {n}"), "Body text.", 1)
      .replace("10:00:00", &format!("{:02}:{:02}:00", n / 60, n % 60));
    server.add("INBOX", &raw, &[]);
  }
  server.add("Archive", &message("a1", RILEY, "Old invoice", "Paid in full.", 5), &[]);
  let tuning = SyncTuning {
    probe_interval: Duration::ZERO,
    body_connections: 2,
    body_batch: 10,
    ..tuning()
  };
  let h = Harness::new(server.clone(), tuning);
  let mut session = h.session();
  h.full_pass_metadata_only(&mut session);
  let uid = server.uids("Archive")[0];
  server.set_flags("Archive", uid, &["\\Seen"]);
  server.state().command_delay = Duration::from_millis(2);
  let start = Instant::now();
  h.body_pass(&mut session);
  assert_eq!(h.read(Store::stats).indexed_count, 201);
  assert!(server.commands_matching("RETURN (STATUS") >= 1, "the backlog probed");
  assert_eq!(archive_unread(&h), 0, "the probe synced Archive during the backlog");
  assert!(start.elapsed() < Duration::from_secs(10));
  assert_eq!(
    h.account.status().last_sync_utc,
    None,
    "a probe inside the backlog is not a completed pass"
  );

  server.state().command_delay = Duration::ZERO;
  h.full_pass(&mut session);
  assert!(h.account.status().last_sync_utc.is_some());
}
