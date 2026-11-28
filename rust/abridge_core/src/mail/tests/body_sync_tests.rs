//! Background body sync against the fake server: batching, order, resume, throttling, the on-demand connection
//! staying served, and a throughput measurement (`cargo test ... body_sync_throughput -- --nocapture`).

use std::time::{Duration, Instant};

use abridge_mail_store::{BodyState, Store};

use super::fixture::{Harness, RILEY, message, tuning};
use crate::mail::fake::FakeServer;

/// `count` plain messages in INBOX, one per minute so dates order them.
fn server_with(count: u32) -> std::sync::Arc<FakeServer> {
  let server = FakeServer::new(true);
  for n in 0..count {
    let body = format!(
      "Message number {n} about the quarterly numbers. {}",
      "Lorem ipsum dolor sit amet. ".repeat(20)
    );
    let raw = message(&format!("t{n}"), RILEY, &format!("Update {n}"), &body, 1)
      .replace("10:00:00", &format!("{:02}:{:02}:00", n / 60 % 24, n % 60));
    server.add("INBOX", &raw, &[]);
  }
  server
}

fn bodies_stored(h: &Harness) -> u64 {
  h.read(Store::stats).indexed_count
}

/// Prints messages per second for a backlog of `count` with a simulated `rtt` per command.
fn measure(count: u32, rtt: Duration) -> f64 {
  let server = server_with(count);
  let h = Harness::new(server.clone(), tuning());
  let mut session = h.session();
  h.full_pass_metadata_only(&mut session);
  server.state().command_delay = rtt;
  let start = Instant::now();
  h.body_pass(&mut session);
  let elapsed = start.elapsed().as_secs_f64();
  assert_eq!(bodies_stored(&h), u64::from(count));
  f64::from(count) / elapsed
}

#[test]
fn body_sync_throughput() {
  let rtt = Duration::from_millis(20);
  let rate = measure(600, rtt);
  println!(
    "body sync: {rate:.0} messages/s over a fake server with {} ms per command",
    rtt.as_millis()
  );
  let local = measure(2_000, Duration::ZERO);
  println!("body sync: {local:.0} messages/s with no network delay (parse + store bound)");
}

#[test]
fn all_bodies_stored() {
  let h = Harness::new(server_with(120), tuning());
  let mut session = h.session();
  h.full_pass(&mut session);
  let stats = h.read(Store::stats);
  assert_eq!((stats.message_count, stats.indexed_count), (120, 120));
  let row = h.row(abridge_mail_store::MailboxRole::Inbox, 7).unwrap();
  assert_eq!(h.read(|s| s.message(row)).unwrap().body_state, BodyState::Full);
}

fn tuning_with(connections: usize, batch: usize) -> crate::mail::sync::SyncTuning {
  crate::mail::sync::SyncTuning {
    body_connections: connections,
    body_batch: batch,
    ..tuning()
  }
}

/// UID sets of every whole-message body fetch the server saw, in order, with the mailbox selected at the time.
fn body_fetches(server: &FakeServer) -> Vec<(String, Vec<u32>)> {
  let mut selected = String::new();
  let mut out = Vec::new();
  for command in server.state().commands.clone() {
    if let Some(rest) = command.strip_prefix("SELECT \"") {
      selected = rest.split('"').next().unwrap_or_default().to_owned();
    } else if command.starts_with("UID FETCH") && command.contains("BODY.PEEK[]") {
      let set = command.split(' ').nth(2).unwrap_or_default();
      out.push((selected.clone(), expand(set)));
    }
  }
  out
}

fn expand(set: &str) -> Vec<u32> {
  set
    .split(',')
    .flat_map(|item| match item.split_once(':') {
      Some((a, b)) => (a.parse::<u32>().unwrap()..=b.parse::<u32>().unwrap()).collect::<Vec<_>>(),
      None => vec![item.parse().unwrap()],
    })
    .collect()
}

#[test]
fn batches_go_newest_first_inbox_first() {
  let server = server_with(95);
  // Archive mail is newer than everything in the inbox, yet the inbox goes first.
  for n in 0..5u32 {
    let raw = message(&format!("a{n}"), RILEY, &format!("Archived {n}"), "Kept for later.", 20);
    server.add("Archive", &raw, &[]);
  }
  let h = Harness::new(server.clone(), tuning_with(1, 10));
  let mut session = h.session();
  h.full_pass_metadata_only(&mut session);
  server.state().commands.clear();
  h.body_pass(&mut session);

  let fetches = body_fetches(&server);
  assert_eq!(
    fetches.len(),
    11,
    "95 inbox messages in batches of 10, then one Archive batch"
  );
  assert!(fetches[..10].iter().all(|(mailbox, _)| mailbox == "INBOX"));
  assert_eq!(fetches[10].0, "Archive");
  let inbox_order: Vec<u32> = fetches[..10]
    .iter()
    .map(|(_, uids)| *uids.iter().max().unwrap())
    .collect();
  assert!(
    inbox_order.windows(2).all(|w| w[0] > w[1]),
    "newest batches first: {inbox_order:?}"
  );
  assert_eq!(fetches[0].1.iter().max(), Some(&95));
  assert_eq!(bodies_stored(&h), 100);
}

#[test]
fn resumes_without_refetching_stored_bodies() {
  let server = server_with(400);
  let h = Harness::new(server.clone(), tuning_with(1, 20));
  let mut session = h.session();
  let inbox = h.full_pass_metadata_only(&mut session);
  server.state().command_delay = Duration::from_millis(15);
  // Interrupt the pass part way (once some bodies are stored), as a shutdown or a dropped connection would.
  let interrupted = h.rt.block_on(async {
    let some_stored = async {
      while bodies_stored(&h) < 20 {
        tokio::time::sleep(Duration::from_millis(5)).await;
      }
    };
    tokio::select! {
      result = crate::mail::sync::body_pass(&h.account, &mut session, inbox) => Some(result.is_ok()),
      () = some_stored => None,
    }
  });
  assert!(interrupted.is_none(), "the pass should still have been running");
  let stored_before = bodies_stored(&h);
  assert!(stored_before > 0 && stored_before < 400, "stored {stored_before}");
  let mailbox = h.mailbox(abridge_mail_store::MailboxRole::Inbox);
  let cached: std::collections::HashSet<u32> = (1..=400u32)
    .filter(|uid| {
      let row = h.read(|s| s.message_at(mailbox.id, *uid)).unwrap();
      h.read(|s| s.message(row)).unwrap().body_state != BodyState::Missing
    })
    .collect();

  server.state().command_delay = Duration::ZERO;
  server.state().commands.clear();
  let mut session = h.session();
  h.body_pass(&mut session);
  let refetched: Vec<u32> = body_fetches(&server)
    .into_iter()
    .flat_map(|(_, uids)| uids)
    .filter(|uid| cached.contains(uid))
    .collect();
  assert!(refetched.is_empty(), "refetched stored bodies: {refetched:?}");
  assert_eq!(bodies_stored(&h), 400);
}

#[test]
fn throttled_batches_back_off_and_finish() {
  let server = server_with(150);
  let h = Harness::new(server.clone(), tuning_with(3, 10));
  let mut session = h.session();
  h.full_pass_metadata_only(&mut session);
  server.state().throttle_body_fetches = 3;
  server.state().commands.clear();
  h.body_pass(&mut session);
  assert_eq!(bodies_stored(&h), 150);
  let throttled = server.state().throttle_body_fetches;
  assert_eq!(throttled, 0);
  // Every batch was fetched once, plus the three refused ones again.
  assert_eq!(body_fetches(&server).len(), 15 + 3);
}

#[test]
fn connection_limit_falls_back_to_one_connection() {
  let server = server_with(120);
  let h = Harness::new(server.clone(), tuning_with(3, 10));
  let mut session = h.session();
  h.full_pass_metadata_only(&mut session);
  server.state().max_connections = Some(1);
  server.state().peak_live = 0;
  h.body_pass(&mut session);
  assert_eq!(bodies_stored(&h), 120);
  assert!(server.state().peak_live <= 1);
}

#[test]
fn parallel_connections_share_the_backlog() {
  let server = server_with(200);
  let h = Harness::new(server.clone(), tuning_with(3, 10));
  let mut session = h.session();
  h.full_pass_metadata_only(&mut session);
  server.state().command_delay = Duration::from_millis(5);
  server.state().peak_live = 0;
  h.body_pass(&mut session);
  assert_eq!(bodies_stored(&h), 200);
  assert_eq!(server.state().peak_live, 3);
  let uids: Vec<u32> = body_fetches(&server).into_iter().flat_map(|(_, uids)| uids).collect();
  assert_eq!(uids.len(), 200, "each body fetched once");
}

#[test]
fn on_demand_fetch_is_served_while_body_sync_runs() {
  let server = server_with(1_500);
  let h = Harness::new(server.clone(), tuning_with(3, 25));
  let mut session = h.session();
  let inbox = h.full_pass_metadata_only(&mut session);
  server.state().command_delay = Duration::from_millis(40);
  let account = h.account.clone();
  let background = h.rt.spawn(async move {
    crate::mail::sync::body_pass(&account, &mut session, inbox)
      .await
      .is_ok()
  });
  std::thread::sleep(Duration::from_millis(100));

  // The oldest message: the newest-first backlog reaches it last.
  let mailbox = h.mailbox(abridge_mail_store::MailboxRole::Inbox);
  let oldest = h.read(|s| s.message_at(mailbox.id, 1)).unwrap();
  let start = Instant::now();
  let fetched = h
    .account
    .prefetch_bodies(&[oldest], crate::mail::ops::prefetch::PREFETCH_BUDGET);
  let waited = start.elapsed();
  assert_eq!(fetched, 1);
  assert!(!background.is_finished(), "the backlog should still be running");
  assert!(waited < Duration::from_secs(2), "on-demand fetch waited {waited:?}");
  assert_eq!(h.read(|s| s.message(oldest)).unwrap().body_state, BodyState::Full);
  assert!(h.rt.block_on(background).unwrap());
  assert_eq!(bodies_stored(&h), 1_500);
}
