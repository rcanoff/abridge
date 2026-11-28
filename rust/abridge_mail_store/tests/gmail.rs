//! Gmail identity and threading (`X-GM-MSGID`, `X-GM-THRID`), the light label sync, known Message-IDs, and the
//! `absent_from_mailbox_ids` filters.

mod common;

use abridge_mail_store::{Flags, KnownLocation, MailboxRole, NewMessage, SearchQuery, ThreadListQuery};
use common::{BASE_DATE, DAY, delta, envelope, jordan, mailbox, new_message, open, riley};

fn gmail(uid: u32, gm_msgid: u64, gm_thrid: u64, subject: &str, date: i64) -> NewMessage {
  NewMessage {
    gm_msgid: Some(gm_msgid),
    gm_thrid: Some(gm_thrid),
    ..new_message(
      uid,
      envelope(&format!("g{gm_msgid}@example.com"), subject, date, riley(), jordan()),
    )
  }
}

#[test]
fn gmail_ids_give_identity_threads_and_light_locations() {
  let mut fixture = open();
  let store = &mut fixture.store;
  let boxes = store
    .sync_mailboxes(&[
      mailbox("INBOX", Some(MailboxRole::Inbox)),
      mailbox("[Gmail]/All Mail", Some(MailboxRole::AllMail)),
      mailbox("Work", None),
    ])
    .unwrap();
  let id = |path: &str| boxes.iter().find(|m| m.path == path).unwrap().id;
  let (inbox, all, work) = (id("INBOX"), id("[Gmail]/All Mail"), id("Work"));

  // Two messages in one Gmail conversation with unrelated subjects and no References: Gmail's grouping wins.
  let first = gmail(10, 1001, 77, "Quarterly numbers", BASE_DATE);
  let second = gmail(11, 1002, 77, "Something else entirely", BASE_DATE + DAY);
  let applied = store.apply_delta(all, &delta(5, vec![first.clone(), second])).unwrap();
  let (row_a, row_b) = (applied.messages[0].1, applied.messages[1].1);
  let thread_a = store.message(row_a).unwrap().unwrap().thread_id;
  assert_eq!(store.message(row_b).unwrap().unwrap().thread_id, thread_a);

  // The same Gmail message in INBOX reuses the row even with a different Message-ID header.
  let again = NewMessage {
    envelope: envelope(
      "other-header@example.com",
      "Quarterly numbers",
      BASE_DATE,
      riley(),
      jordan(),
    ),
    ..gmail(3, 1001, 77, "Quarterly numbers", BASE_DATE)
  };
  let applied = store.apply_delta(inbox, &delta(9, vec![again])).unwrap();
  assert_eq!(applied.messages[0].1, row_a);
  assert_eq!(applied.created, 0);

  // A label's light sync attaches known ids and reports the rest.
  let seen = Flags {
    seen: true,
    ..Flags::default()
  };
  let items = [
    KnownLocation {
      uid: 1,
      modseq: Some(4),
      flags: seen,
      gm_msgid: 1002,
    },
    KnownLocation {
      uid: 2,
      modseq: None,
      flags: Flags::default(),
      gm_msgid: 9999,
    },
  ];
  let unknown = store.attach_known(work, &items).unwrap();
  assert_eq!(unknown, vec![2]);
  let detail = store.message(row_b).unwrap().unwrap();
  assert!(
    detail
      .locations
      .iter()
      .any(|l| l.mailbox_id == work && l.uid == 1 && l.flags.seen)
  );
  // Attaching again only updates flags.
  assert_eq!(store.attach_known(work, &items[..1]).unwrap(), Vec::<u32>::new());
}

#[test]
fn known_message_ids_and_absent_filters() {
  let mut fixture = open();
  let store = &mut fixture.store;
  let boxes = store
    .sync_mailboxes(&[
      mailbox("INBOX", Some(MailboxRole::Inbox)),
      mailbox("[Gmail]/All Mail", Some(MailboxRole::AllMail)),
    ])
    .unwrap();
  let id = |path: &str| boxes.iter().find(|m| m.path == path).unwrap().id;
  let (inbox, all) = (id("INBOX"), id("[Gmail]/All Mail"));
  let in_inbox = new_message(
    1,
    envelope("a@example.com", "Still in inbox", BASE_DATE, riley(), jordan()),
  );
  let archived = new_message(
    2,
    envelope("b@example.com", "Archived already", BASE_DATE + 1, riley(), jordan()),
  );
  store
    .apply_delta(all, &delta(1, vec![in_inbox.clone(), archived]))
    .unwrap();
  store
    .apply_delta(inbox, &delta(2, vec![new_message(7, in_inbox.envelope.clone())]))
    .unwrap();

  let known = store
    .known_message_ids(&["<a@example.com>".to_owned(), "<zzz@example.com>".to_owned()])
    .unwrap();
  assert_eq!(
    known.into_iter().collect::<Vec<_>>(),
    vec!["<a@example.com>".to_owned()]
  );

  let page = store
    .list_threads(&ThreadListQuery {
      mailbox_ids: vec![all],
      absent_from_mailbox_ids: vec![inbox],
      limit: 10,
      ..ThreadListQuery::default()
    })
    .unwrap();
  assert_eq!(page.total, 1);
  assert_eq!(page.threads[0].subject, "Archived already");

  let hits = store
    .search(&SearchQuery {
      mailbox_ids: vec![all],
      absent_from_mailbox_ids: vec![inbox],
      limit: 10,
      ..SearchQuery::default()
    })
    .unwrap();
  assert_eq!(hits.len(), 1);
  assert_eq!(hits[0].subject, "Archived already");
}
