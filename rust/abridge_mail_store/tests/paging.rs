//! A store page bounds data loaded at once, not the set of messages or threads a reader can reach.

mod common;

use abridge_mail_store::{MAX_PAGE_LIMIT, SearchQuery, Store, ThreadListQuery};
use common::{BASE_DATE, delta, envelope, jordan, key, new_message, open, riley, standard_mailboxes};

#[test]
fn paging_preserves_date_ties_and_distinct_threads() {
  let mut fixture = open();
  let store = &mut fixture.store;
  let (inbox, _, _) = standard_mailboxes(store);
  let messages = (1..=503)
    .map(|n| {
      let id = format!("m{n}@example.com");
      new_message(n, envelope(&id, &format!("Receipt {n}"), BASE_DATE, riley(), jordan()))
    })
    .collect();
  store.apply_delta(inbox.id, &delta(1, messages)).unwrap();
  let query = SearchQuery {
    mailbox_ids: vec![inbox.id],
    subject: Some("receipt".into()),
    limit: usize::MAX,
    ..SearchQuery::default()
  };
  let mut batches = Vec::new();
  store
    .search_batches(&query, |batch| {
      assert!(batch.len() <= MAX_PAGE_LIMIT);
      batches.extend(batch.into_iter().map(|candidate| candidate.subject));
    })
    .unwrap();
  assert_eq!(batches.len(), 503);
  assert_eq!(batches[499..], ["Receipt 4", "Receipt 3", "Receipt 2", "Receipt 1"]);
  let mut subjects = Vec::new();
  let total = store
    .thread_window(
      &ThreadListQuery {
        mailbox_ids: vec![inbox.id],
        offset: 500,
        limit: 100,
        ..ThreadListQuery::default()
      },
      Some(&query),
      |_, _| true,
      |_| true,
      |summary| subjects.push(summary.subject),
    )
    .unwrap();
  assert_eq!(total, 503);
  assert_eq!(subjects, ["Receipt 3", "Receipt 2", "Receipt 1"]);
}

#[test]
fn merge_windows_ignore_concurrent_inserts_at_the_batch_boundary() {
  let mut fixture = open();
  let store = &mut fixture.store;
  let (inbox, _, _) = standard_mailboxes(store);
  let message = |n: u32| {
    let id = format!("m{n}@example.com");
    new_message(
      n,
      envelope(
        &id,
        &format!("Receipt {n}"),
        BASE_DATE + i64::from(n),
        riley(),
        jordan(),
      ),
    )
  };
  store
    .apply_delta(inbox.id, &delta(1, (1..=503).map(message).collect()))
    .unwrap();
  let mut writer = Store::open(&fixture.path, &key()).unwrap();
  let mut messages = Vec::new();
  let total = store
    .search_window(
      &SearchQuery {
        mailbox_ids: vec![inbox.id],
        limit: 550,
        ..SearchQuery::default()
      },
      |candidate| {
        messages.push(candidate.subject);
        if messages.len() == 500 {
          writer.apply_delta(inbox.id, &delta(1, vec![message(504)])).unwrap();
        }
      },
    )
    .unwrap();
  assert_eq!(total, 503);
  assert_eq!(messages[499..], ["Receipt 4", "Receipt 3", "Receipt 2", "Receipt 1"]);
  let mut threads = Vec::new();
  let total = store
    .thread_window(
      &ThreadListQuery {
        mailbox_ids: vec![inbox.id],
        limit: 550,
        ..ThreadListQuery::default()
      },
      None,
      |_, _| true,
      |_| true,
      |summary| {
        threads.push(summary.subject);
        if threads.len() == 500 {
          writer.apply_delta(inbox.id, &delta(1, vec![message(505)])).unwrap();
        }
      },
    )
    .unwrap();
  assert_eq!(total, 504);
  assert_eq!(
    threads[499..],
    ["Receipt 5", "Receipt 4", "Receipt 3", "Receipt 2", "Receipt 1"]
  );
}
