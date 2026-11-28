//! Sync engine against the fake server: initial pass, QRESYNC and reconciliation deltas, UIDVALIDITY resets, body
//! sync, and cache rebuilds.

use std::time::Duration;

use abridge_mail_store::{BodyState, MailboxRole, SearchQuery, Store};

use super::fixture::{Harness, JORDAN, OTHER_KEY_HEX, RILEY, message, tuning};
use crate::mail::fake::FakeServer;

fn seeded(qresync: bool) -> std::sync::Arc<FakeServer> {
  let server = FakeServer::new(qresync);
  server.add(
    "INBOX",
    &message("m1", RILEY, "Lunch on Friday", "Shall we try the new noodle place?", 9),
    &[],
  );
  server.add(
    "INBOX",
    &message(
      "m2",
      RILEY,
      "Budget review",
      "The numbers for the third quarter are in.",
      10,
    ),
    &["\\Seen"],
  );
  server.add(
    "Sent",
    &message("m3", JORDAN, "Re: Budget review", "Thanks, looking now.", 11),
    &["\\Seen"],
  );
  server
}

#[test]
fn initial_sync_fills_cache() {
  let h = Harness::new(seeded(true), tuning());
  let mut session = h.session();
  h.full_pass(&mut session);

  let roles: Vec<_> = h
    .read(|s| s.mailboxes())
    .into_iter()
    .map(|m| (m.path, m.role))
    .collect();
  assert!(roles.contains(&("INBOX".to_owned(), Some(MailboxRole::Inbox))));
  assert!(roles.contains(&("Sent".to_owned(), Some(MailboxRole::Sent))));
  assert!(roles.contains(&("Archive".to_owned(), Some(MailboxRole::Archive))));
  assert!(roles.contains(&("Trash".to_owned(), Some(MailboxRole::Trash))));

  let inbox = h.mailbox(MailboxRole::Inbox);
  assert_eq!((inbox.total, inbox.unread), (2, 1));
  assert_eq!(inbox.uidvalidity, Some(100));
  assert_eq!(inbox.uidnext, Some(3));
  assert!(inbox.highestmodseq.is_some());

  let stats = h.read(Store::stats);
  assert_eq!((stats.message_count, stats.indexed_count), (3, 3));
  let row = h.row(MailboxRole::Inbox, 1).unwrap();
  let detail = h.read(|s| s.message(row)).unwrap();
  assert_eq!(detail.body_state, BodyState::Full);
  assert!(detail.body.unwrap().markdown.contains("noodle place"));
  assert_eq!(detail.envelope.subject, "Lunch on Friday");

  let hits = h.read(|s| {
    s.search(&SearchQuery {
      text: "noodle".into(),
      limit: 10,
      ..SearchQuery::default()
    })
  });
  assert_eq!(hits.len(), 1);
  let status = h.account.status();
  assert_eq!(status.message_count, 3);
  assert!(status.last_sync_utc.is_some());
}

/// Expunges m1, flags m2, and delivers m4, as another client and the server would.
fn change_inbox(server: &FakeServer) {
  server.expunge("INBOX", 1);
  server.set_flags("INBOX", 2, &["\\Seen", "\\Flagged"]);
  server.add(
    "INBOX",
    &message("m4", RILEY, "Train times", "The 8:15 is cancelled tomorrow.", 12),
    &[],
  );
}

fn assert_changed_inbox(h: &Harness) {
  assert_eq!(h.row(MailboxRole::Inbox, 1), None);
  let row = h.row(MailboxRole::Inbox, 2).unwrap();
  let flagged = h.read(|s| s.message(row)).unwrap().flags;
  assert!(flagged.flagged && flagged.seen);
  assert!(h.row(MailboxRole::Inbox, 3).is_some());
  assert_eq!(h.mailbox(MailboxRole::Inbox).total, 2);
}

#[test]
fn qresync_applies_incremental_delta() {
  let h = Harness::new(seeded(true), tuning());
  let mut session = h.session();
  h.full_pass(&mut session);
  change_inbox(&h.server);

  let outcome = h.sync(&mut session, MailboxRole::Inbox);
  assert!(outcome.resynced);
  assert_eq!((outcome.added, outcome.removed), (1, 1));
  assert_changed_inbox(&h);
  assert!(h.server.commands_matching("(QRESYNC (100 ") >= 1);
}

#[test]
fn reconciles_without_qresync() {
  let h = Harness::new(seeded(false), tuning());
  let mut session = h.session();
  assert!(!session.qresync_enabled());
  h.full_pass(&mut session);
  change_inbox(&h.server);

  let outcome = h.sync(&mut session, MailboxRole::Inbox);
  assert!(!outcome.resynced);
  assert_eq!((outcome.added, outcome.removed), (1, 1));
  assert_changed_inbox(&h);
  assert_eq!(h.server.commands_matching("QRESYNC"), 0);
  assert!(h.server.commands_matching("UID SEARCH ALL") >= 2);
}

#[test]
fn uidvalidity_reset_keeps_identifiers() {
  let h = Harness::new(seeded(true), tuning());
  let mut session = h.session();
  h.full_pass(&mut session);
  let lunch = h.row(MailboxRole::Inbox, 1).unwrap();

  h.server.reset_uidvalidity("INBOX", 101, 50);
  let outcome = h.sync(&mut session, MailboxRole::Inbox);
  assert!(outcome.reset);
  assert_eq!(h.row(MailboxRole::Inbox, 1), None);
  assert_eq!(h.row(MailboxRole::Inbox, 50), Some(lunch));
  let inbox = h.mailbox(MailboxRole::Inbox);
  assert_eq!((inbox.uidvalidity, inbox.total), (Some(101), 2));
}

const MIXED_STRUCTURE: &str = "((\"text\" \"plain\" (\"charset\" \"utf-8\") NIL NIL \"7bit\" 37 1 NIL NIL NIL NIL)(\"text\" \"plain\" (\"charset\" \"utf-8\" \"name\" \"totals.txt\") NIL NIL \"base64\" 30 1 NIL (\"attachment\" (\"filename\" \"totals.txt\")) NIL NIL) \"mixed\" (\"boundary\" \"b1\") NIL NIL NIL)";

fn mixed_message() -> String {
  format!(
    "Message-ID: <m5@example.com>\nDate: 13 Nov 2026 10:00:00 +0000\nFrom: {RILEY}\nTo: {JORDAN}\nSubject: Quarter totals\nMIME-Version: 1.0\nContent-Type: multipart/mixed; boundary=\"b1\"\n\n--b1\nContent-Type: text/plain; charset=utf-8\n\nThe totals are attached for review.\n--b1\nContent-Type: text/plain; charset=utf-8; name=\"totals.txt\"\nContent-Disposition: attachment; filename=\"totals.txt\"\nContent-Transfer-Encoding: base64\n\nUXVhcnRlcmx5IHRvdGFsczogNDIK\n--b1--\n"
  )
}

#[test]
fn large_message_syncs_text_and_fetches_attachment_on_demand() {
  let server = FakeServer::new(true);
  server.add_with(
    "INBOX",
    &mixed_message(),
    &[],
    Some(MIXED_STRUCTURE),
    vec![
      ("1", "The totals are attached for review.\n"),
      ("2", "UXVhcnRlcmx5IHRvdGFsczogNDIK\n"),
    ],
  );
  let mut small = tuning();
  small.full_body_max = 64;
  let h = Harness::new(server, small);
  let mut session = h.session();
  h.full_pass(&mut session);

  let row = h.row(MailboxRole::Inbox, 1).unwrap();
  let detail = h.read(|s| s.message(row)).unwrap();
  assert_eq!(detail.body_state, BodyState::Text);
  assert!(detail.body.unwrap().markdown.contains("attached for review"));
  assert_eq!(detail.attachments.len(), 1);
  let info = &detail.attachments[0];
  assert_eq!(info.filename.as_deref(), Some("totals.txt"));
  assert!(!info.has_bytes);
  assert_eq!(h.server.commands_matching("BODY.PEEK[]"), 0);

  let attachment = h.account.fetch_attachment(info.id).unwrap();
  assert_eq!(attachment.bytes.as_deref(), Some(&b"Quarterly totals: 42\n"[..]));
  assert!(attachment.info.has_text);
  let again = h.account.fetch_attachment(info.id).unwrap();
  assert_eq!(again.bytes, attachment.bytes);
  assert_eq!(h.server.commands_matching("BODY.PEEK[2]"), 1);
  let hits = h.read(|s| {
    s.search(&SearchQuery {
      text: "quarterly".into(),
      limit: 10,
      ..SearchQuery::default()
    })
  });
  assert_eq!(hits.len(), 1);
}

#[test]
fn metadata_lists_attachments_and_pages_prefetch_bodies() {
  let h = Harness::new(FakeServer::new(true), tuning());
  let mut session = h.session();
  h.full_pass(&mut session);
  h.server.add_with(
    "INBOX",
    &mixed_message(),
    &[],
    Some(MIXED_STRUCTURE),
    vec![
      ("1", "The totals are attached for review.\n"),
      ("2", "UXVhcnRlcmx5IHRvdGFsczogNDIK\n"),
    ],
  );
  h.sync(&mut session, MailboxRole::Inbox);
  let row = h.row(MailboxRole::Inbox, 1).unwrap();
  let detail = h.read(|s| s.message(row)).unwrap();
  assert_eq!(detail.body_state, BodyState::Missing, "metadata only");
  let names: Vec<_> = detail.attachments.iter().map(|info| info.filename.clone()).collect();
  assert_eq!(names, [Some("totals.txt".to_owned())], "listed from BODYSTRUCTURE");
  assert_eq!(
    detail.attachments[0].size,
    Some(21),
    "decoded size estimate of 30 base64 characters"
  );
  let by_name = |text: &str| {
    h.read(|s| {
      s.search(&SearchQuery {
        text: text.into(),
        limit: 10,
        ..SearchQuery::default()
      })
    })
    .len()
  };
  assert_eq!(
    by_name("totals.txt"),
    1,
    "file names are searchable before the body is fetched"
  );

  assert_eq!(h.account.prefetch_bodies(&[row], Duration::from_secs(5)), 1);
  let detail = h.read(|s| s.message(row)).unwrap();
  assert_ne!(detail.body_state, BodyState::Missing);
  assert!(detail.body.unwrap().markdown.contains("attached for review"));
  assert_eq!(
    h.account.prefetch_bodies(&[row], Duration::from_secs(5)),
    0,
    "cached bodies are skipped"
  );
}

#[test]
fn fetches_missing_body_on_demand() {
  let h = Harness::new(FakeServer::new(true), tuning());
  let mut session = h.session();
  h.full_pass(&mut session);
  h.server.add(
    "INBOX",
    &message("m6", RILEY, "Parking", "The garage closes at nine tonight.", 14),
    &[],
  );
  h.sync(&mut session, MailboxRole::Inbox);
  let row = h.row(MailboxRole::Inbox, 1).unwrap();
  assert_eq!(h.read(|s| s.message(row)).unwrap().body_state, BodyState::Missing);

  let detail = h.account.ensure_body(row).unwrap();
  assert_eq!(detail.body_state, BodyState::Full);
  assert!(detail.body.unwrap().markdown.contains("garage closes"));
  assert_eq!(h.read(|s| s.message(row)).unwrap().body_state, BodyState::Full);
}

#[test]
fn rebuilds_cache_the_key_cannot_open() {
  let dir = tempfile::tempdir().unwrap();
  let path = crate::mail::account::database_path(dir.path(), "acct0001");
  let key = abridge_mail_store::DatabaseKey::from_hex(OTHER_KEY_HEX).unwrap();
  drop(Store::open(&path, &key).unwrap());

  let h = Harness::in_dir(seeded(true), tuning(), super::fixture::KEY_HEX, dir);
  assert!(h.account.cache.open().unwrap());
  let mut session = h.session();
  h.full_pass(&mut session);
  assert_eq!(h.read(Store::stats).message_count, 3);
}
