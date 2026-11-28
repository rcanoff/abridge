//! 50k synthetic messages: thread listing and a filtered FTS query stay well under a second in a debug build.

mod common;

use std::time::{Duration, Instant};

use abridge_mail_store::{Address, Flags, SearchQuery, SyncDelta, ThreadListQuery};
use common::{BASE_DATE, body, envelope, new_message, open, reply, standard_mailboxes};

const MESSAGES: u32 = 50_000;
const BATCH: u32 = 1_000;
const BODIES: u32 = 5_000;
const BUDGET: Duration = Duration::from_millis(500);

const WORDS: [&str; 12] = [
  "invoice", "roadmap", "harbor", "budget", "lantern", "meeting", "review", "travel", "ledger", "garden", "orbit",
  "cobalt",
];

fn person(n: u32) -> Address {
  Address {
    name: Some(format!("Person {n}")),
    address: format!("person{n}@example.com"),
  }
}

#[test]
fn fifty_thousand_messages_stay_fast() {
  let mut fixture = open();
  let store = &mut fixture.store;
  let (inbox, _, _) = standard_mailboxes(store);
  let started = Instant::now();
  // Newest first, as the sync engine fetches: every fifth message starts a thread, the next four reply to it.
  let mut uid = MESSAGES;
  while uid > 0 {
    let batch = (uid.saturating_sub(BATCH) + 1..=uid)
      .rev()
      .map(|n| {
        let root = n - (n - 1) % 5;
        let word = WORDS[usize::try_from(n).unwrap() % WORDS.len()];
        let subject = format!("{word} topic {root}");
        let date = BASE_DATE + i64::from(n) * 60;
        let envelope = if n == root {
          envelope(
            &format!("m{n}@example.com"),
            &subject,
            date,
            person(n % 300),
            person(n % 7),
          )
        } else {
          reply(
            &format!("m{n}@example.com"),
            &format!("m{}@example.com", n - 1),
            &format!("Re: {subject}"),
            date,
            person(n % 300),
            person(n % 7),
          )
        };
        let mut message = new_message(n, envelope);
        message.flags = Flags {
          seen: n % 5 != 2,
          flagged: n % 97 == 0,
          ..Flags::default()
        };
        message
      })
      .collect();
    store
      .apply_delta(
        inbox.id,
        &SyncDelta {
          uidvalidity: 1,
          new_messages: batch,
          ..SyncDelta::default()
        },
      )
      .unwrap();
    uid = uid.saturating_sub(BATCH);
  }
  let pending = store.messages_needing_body(abridge_mail_store::MAX_PAGE_LIMIT).unwrap();
  assert_eq!(pending.len(), abridge_mail_store::MAX_PAGE_LIMIT);
  for n in (MESSAGES - BODIES + 1)..=MESSAGES {
    let id = store.message_at(inbox.id, n).unwrap().unwrap();
    let word = WORDS[usize::try_from(n * 7).unwrap() % WORDS.len()];
    store
      .set_body(
        id,
        &body(&format!("Notes about the {word} plan, item {n}, with ação items.")),
      )
      .unwrap();
  }
  println!(
    "seeded {MESSAGES} messages ({BODIES} bodies) in {:?}",
    started.elapsed()
  );
  let stats = store.stats().unwrap();
  assert_eq!(stats.message_count, u64::from(MESSAGES));
  assert_eq!(stats.thread_count, u64::from(MESSAGES / 5));

  let started = Instant::now();
  let page = store
    .list_threads(&ThreadListQuery {
      mailbox_ids: vec![inbox.id],
      limit: 50,
      ..ThreadListQuery::default()
    })
    .unwrap();
  let first_page = started.elapsed();
  assert_eq!(page.threads.len(), 50);
  assert_eq!(page.total, u64::from(MESSAGES / 5));
  assert_eq!(page.threads[0].message_count, 5);
  assert!(
    page
      .threads
      .windows(2)
      .all(|pair| pair[0].last_date >= pair[1].last_date)
  );

  let started = Instant::now();
  let deep = store
    .list_threads(&ThreadListQuery {
      mailbox_ids: vec![inbox.id],
      unread_only: true,
      limit: 50,
      offset: 5_000,
      ..ThreadListQuery::default()
    })
    .unwrap();
  let deep_unread = started.elapsed();
  assert_eq!(deep.threads.len(), 50);

  let started = Instant::now();
  let hits = store
    .search(&SearchQuery {
      text: "roadmap".to_owned(),
      mailbox_ids: vec![inbox.id],
      unread: Some(true),
      after: Some(BASE_DATE),
      limit: 50,
      ..SearchQuery::default()
    })
    .unwrap();
  let filtered_fts = started.elapsed();
  assert_eq!(hits.len(), 50);

  let started = Instant::now();
  let body_hits = store
    .search(&SearchQuery {
      text: "acao plan".to_owned(),
      from: Some("person 12".to_owned()),
      limit: 50,
      ..SearchQuery::default()
    })
    .unwrap();
  let body_fts = started.elapsed();
  assert!(!body_hits.is_empty());

  let started = Instant::now();
  let structured = store
    .search(&SearchQuery {
      flagged: Some(true),
      mailbox_ids: vec![inbox.id],
      limit: 50,
      ..SearchQuery::default()
    })
    .unwrap();
  let structured_only = started.elapsed();
  assert_eq!(structured.len(), 50);

  let started = Instant::now();
  let mailboxes = store.mailboxes().unwrap();
  let mailbox_counts = started.elapsed();
  assert_eq!(
    mailboxes.iter().find(|mailbox| mailbox.id == inbox.id).unwrap().total,
    u64::from(MESSAGES)
  );

  println!(
    "list_threads first page {first_page:?}, unread page at offset 5000 {deep_unread:?}, filtered FTS {filtered_fts:?}, \
     body+from FTS {body_fts:?}, structured-only {structured_only:?}, mailbox counts {mailbox_counts:?}"
  );
  for (name, elapsed) in [
    ("list_threads", first_page),
    ("unread list_threads", deep_unread),
    ("filtered FTS", filtered_fts),
    ("body FTS", body_fts),
    ("structured search", structured_only),
    ("mailbox counts", mailbox_counts),
  ] {
    assert!(elapsed < BUDGET, "{name} took {elapsed:?}");
  }
}
