//! Sync deltas, identity across moves, threading, FTS (diacritics, prefixes, filters), bodies, attachments, outbox.

mod common;

use abridge_mail_store::{
  AttachmentInput, AttachmentLike, BodyState, FlagChange, FlagEdit, Flags, Identifier, IdentifierKind, LocationMove,
  MailboxRole, SearchQuery, Store, SyncDelta, TermMatch, ThreadListQuery,
};
use common::{
  BASE_DATE, DAY, body, delta, envelope, jordan, mailbox, new_message, open, reply, riley, standard_mailboxes,
};

fn threads(store: &Store, mailbox_id: i64, unread_only: bool) -> Vec<i64> {
  let query = ThreadListQuery {
    mailbox_ids: vec![mailbox_id],
    unread_only,
    limit: 50,
    ..ThreadListQuery::default()
  };
  store
    .list_threads(&query)
    .unwrap()
    .threads
    .into_iter()
    .map(|thread| thread.id)
    .collect()
}

fn search(store: &Store, query: SearchQuery) -> Vec<i64> {
  store
    .search(&SearchQuery { limit: 50, ..query })
    .unwrap()
    .into_iter()
    .map(|hit| hit.message_id)
    .collect()
}

fn text(text: &str) -> SearchQuery {
  SearchQuery {
    text: text.to_owned(),
    ..SearchQuery::default()
  }
}

#[test]
fn applies_new_flags_vanished_and_reconciliation() {
  let mut fixture = open();
  let store = &mut fixture.store;
  let (inbox, _, _) = standard_mailboxes(store);
  let messages = (1..=4)
    .map(|uid| {
      new_message(
        uid,
        envelope(
          &format!("m{uid}@example.com"),
          &format!("Note {uid}"),
          BASE_DATE + i64::from(uid),
          jordan(),
          riley(),
        ),
      )
    })
    .collect();
  let outcome = store
    .apply_delta(
      inbox.id,
      &SyncDelta {
        uidnext: Some(5),
        highestmodseq: Some(90),
        exists: Some(4),
        ..delta(7, messages)
      },
    )
    .unwrap();
  assert_eq!(outcome.created, 4);
  assert!(!outcome.uidvalidity_reset);
  let stored = store.mailbox(inbox.id).unwrap().unwrap();
  assert_eq!(
    (
      stored.uidvalidity,
      stored.uidnext,
      stored.highestmodseq,
      stored.server_exists
    ),
    (Some(7), Some(5), Some(90), Some(4))
  );
  assert_eq!((stored.total, stored.unread), (4, 4));

  let seen = Flags {
    seen: true,
    ..Flags::default()
  };
  let outcome = store
    .apply_delta(
      inbox.id,
      &SyncDelta {
        flag_changes: vec![
          FlagChange {
            uid: 1,
            modseq: Some(91),
            flags: seen,
          },
          FlagChange {
            uid: 99,
            modseq: None,
            flags: seen,
          },
        ],
        vanished: vec![2],
        highestmodseq: Some(92),
        ..delta(7, vec![])
      },
    )
    .unwrap();
  assert_eq!((outcome.flags_updated, outcome.removed), (1, 1));
  assert_eq!(store.known_uids(inbox.id).unwrap(), [1, 3, 4]);
  let stored = store.mailbox(inbox.id).unwrap().unwrap();
  assert_eq!((stored.total, stored.unread, stored.highestmodseq), (3, 2, Some(92)));

  // Reconciliation without QRESYNC: the server now only has 1 and 4.
  let outcome = store
    .apply_delta(
      inbox.id,
      &SyncDelta {
        all_uids: Some(vec![1, 4]),
        ..delta(7, vec![])
      },
    )
    .unwrap();
  assert_eq!(outcome.removed, 1);
  assert_eq!(store.known_uids(inbox.id).unwrap(), [1, 4]);
  assert_eq!(threads(store, inbox.id, false).len(), 2);
  assert_eq!(threads(store, inbox.id, true).len(), 1);
  assert_eq!(store.stats().unwrap().message_count, 2);
}

#[test]
fn uidvalidity_reset_drops_locations_and_keeps_identity() {
  let mut fixture = open();
  let store = &mut fixture.store;
  let (inbox, _, _) = standard_mailboxes(store);
  let first = store
    .apply_delta(
      inbox.id,
      &SyncDelta {
        highestmodseq: Some(50),
        ..delta(
          7,
          vec![new_message(
            10,
            envelope("keep@example.com", "Plan", BASE_DATE, jordan(), riley()),
          )],
        )
      },
    )
    .unwrap();
  let id = first.messages[0].1;
  // The server renumbered the mailbox: same message, new UID, new UIDVALIDITY.
  let outcome = store
    .apply_delta(
      inbox.id,
      &delta(
        8,
        vec![new_message(
          1,
          envelope("keep@example.com", "Plan", BASE_DATE, jordan(), riley()),
        )],
      ),
    )
    .unwrap();
  assert!(outcome.uidvalidity_reset);
  assert_eq!(outcome.removed, 1);
  assert_eq!(outcome.created, 0);
  assert_eq!(outcome.messages, [(1, id)]);
  assert_eq!(store.known_uids(inbox.id).unwrap(), [1]);
  let stored = store.mailbox(inbox.id).unwrap().unwrap();
  assert_eq!((stored.uidvalidity, stored.highestmodseq), (Some(8), None));
}

#[test]
fn identifiers_survive_moves() {
  let mut fixture = open();
  let store = &mut fixture.store;
  let (inbox, archive, _) = standard_mailboxes(store);
  let outcome = store
    .apply_delta(
      inbox.id,
      &delta(
        7,
        vec![
          new_message(
            1,
            envelope("a@example.com", "Contract draft", BASE_DATE, jordan(), riley()),
          ),
          new_message(
            2,
            envelope("b@example.com", "Invoice", BASE_DATE + 1, riley(), jordan()),
          ),
        ],
      ),
    )
    .unwrap();
  let (a, b) = (outcome.messages[0].1, outcome.messages[1].1);
  let thread_a = store.message(a).unwrap().unwrap().thread_id;
  let identifier = Identifier::new("ab12cd34", IdentifierKind::Message, a)
    .unwrap()
    .to_string();

  // MOVE with UIDPLUS: the location moves, the row stays.
  store
    .edit_flags(
      inbox.id,
      &[1],
      FlagEdit {
        flagged: Some(true),
        ..FlagEdit::default()
      },
    )
    .unwrap();
  assert_eq!(
    store
      .move_locations(
        inbox.id,
        archive.id,
        &[LocationMove {
          uid: 1,
          new_uid: Some(300)
        }]
      )
      .unwrap(),
    1
  );
  let moved = store.message(a).unwrap().unwrap();
  assert_eq!(moved.locations.len(), 1);
  assert_eq!(
    (moved.locations[0].mailbox_id, moved.locations[0].uid),
    (archive.id, 300)
  );
  assert!(moved.flags.flagged);
  assert_eq!(moved.thread_id, thread_a);
  assert_eq!(Identifier::parse(&identifier).unwrap().row_id, moved.id);
  assert_eq!(threads(store, archive.id, false), [thread_a]);

  // A move made by another client: vanished here, new there in a later sync.
  store
    .apply_delta(
      inbox.id,
      &SyncDelta {
        vanished: vec![2],
        ..delta(7, vec![])
      },
    )
    .unwrap();
  assert!(store.message(b).unwrap().unwrap().locations.is_empty());
  assert_eq!(store.stats().unwrap().message_count, 1, "orphans are not counted");
  let outcome = store
    .apply_delta(
      archive.id,
      &delta(
        3,
        vec![new_message(
          301,
          envelope("b@example.com", "Invoice", BASE_DATE + 1, riley(), jordan()),
        )],
      ),
    )
    .unwrap();
  assert_eq!(outcome.messages, [(301, b)]);
  assert_eq!(outcome.created, 0);
  assert_eq!(store.purge_orphans(i64::MAX).unwrap(), 0);

  // A message gone for good is purged with its index row and thread.
  store.remove_locations(archive.id, &[301]).unwrap();
  assert_eq!(store.purge_orphans(i64::MAX).unwrap(), 1);
  assert!(store.message(b).unwrap().is_none());
  assert!(search(store, text("invoice")).is_empty());
  assert_eq!(store.stats().unwrap().thread_count, 1);
}

#[test]
fn messages_without_message_id_use_a_content_hash() {
  let mut fixture = open();
  let store = &mut fixture.store;
  let (inbox, archive, _) = standard_mailboxes(store);
  let mut envelope = envelope("unused@example.com", "No id", BASE_DATE, jordan(), riley());
  envelope.message_id = None;
  let first = store
    .apply_delta(inbox.id, &delta(1, vec![new_message(1, envelope.clone())]))
    .unwrap();
  let second = store
    .apply_delta(archive.id, &delta(1, vec![new_message(9, envelope.clone())]))
    .unwrap();
  assert_eq!(first.messages[0].1, second.messages[0].1);
  envelope.subject = "Different".to_owned();
  let third = store
    .apply_delta(archive.id, &delta(1, vec![new_message(10, envelope)]))
    .unwrap();
  assert_ne!(third.messages[0].1, first.messages[0].1);
}

#[test]
fn threads_by_references_even_out_of_order() {
  let mut fixture = open();
  let store = &mut fixture.store;
  let (inbox, _, sent) = standard_mailboxes(store);
  // Newest-first sync: the reply to the reply arrives first, then the root, then the middle reply (in Sent).
  let outcome = store
    .apply_delta(
      inbox.id,
      &delta(
        1,
        vec![
          new_message(
            3,
            reply(
              "c@example.com",
              "b@example.com",
              "Re: Re: Kickoff",
              BASE_DATE + 2 * DAY,
              riley(),
              jordan(),
            ),
          ),
          new_message(1, envelope("a@example.com", "Kickoff", BASE_DATE, riley(), jordan())),
        ],
      ),
    )
    .unwrap();
  let (c, a) = (outcome.messages[0].1, outcome.messages[1].1);
  assert_ne!(
    store.message(c).unwrap().unwrap().thread_id,
    store.message(a).unwrap().unwrap().thread_id
  );
  let mut middle = reply(
    "b@example.com",
    "a@example.com",
    "Re: Kickoff",
    BASE_DATE + DAY,
    jordan(),
    riley(),
  );
  middle.references = vec!["<a@example.com>".to_owned()];
  let b = store
    .apply_delta(sent.id, &delta(1, vec![new_message(5, middle)]))
    .unwrap()
    .messages[0]
    .1;
  let thread = store.message(b).unwrap().unwrap().thread_id;
  for id in [a, c] {
    assert_eq!(store.message(id).unwrap().unwrap().thread_id, thread, "merged");
  }
  let detail = store.thread(thread).unwrap().unwrap();
  assert_eq!(
    detail.messages.iter().map(|message| message.id).collect::<Vec<_>>(),
    [a, b, c]
  );
  assert_eq!(detail.summary.subject, "Kickoff");
  assert_eq!(detail.summary.thread_message_count, 3);
  assert_eq!(detail.summary.participants, [riley(), jordan()]);
  assert_eq!(threads(store, inbox.id, false), [thread]);
  let page = store
    .list_threads(&ThreadListQuery {
      mailbox_ids: vec![inbox.id],
      limit: 10,
      ..ThreadListQuery::default()
    })
    .unwrap();
  assert_eq!(page.threads[0].message_count, 2, "two of the three are in the inbox");
  assert_eq!(page.threads[0].thread_message_count, 3);
  assert_eq!(store.stats().unwrap().thread_count, 1);
}

#[test]
fn threads_by_subject_fallback_with_shared_participant() {
  let mut fixture = open();
  let store = &mut fixture.store;
  let (inbox, _, _) = standard_mailboxes(store);
  let stranger = abridge_mail_store::Address {
    name: None,
    address: "news@example.net".to_owned(),
  };
  let mut no_refs = envelope(
    "r1@example.com",
    "RE: Budget review",
    BASE_DATE + DAY,
    jordan(),
    riley(),
  );
  no_refs.references.clear();
  let mut late = envelope(
    "r2@example.com",
    "Re: Budget review",
    BASE_DATE + 100 * DAY,
    jordan(),
    riley(),
  );
  late.references.clear();
  let ids = store
    .apply_delta(
      inbox.id,
      &delta(
        1,
        vec![
          new_message(
            1,
            envelope("root@example.com", "Budget review", BASE_DATE, riley(), jordan()),
          ),
          new_message(2, no_refs),
          new_message(
            3,
            envelope(
              "other@example.com",
              "Re: Budget review",
              BASE_DATE + DAY,
              stranger.clone(),
              stranger.clone(),
            ),
          ),
          new_message(
            4,
            envelope(
              "same@example.com",
              "Budget review",
              BASE_DATE + 2 * DAY,
              riley(),
              jordan(),
            ),
          ),
          new_message(5, late),
        ],
      ),
    )
    .unwrap()
    .messages
    .into_iter()
    .map(|(_, id)| store.message(id).unwrap().unwrap().thread_id)
    .collect::<Vec<_>>();
  assert_eq!(
    ids[0], ids[1],
    "reply without references joins by subject and participant"
  );
  assert_ne!(ids[0], ids[2], "no shared participant");
  assert_ne!(
    ids[0], ids[3],
    "a non-reply with the same subject starts its own thread"
  );
  assert_ne!(ids[0], ids[4], "outside the time window");
}

#[test]
fn list_threads_pages_newest_first() {
  let mut fixture = open();
  let store = &mut fixture.store;
  let (inbox, _, _) = standard_mailboxes(store);
  let messages = (1..=5)
    .map(|uid| {
      let mut message = new_message(
        uid,
        envelope(
          &format!("p{uid}@example.com"),
          &format!("Topic {uid}"),
          BASE_DATE + i64::from(uid) * DAY,
          jordan(),
          riley(),
        ),
      );
      message.flags.seen = uid % 2 == 0;
      message
    })
    .collect();
  store.apply_delta(inbox.id, &delta(1, messages)).unwrap();
  let page = store
    .list_threads(&ThreadListQuery {
      mailbox_ids: vec![inbox.id],
      limit: 2,
      offset: 1,
      ..ThreadListQuery::default()
    })
    .unwrap();
  assert_eq!(page.total, 5);
  assert_eq!(
    page
      .threads
      .iter()
      .map(|thread| thread.subject.as_str())
      .collect::<Vec<_>>(),
    ["Topic 4", "Topic 3"]
  );
  let unread = store
    .list_threads(&ThreadListQuery {
      mailbox_ids: vec![inbox.id],
      unread_only: true,
      limit: 10,
      ..ThreadListQuery::default()
    })
    .unwrap();
  assert_eq!(unread.total, 3);
  assert_eq!(
    unread
      .threads
      .iter()
      .map(|thread| thread.subject.as_str())
      .collect::<Vec<_>>(),
    ["Topic 5", "Topic 3", "Topic 1"]
  );
  // Marking read moves the thread out of the unread list.
  store
    .edit_flags(
      inbox.id,
      &[5],
      FlagEdit {
        seen: Some(true),
        ..FlagEdit::default()
      },
    )
    .unwrap();
  assert_eq!(threads(store, inbox.id, true).len(), 2);
  assert_eq!(store.mailbox(inbox.id).unwrap().unwrap().unread, 2);
}

#[test]
fn search_matches_diacritics_prefixes_and_filters() {
  let mut fixture = open();
  let store = &mut fixture.store;
  let (inbox, archive, _) = standard_mailboxes(store);
  let ids: Vec<i64> = store
    .apply_delta(
      inbox.id,
      &delta(
        1,
        vec![
          new_message(
            1,
            envelope("s1@example.com", "Reunião de ação", BASE_DATE, riley(), jordan()),
          ),
          new_message(
            2,
            envelope(
              "s2@example.com",
              "Quarterly numbers",
              BASE_DATE + DAY,
              jordan(),
              riley(),
            ),
          ),
          {
            let mut flagged = new_message(
              3,
              envelope(
                "s3@example.com",
                "Quarterly travel",
                BASE_DATE + 2 * DAY,
                riley(),
                jordan(),
              ),
            );
            flagged.flags = Flags {
              seen: true,
              flagged: true,
              ..Flags::default()
            };
            flagged
          },
        ],
      ),
    )
    .unwrap()
    .messages
    .into_iter()
    .map(|(_, id)| id)
    .collect();
  let archived = store
    .apply_delta(
      archive.id,
      &delta(
        1,
        vec![new_message(
          1,
          envelope(
            "s4@example.com",
            "Quarterly archive",
            BASE_DATE + 3 * DAY,
            riley(),
            jordan(),
          ),
        )],
      ),
    )
    .unwrap()
    .messages[0]
    .1;
  store
    .set_body(ids[1], &body("Revenue grew in the café segment"))
    .unwrap();

  assert_eq!(search(store, text("acao")), [ids[0]], "diacritics folded");
  assert_eq!(search(store, text("REUNIAO")), [ids[0]]);
  assert_eq!(search(store, text("cafe")), [ids[1]], "body indexed");
  assert_eq!(search(store, text("quart")).len(), 3, "prefix");
  assert_eq!(search(store, text("\"quarterly travel\"")), [ids[2]], "phrase");
  assert_eq!(
    search(store, text("rbrooks@example.com quart")).len(),
    3,
    "participant address"
  );
  assert_eq!(
    search(
      store,
      SearchQuery {
        text: "travel numbers".to_owned(),
        term_match: TermMatch::Any,
        ..SearchQuery::default()
      }
    )
    .len(),
    2
  );
  assert_eq!(
    search(
      store,
      SearchQuery {
        text: "quarterly".to_owned(),
        mailbox_ids: vec![inbox.id],
        ..SearchQuery::default()
      }
    ),
    [ids[2], ids[1]]
  );
  assert_eq!(
    search(
      store,
      SearchQuery {
        text: "quarterly".to_owned(),
        exclude_mailbox_ids: vec![inbox.id],
        ..SearchQuery::default()
      }
    ),
    [archived]
  );
  assert_eq!(
    search(
      store,
      SearchQuery {
        text: "quarterly".to_owned(),
        from: Some("riley".to_owned()),
        ..SearchQuery::default()
      }
    ),
    [archived, ids[2]]
  );
  assert_eq!(
    search(
      store,
      SearchQuery {
        to: Some("Riley Brooks".to_owned()),
        ..SearchQuery::default()
      }
    ),
    [ids[1]]
  );
  assert_eq!(
    search(
      store,
      SearchQuery {
        flagged: Some(true),
        ..SearchQuery::default()
      }
    ),
    [ids[2]],
    "structured only"
  );
  assert_eq!(
    search(
      store,
      SearchQuery {
        unread: Some(true),
        mailbox_ids: vec![inbox.id],
        ..SearchQuery::default()
      }
    ),
    [ids[1], ids[0]]
  );
  assert_eq!(
    search(
      store,
      SearchQuery {
        after: Some(BASE_DATE + DAY),
        before: Some(BASE_DATE + 3 * DAY),
        ..SearchQuery::default()
      }
    ),
    [ids[2], ids[1]]
  );
  assert!(
    search(
      store,
      SearchQuery {
        has_attachment: Some(true),
        ..SearchQuery::default()
      }
    )
    .is_empty()
  );
  assert_eq!(
    search(store, SearchQuery::default()).len(),
    4,
    "no filters: everything, newest first"
  );
  assert!(
    search(store, text("\" OR * NEAR( -- ^")).is_empty(),
    "operators are quoted, never FTS5 syntax"
  );
  assert_eq!(
    search(store, text("-- ^ * :")).len(),
    4,
    "punctuation alone leaves no terms"
  );

  let hit = store
    .search(&SearchQuery {
      text: "cafe".to_owned(),
      limit: 5,
      ..SearchQuery::default()
    })
    .unwrap()
    .remove(0);
  assert!(hit.rank.is_some());
  assert_eq!(hit.subject, "Quarterly numbers");
  assert_eq!(hit.from, [jordan()]);
  assert_eq!(hit.to, [riley()]);
  assert_eq!(hit.body_markdown.as_deref(), Some("Revenue grew in the café segment"));
  assert_eq!(hit.mailbox_ids, [inbox.id]);
}

#[test]
fn bodies_and_attachments_are_cached_lazily() {
  let mut fixture = open();
  let store = &mut fixture.store;
  let (inbox, _, _) = standard_mailboxes(store);
  let ids: Vec<i64> = store
    .apply_delta(
      inbox.id,
      &delta(
        1,
        vec![
          new_message(1, envelope("old@example.com", "Older", BASE_DATE, jordan(), riley())),
          new_message(
            2,
            envelope("new@example.com", "Newer", BASE_DATE + DAY, jordan(), riley()),
          ),
        ],
      ),
    )
    .unwrap()
    .messages
    .into_iter()
    .map(|(_, id)| id)
    .collect();
  let pending = store.messages_needing_body(10).unwrap();
  assert_eq!(
    pending.iter().map(|target| target.message_id).collect::<Vec<_>>(),
    [ids[1], ids[0]]
  );
  assert_eq!(
    (pending[0].mailbox_path.as_str(), pending[0].uid, pending[0].uidvalidity),
    ("INBOX", 2, Some(1))
  );

  let attachment = |part: &str, bytes: Option<Vec<u8>>| AttachmentInput {
    part_path: part.to_owned(),
    filename: Some(format!("statement{part}.pdf")),
    mime_type: "application/pdf".to_owned(),
    // An estimate from BODYSTRUCTURE, before the bytes are fetched.
    size: Some(6),
    content_id: None,
    inline: false,
    bytes,
    extracted_text: None,
  };
  let mut parsed = body("See the statement");
  parsed.state = BodyState::Text;
  parsed.attachments = vec![attachment("2", None), attachment("10", None), attachment("3", None)];
  let infos = store.set_body(ids[1], &parsed).unwrap();
  let parts: Vec<&str> = infos.iter().map(|info| info.part_path.as_str()).collect();
  assert_eq!(parts, ["2", "3", "10"], "MIME part order, numerically");
  assert!(!infos[0].has_bytes);
  let attachment_id = infos[0].id;
  assert_eq!(
    search(store, text("statement2.pdf")),
    [ids[1]],
    "file names are indexed"
  );

  store.set_attachment_bytes(attachment_id, b"%PDF").unwrap();
  let exact = |store: &abridge_mail_store::Store| store.message(ids[1]).unwrap().unwrap().attachments[0].size;
  assert_eq!(exact(store), Some(4), "the exact size replaces the estimate");
  store
    .set_attachment_text(attachment_id, "Balance due on the thirtieth")
    .unwrap();
  assert_eq!(search(store, text("thirtieth")), [ids[1]], "extracted text is indexed");
  // Setting the body again (full fetch) keeps the row id and the cached content.
  parsed.state = BodyState::Full;
  let infos = store.set_body(ids[1], &parsed).unwrap();
  assert_eq!(infos[0].id, attachment_id);
  let cached = store.attachment(attachment_id).unwrap().unwrap();
  assert_eq!(cached.bytes.as_deref(), Some(&b"%PDF"[..]));
  assert_eq!(cached.extracted_text.as_deref(), Some("Balance due on the thirtieth"));
  assert_eq!(
    cached.info.size,
    Some(4),
    "a later estimate does not replace the exact size"
  );
  let detail = store.message(ids[1]).unwrap().unwrap();
  assert_eq!(detail.body_state, BodyState::Full);
  assert_eq!(detail.body.unwrap().markdown, "See the statement");
  assert!(detail.envelope.has_attachments);
  assert!(store.thread(detail.thread_id).unwrap().unwrap().summary.has_attachments);

  store.mark_body_failed(ids[0]).unwrap();
  assert!(store.messages_needing_body(10).unwrap().is_empty());
  assert_eq!(store.stats().unwrap().indexed_count, 1);
  assert!(
    store
      .set_body(
        ids[0],
        &abridge_mail_store::BodyInput {
          state: BodyState::Missing,
          ..body("x")
        }
      )
      .is_err()
  );
  assert_eq!(store.set_attachment_bytes(9999, b"x").unwrap_err().code(), "not_found");
}

#[test]
fn inbox_bodies_are_fetched_first() {
  let mut fixture = open();
  let store = &mut fixture.store;
  let (inbox, archive, _) = standard_mailboxes(store);
  let archived = store
    .apply_delta(
      archive.id,
      &delta(
        1,
        vec![new_message(
          1,
          envelope("new@example.com", "Newest", BASE_DATE + DAY, riley(), jordan()),
        )],
      ),
    )
    .unwrap()
    .messages[0]
    .1;
  let inboxed = store
    .apply_delta(
      inbox.id,
      &delta(
        1,
        vec![new_message(
          1,
          envelope("old@example.com", "Older", BASE_DATE, riley(), jordan()),
        )],
      ),
    )
    .unwrap()
    .messages[0]
    .1;
  let order: Vec<i64> = store
    .messages_needing_body(10)
    .unwrap()
    .iter()
    .map(|target| target.message_id)
    .collect();
  assert_eq!(order, [inboxed, archived]);
  assert_eq!(store.messages_needing_body(1).unwrap()[0].message_id, inboxed);
}

#[test]
fn attachments_listed_from_metadata_are_searchable_and_filterable() {
  let mut fixture = open();
  let store = &mut fixture.store;
  let (inbox, archive, _) = standard_mailboxes(store);
  let mut with_files = envelope("files@example.com", "Your order", BASE_DATE, riley(), jordan());
  with_files.has_attachments = true;
  let order = store
    .apply_delta(inbox.id, &delta(1, vec![new_message(1, with_files)]))
    .unwrap()
    .messages[0]
    .1;
  let other = store
    .apply_delta(
      archive.id,
      &delta(
        1,
        vec![new_message(
          1,
          envelope("plain@example.com", "Hello", BASE_DATE + DAY, riley(), jordan()),
        )],
      ),
    )
    .unwrap()
    .messages[0]
    .1;
  let planned = |part: &str, name: &str, mime: &str| AttachmentInput {
    part_path: part.to_owned(),
    filename: Some(name.to_owned()),
    mime_type: mime.to_owned(),
    size: Some(10),
    content_id: None,
    inline: false,
    bytes: None,
    extracted_text: None,
  };
  store
    .plan_attachments(
      order,
      &[
        planned("2", "InvoiceINV-US691283.pdf", "application/pdf"),
        planned("3", "WP_20130629_010.jpg", "image/jpeg"),
      ],
    )
    .unwrap();
  assert_eq!(store.message(order).unwrap().unwrap().attachments.len(), 2);
  assert_eq!(
    search(store, text("us691283")),
    [order],
    "file names are indexed before the body"
  );
  assert_eq!(search(store, text("jpg")), [order]);

  let like = |prefixes: &[&str], extensions: &[&str]| SearchQuery {
    attachment_like: Some(AttachmentLike {
      mime_prefixes: prefixes.iter().map(|p| (*p).to_owned()).collect(),
      extensions: extensions.iter().map(|e| (*e).to_owned()).collect(),
    }),
    limit: 10,
    ..SearchQuery::default()
  };
  assert_eq!(search(store, like(&["image/"], &[])), [order]);
  assert_eq!(search(store, like(&["audio/"], &["mp3"])), Vec::<i64>::new());
  assert_eq!(store.search_count(&like(&[], &["pdf"])).unwrap(), 1);
  assert_eq!(store.search_count(&SearchQuery::default()).unwrap(), 2);

  let across = store
    .list_threads(&ThreadListQuery {
      mailbox_ids: vec![inbox.id, archive.id],
      limit: 1,
      ..ThreadListQuery::default()
    })
    .unwrap();
  assert_eq!(across.total, 2);
  let newest = store.message(other).unwrap().unwrap().thread_id;
  assert_eq!(across.threads[0].id, newest, "newest first across mailboxes");
  let unread = ThreadListQuery {
    mailbox_ids: vec![inbox.id, archive.id],
    unread_only: true,
    limit: 10,
    ..ThreadListQuery::default()
  };
  assert_eq!(store.list_threads(&unread).unwrap().total, 2);
}

#[test]
fn mailboxes_resolve_by_path_or_role_and_stale_ones_are_removed() {
  let mut fixture = open();
  let store = &mut fixture.store;
  let (inbox, archive, _) = standard_mailboxes(store);
  store
    .apply_delta(
      archive.id,
      &delta(
        1,
        vec![new_message(
          1,
          envelope("x@example.com", "Kept", BASE_DATE, jordan(), riley()),
        )],
      ),
    )
    .unwrap();
  assert_eq!(store.resolve_mailbox("inbox").unwrap().unwrap().id, inbox.id);
  assert_eq!(store.resolve_mailbox("Archive").unwrap().unwrap().id, archive.id);
  assert_eq!(store.resolve_mailbox("archive").unwrap().unwrap().id, archive.id);
  assert_eq!(
    store.resolve_mailbox("sent").unwrap().unwrap().role,
    Some(MailboxRole::Sent)
  );
  assert!(store.resolve_mailbox("Nowhere").unwrap().is_none());
  let remaining = store
    .sync_mailboxes(&[mailbox("INBOX", Some(MailboxRole::Inbox))])
    .unwrap();
  assert_eq!(remaining.len(), 1);
  assert_eq!(remaining[0].id, inbox.id);
  assert_eq!(store.mailboxes().unwrap().len(), 1);
  assert_eq!(store.stats().unwrap().message_count, 0);
}

#[test]
fn sync_state_and_outbox_round_trip() {
  let mut fixture = open();
  let store = &mut fixture.store;
  store.set_sync_value("last_full_sync", "1790000000").unwrap();
  assert_eq!(
    store.sync_value("last_full_sync").unwrap().as_deref(),
    Some("1790000000")
  );
  store.delete_sync_value("last_full_sync").unwrap();
  assert!(store.sync_value("last_full_sync").unwrap().is_none());

  let id = store.enqueue_operation("append_draft", b"payload").unwrap();
  let due = store.due_operations(i64::MAX, 10).unwrap();
  assert_eq!(
    (due.len(), due[0].kind.as_str(), due[0].payload.as_slice()),
    (1, "append_draft", &b"payload"[..])
  );
  store
    .record_operation_failure(id, "connect_timeout", i64::MAX - 1)
    .unwrap();
  assert!(store.due_operations(0, 10).unwrap().is_empty());
  assert_eq!(store.due_operations(i64::MAX, 10).unwrap()[0].attempts, 1);
  store.complete_operation(id).unwrap();
  assert!(store.due_operations(i64::MAX, 10).unwrap().is_empty());
}

#[test]
fn own_sender_name_is_the_newest_named_owner_in_sent() {
  let mut fixture = open();
  let store = &mut fixture.store;
  let (inbox, _, sent) = standard_mailboxes(store);
  store.set_owner_addresses(&["jpark@example.com".to_owned()]).unwrap();
  assert_eq!(store.own_sender_name().unwrap(), None);
  let named = |name: Option<&str>, address: &str| abridge_mail_store::Address {
    name: name.map(str::to_owned),
    address: address.to_owned(),
  };
  store
    .apply_delta(
      sent.id,
      &delta(
        1,
        vec![
          new_message(1, envelope("s1@example.com", "Old", BASE_DATE, jordan(), riley())),
          new_message(
            2,
            envelope(
              "s2@example.com",
              "New",
              BASE_DATE + DAY,
              named(Some("Jordan A Park"), "JPark@example.com"),
              riley(),
            ),
          ),
          new_message(
            3,
            envelope(
              "s3@example.com",
              "Bare",
              BASE_DATE + 2 * DAY,
              named(Some("  "), "jpark@example.com"),
              riley(),
            ),
          ),
          new_message(
            4,
            envelope("s4@example.com", "Other", BASE_DATE + 3 * DAY, riley(), jordan()),
          ),
        ],
      ),
    )
    .unwrap();
  store
    .apply_delta(
      inbox.id,
      &delta(
        1,
        vec![new_message(
          1,
          envelope(
            "i1@example.com",
            "In",
            BASE_DATE + 4 * DAY,
            named(Some("Jordan Inbox"), "jpark@example.com"),
            riley(),
          ),
        )],
      ),
    )
    .unwrap();
  assert_eq!(store.own_sender_name().unwrap().as_deref(), Some("Jordan A Park"));
}
