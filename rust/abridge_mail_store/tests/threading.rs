//! Thread joining across restarted chains, merges by reference with stable identifiers, separate notices, and thread
//! list filters.

mod common;

use abridge_mail_store::{Address, Envelope, Store, ThreadListQuery};
use common::{BASE_DATE, DAY, delta, envelope, jordan, new_message, open, reply, riley, standard_mailboxes};

const TICKET: &str = "Thank You for Contacting Home Charging Support [refid:00D5x.5003kQ]";

fn support() -> Address {
  Address {
    name: Some("Home Charging Support".to_owned()),
    address: "support@example.org".to_owned(),
  }
}

/// Stores `envelopes` (uids from 1) in `mailbox_id` and returns each message's thread id afterwards.
fn store_all(store: &mut Store, mailbox_id: i64, first_uid: u32, envelopes: Vec<Envelope>) -> Vec<i64> {
  let messages = envelopes
    .into_iter()
    .zip(first_uid..)
    .map(|(envelope, uid)| new_message(uid, envelope))
    .collect();
  let ids: Vec<i64> = store
    .apply_delta(mailbox_id, &delta(1, messages))
    .unwrap()
    .messages
    .into_iter()
    .map(|(_, id)| id)
    .collect();
  ids
    .into_iter()
    .map(|id| store.message(id).unwrap().unwrap().thread_id)
    .collect()
}

#[test]
fn a_restarted_support_chain_joins_the_earlier_thread() {
  let mut fixture = open();
  let store = &mut fixture.store;
  let (inbox, _, sent) = standard_mailboxes(store);
  store.set_owner_addresses(&["JPark@example.com".to_owned()]).unwrap();
  let first = store_all(
    store,
    inbox.id,
    1,
    vec![
      envelope("case-1@example.org", TICKET, BASE_DATE, support(), jordan()),
      reply(
        "jp-1@example.com",
        "case-1@example.org",
        &format!("Re: {TICKET}"),
        BASE_DATE + 3600,
        jordan(),
        support(),
      ),
    ],
  );
  assert_eq!(first[0], first[1]);
  let early = first[0];

  // Three days later the ticketing system starts a new chain under the same subject.
  let restarted = store_all(
    store,
    inbox.id,
    3,
    vec![envelope(
      "case-2@example.org",
      TICKET,
      BASE_DATE + 3 * DAY,
      support(),
      jordan(),
    )],
  );
  assert_ne!(restarted[0], early, "a non-reply never joins by subject");
  let late = restarted[0];

  let answered = store_all(
    store,
    sent.id,
    1,
    vec![reply(
      "jp-2@example.com",
      "case-2@example.org",
      &format!("Re: {TICKET}"),
      BASE_DATE + 3 * DAY + 4 * 3600,
      jordan(),
      support(),
    )],
  );
  assert_eq!(answered[0], early, "the reply joins both halves into the older thread");

  let detail = store.thread(early).unwrap().unwrap();
  assert_eq!(detail.messages.len(), 4);
  let through_old_id = store.thread(late).unwrap().unwrap();
  assert_eq!(
    through_old_id.summary.id, early,
    "the merged-away id resolves to the survivor"
  );
  assert_eq!(through_old_id.messages.len(), 4);
}

#[test]
fn a_reply_citing_unknown_messages_joins_by_subject() {
  let mut fixture = open();
  let store = &mut fixture.store;
  let (inbox, _, _) = standard_mailboxes(store);
  let threads = store_all(
    store,
    inbox.id,
    1,
    vec![
      envelope("case-1@example.org", TICKET, BASE_DATE, support(), jordan()),
      // No prefix, but it answers a message this cache never saw.
      reply(
        "case-3@example.org",
        "internal-77@example.org",
        TICKET,
        BASE_DATE + 3 * DAY,
        support(),
        jordan(),
      ),
    ],
  );
  assert_eq!(threads[0], threads[1]);
}

#[test]
fn a_late_reference_merges_threads_and_keeps_both_ids() {
  let mut fixture = open();
  let store = &mut fixture.store;
  let (inbox, _, _) = standard_mailboxes(store);
  let before = store_all(
    store,
    inbox.id,
    1,
    vec![
      envelope("plan-a@example.com", "Garage plan", BASE_DATE, riley(), jordan()),
      envelope(
        "plan-b@example.com",
        "Charger quote",
        BASE_DATE + DAY,
        riley(),
        jordan(),
      ),
    ],
  );
  assert_ne!(before[0], before[1]);
  let mut linking = envelope(
    "plan-c@example.com",
    "Garage plan and quote",
    BASE_DATE + 2 * DAY,
    jordan(),
    riley(),
  );
  linking.references = vec!["<plan-a@example.com>".to_owned(), "<plan-b@example.com>".to_owned()];
  let after = store_all(store, inbox.id, 3, vec![linking]);
  assert_eq!(after[0], before[0], "the older thread survives");
  for id in [before[0], before[1]] {
    let detail = store.thread(id).unwrap().unwrap();
    assert_eq!(detail.summary.id, before[0]);
    assert_eq!(detail.messages.len(), 3);
  }
}

#[test]
fn replies_from_different_people_do_not_join_through_the_owner() {
  let mut fixture = open();
  let store = &mut fixture.store;
  let (inbox, _, _) = standard_mailboxes(store);
  store.set_owner_addresses(&["jpark@example.com".to_owned()]).unwrap();
  let vendor = Address {
    name: Some("Pat Vendor".to_owned()),
    address: "pat@vendor.example".to_owned(),
  };
  let threads = store_all(
    store,
    inbox.id,
    1,
    vec![
      envelope("inv-1@example.com", "Re: Invoice", BASE_DATE, riley(), jordan()),
      envelope(
        "inv-2@vendor.example",
        "Re: Invoice",
        BASE_DATE + 5 * DAY,
        vendor,
        jordan(),
      ),
    ],
  );
  assert_ne!(threads[0], threads[1], "only the owner is shared");
  // The same correspondent replying again still joins.
  let again = store_all(
    store,
    inbox.id,
    3,
    vec![envelope(
      "inv-3@example.com",
      "Re: Invoice",
      BASE_DATE + 6 * DAY,
      jordan(),
      riley(),
    )],
  );
  assert_eq!(again[0], threads[0]);
}

#[test]
fn monthly_notices_with_one_subject_stay_separate() {
  let mut fixture = open();
  let store = &mut fixture.store;
  let (inbox, _, _) = standard_mailboxes(store);
  let billing = Address {
    name: Some("Utility Billing".to_owned()),
    address: "billing@example.net".to_owned(),
  };
  let threads = store_all(
    store,
    inbox.id,
    1,
    (0..3)
      .map(|month| {
        envelope(
          &format!("bill-{month}@example.net"),
          "Your paperless bill is ready",
          BASE_DATE + month * 30 * DAY,
          billing.clone(),
          jordan(),
        )
      })
      .collect(),
  );
  assert_ne!(threads[0], threads[1]);
  assert_ne!(threads[1], threads[2]);
  assert_ne!(threads[0], threads[2]);
}

#[test]
fn thread_lists_filter_by_date_and_size() {
  let mut fixture = open();
  let store = &mut fixture.store;
  let (inbox, archive, _) = standard_mailboxes(store);
  let long = store_all(
    store,
    inbox.id,
    1,
    vec![
      envelope("t1@example.com", "Lunch", BASE_DATE, riley(), jordan()),
      reply(
        "t2@example.com",
        "t1@example.com",
        "Re: Lunch",
        BASE_DATE + DAY,
        jordan(),
        riley(),
      ),
    ],
  );
  let single = store_all(
    store,
    archive.id,
    1,
    vec![envelope(
      "s1@example.com",
      "Train times",
      BASE_DATE + 5 * DAY,
      riley(),
      jordan(),
    )],
  );
  let ids = |query: ThreadListQuery| -> (Vec<i64>, u64) {
    let page = store.list_threads(&query).unwrap();
    (page.threads.iter().map(|thread| thread.id).collect(), page.total)
  };
  let both = vec![inbox.id, archive.id];
  let all = ThreadListQuery {
    mailbox_ids: both.clone(),
    limit: 10,
    ..ThreadListQuery::default()
  };
  assert_eq!(ids(all.clone()), (vec![single[0], long[0]], 2));
  let multi = ThreadListQuery {
    min_message_count: Some(2),
    ..all.clone()
  };
  assert_eq!(ids(multi), (vec![long[0]], 1));
  let recent = ThreadListQuery {
    after: Some(BASE_DATE + 2 * DAY),
    ..all.clone()
  };
  assert_eq!(ids(recent), (vec![single[0]], 1));
  let older = ThreadListQuery {
    before: Some(BASE_DATE + 2 * DAY),
    ..all.clone()
  };
  assert_eq!(ids(older), (vec![long[0]], 1));
  let one_mailbox = ThreadListQuery {
    mailbox_ids: vec![inbox.id],
    after: Some(BASE_DATE + DAY),
    min_message_count: Some(2),
    limit: 10,
    ..ThreadListQuery::default()
  };
  assert_eq!(ids(one_mailbox), (vec![long[0]], 1));
  assert_eq!(
    ids(ThreadListQuery {
      mailbox_ids: vec![],
      ..all
    }),
    (vec![], 0)
  );
}
