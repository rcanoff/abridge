//! Sends by an agent limited to selected conversations. Fixture stores and a fake script runner only.

use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::super::fixture::{
  DIRECT, Fixture, GROUP, JORDAN, Msg, SMS, insert_attachment, insert_message, sample_store,
};
use super::super::osascript::{RunnerGuard, ScriptOutcome, parse_outcome, set_runner_for_test};
use super::super::send_tests::RUN_ON_SETTLE;
use super::super::{Context, MessagesError, settings_chats, store};
use super::{MAX_FILE_BYTES, chat_by_guid, check_file, send_message, set_test_budget, stage_files};
use crate::approval::tests::with_review;

const JORDAN_SMS: &str = "SMS;-;+15555550101";

type Requests = Arc<Mutex<Vec<Value>>>;

fn runner(answer: impl Fn(&Value) -> Result<ScriptOutcome, MessagesError> + Send + 'static) -> (Requests, RunnerGuard) {
  let requests = Requests::default();
  let seen = Arc::clone(&requests);
  let guard = set_runner_for_test(move |request| {
    seen.lock().unwrap().push(request.clone());
    answer(request)
  });
  (requests, guard)
}

fn deliver(path: &Path, request: &Value) -> Result<ScriptOutcome, MessagesError> {
  let conn = Connection::open(path).unwrap();
  let (chat, service): (i64, String) = conn
    .query_row(
      "SELECT ROWID, service_name FROM chat WHERE guid = ?1",
      params![request["chat_guid"].as_str().expect("only existing chats")],
      |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .unwrap();
  insert_message(
    &conn,
    &Msg {
      guid: "SCOPED-SEND",
      chat,
      text: request["text"].as_str(),
      minute: 500,
      from_me: true,
      delivered: true,
      service: &service,
      ..Msg::default()
    },
  );
  Ok(ScriptOutcome::Accepted { sent: 1 })
}

fn delivering(store: &Fixture) -> (Requests, RunnerGuard) {
  let path = store.path.clone();
  runner(move |request| deliver(&path, request))
}

/// The Settings IDs are opaque: find the one that reveals this chat.
fn id_of(path: &Path, guid: &str) -> String {
  settings_chats(path)
    .unwrap()
    .into_iter()
    .map(|choice| choice.id)
    .find(|id| {
      store::with_scoped_snapshot(path, Some(std::slice::from_ref(id)), |conn| chat_by_guid(conn, guid)).is_ok()
    })
    .expect("selectable chat")
}

fn send(store: &Fixture, ids: &[String], arguments: &Value) -> Result<Value, MessagesError> {
  send_message(&store.path, arguments, &context(ids), None)
}

fn context(ids: &[String]) -> Context<'_> {
  Context {
    chat_ids: Some(ids),
    ..Context::store_only()
  }
}

fn home_file(store: &Fixture, name: &str) -> PathBuf {
  let path = store::home_of(&store.path).unwrap().join(name);
  std::fs::write(&path, b"fixture").unwrap();
  path
}

fn staged(store: &Fixture) -> usize {
  std::fs::read_dir(store.path.with_file_name("Attachments").join("abridge")).map_or(0, Iterator::count)
}

fn add_jordan_sms(store: &Fixture) {
  let conn = store.connection();
  conn
    .execute("INSERT INTO handle (id, service) VALUES (?1, 'SMS')", params![JORDAN])
    .unwrap();
  let handle = conn.last_insert_rowid();
  conn
    .execute(
      "INSERT INTO chat (guid, style, service_name, chat_identifier) VALUES (?1, 45, 'SMS', ?2)",
      params![JORDAN_SMS, JORDAN],
    )
    .unwrap();
  let chat = conn.last_insert_rowid();
  conn
    .execute(
      "INSERT INTO chat_handle_join (chat_id, handle_id) VALUES (?1, ?2)",
      params![chat, handle],
    )
    .unwrap();
  insert_message(
    &conn,
    &Msg {
      guid: "SMS-JORDAN",
      chat,
      handle,
      text: Some("Newest thread"),
      minute: 300,
      service: "SMS",
      ..Msg::default()
    },
  );
}

#[test]
fn every_selector_targets_the_selected_chat() {
  for selector in [
    json!({ "to": "+1 (555) 555-0101" }),
    json!({ "to": JORDAN, "service": "imessage" }),
    json!({ "chat_name": "+1 555 555 0101" }),
    json!({ "chat_identifier": DIRECT }),
  ] {
    let store = sample_store();
    let (requests, _guard) = delivering(&store);
    let mut arguments = selector;
    arguments["text"] = "Hello".into();
    let sent = send(&store, &[id_of(&store.path, DIRECT)], &arguments).expect("sent");
    assert_eq!(sent["chat"]["chat_identifier"], DIRECT);
    // Never the recipient path, and always the live audience check, even without Ask.
    assert_eq!(
      *requests.lock().unwrap(),
      [json!({
        "chat_guid": DIRECT, "text": "Hello", "files": [], "service": null, "expected_handles": [JORDAN],
        "expected_service": "imessage"
      })]
    );
  }
}

#[test]
fn a_selected_group_guards_every_member() {
  let store = sample_store();
  let (requests, _guard) = delivering(&store);
  let ids = [id_of(&store.path, GROUP)];
  send(&store, &ids, &json!({ "chat_name": "Trip Crew", "text": "Hello" })).expect("sent");
  let request = requests.lock().unwrap()[0].clone();
  assert_eq!(request["chat_guid"], GROUP);
  assert_eq!(request["expected_handles"].as_array().map(Vec::len), Some(3));
}

#[test]
fn the_script_gets_the_selected_chats_known_service() {
  for (stored, expected) in [("SMS", Some("sms")), ("RCS", Some("rcs")), ("Jabber", None)] {
    let store = sample_store();
    store
      .connection()
      .execute("UPDATE chat SET service_name = ?1 WHERE ROWID = 1", params![stored])
      .unwrap();
    let (requests, _guard) = delivering(&store);
    let ids = [id_of(&store.path, DIRECT)];
    let result = send(&store, &ids, &json!({ "chat_identifier": DIRECT, "text": "Hello" }));
    let requests = requests.lock().unwrap();
    if let Some(expected) = expected {
      result.expect("sent");
      assert_eq!(requests[0]["expected_service"], expected);
    } else {
      assert_eq!(result.expect_err("unknown service").code, "chat_not_found");
      assert!(requests.is_empty());
    }
  }
}

#[test]
fn a_malformed_handle_never_names_a_selected_group() {
  for name in [
    "12345",
    "(555) 01",
    "jordan @example.com",
    "+1 (555) 555-0101 x42",
    "(555) 555-0101 ext. 4a",
    "(555) 555-0101 home",
    "12345 x42",
    "+ Friends",
  ] {
    let store = sample_store();
    store
      .connection()
      .execute(
        "UPDATE chat SET display_name = ?1 WHERE guid = ?2",
        params![name, GROUP],
      )
      .unwrap();
    let (requests, _guard) = delivering(&store);
    let ids = [id_of(&store.path, GROUP)];
    let arguments = json!({ "chat_name": name, "text": "Hello" });
    let error = send(&store, &ids, &arguments).expect_err(name);
    assert_eq!(error.code, "chat_not_found");
    assert!(error.message.contains("nothing was sent"), "{}", error.message);
    assert!(requests.lock().unwrap().is_empty());

    // An agent with every chat still sends to the group by that name.
    send_message(&store.path, &arguments, &Context::store_only(), None).expect("sent");
    assert_eq!(requests.lock().unwrap()[0]["chat_guid"], GROUP);
  }
}

#[test]
fn a_group_name_may_contain_digits() {
  for name in ["Trip 2026", "2026-2027 Ski Trip", "5 x 5 Club", "1st Avenue"] {
    let store = sample_store();
    store
      .connection()
      .execute(
        "UPDATE chat SET display_name = ?1 WHERE guid = ?2",
        params![name, GROUP],
      )
      .unwrap();
    let (requests, _guard) = delivering(&store);
    let ids = [id_of(&store.path, GROUP)];
    send(&store, &ids, &json!({ "chat_name": name, "text": "Hello" })).expect(name);
    assert_eq!(requests.lock().unwrap()[0]["chat_guid"], GROUP);
  }
}

#[test]
fn a_full_handle_never_names_a_selected_group() {
  let store = sample_store();
  store
    .connection()
    .execute(
      "UPDATE chat SET display_name = ?1 WHERE guid = ?2",
      params![JORDAN, GROUP],
    )
    .unwrap();
  let (requests, _guard) = delivering(&store);
  let ids = [id_of(&store.path, GROUP)];
  for selector in ["to", "chat_name"] {
    let error = send(&store, &ids, &json!({ (selector): JORDAN, "text": "Hello" })).expect_err(selector);
    assert_eq!(error.code, "chat_not_found");
  }
  assert!(requests.lock().unwrap().is_empty());
}

#[test]
fn a_selected_group_without_messages_still_makes_its_name_ambiguous() {
  const EMPTY: &str = "iMessage;+;chat2";
  let store = sample_store();
  store
    .connection()
    .execute_batch(
      "INSERT INTO chat (guid, style, service_name, display_name) VALUES ('iMessage;+;chat2', 43, 'iMessage', 'Trip Crew'); \
       INSERT INTO chat_handle_join (chat_id, handle_id) SELECT 4, handle_id FROM chat_handle_join WHERE chat_id = 2;",
    )
    .unwrap();
  let (requests, _guard) = runner(|_| {
    Ok(ScriptOutcome::NotStarted {
      number: 1,
      no_account: false,
    })
  });
  let arguments = json!({ "chat_name": "Trip Crew", "text": "Hello" });
  let (group, empty) = (id_of(&store.path, GROUP), id_of(&store.path, EMPTY));

  let error = send(&store, &[group, empty.clone()], &arguments).expect_err("two groups");
  assert_eq!(error.code, "chat_name_ambiguous");
  assert_eq!(error.json()["candidates"].as_array().map(Vec::len), Some(2));
  assert!(requests.lock().unwrap().is_empty());

  send(&store, &[empty], &arguments).expect_err("the fake refuses");
  assert_eq!(requests.lock().unwrap().last().unwrap()["chat_guid"], EMPTY);

  // An agent with every chat still sees only chats with messages.
  send_message(&store.path, &arguments, &Context::store_only(), None).expect_err("the fake refuses");
  assert_eq!(requests.lock().unwrap().last().unwrap()["chat_guid"], GROUP);
}

/// The file row Messages records, and what happens to the staged file before confirmation.
#[derive(Clone, Copy, Debug)]
enum Recorded {
  /// The staged path; the file is gone.
  Staged,
  /// The staged path as `~/…`; the file is gone.
  Tilde,
  /// A copy of the file elsewhere in the attachments folder.
  Copy,
}

#[test]
fn a_send_only_agent_confirms_files_from_the_store_alone() {
  for (recorded, selected, read_attachments, confirmed) in [
    (Recorded::Staged, true, false, true),
    (Recorded::Tilde, true, false, true),
    (Recorded::Staged, true, true, true),
    (Recorded::Tilde, true, true, true),
    (Recorded::Staged, false, true, true),
    (Recorded::Tilde, false, true, true),
    (Recorded::Copy, true, false, false),
    (Recorded::Copy, true, true, true),
    (Recorded::Copy, false, false, false),
    (Recorded::Copy, false, true, true),
  ] {
    let store = sample_store();
    let path = store.path.clone();
    let (requests, _guard) = runner(move |request| {
      let staged = Path::new(request["files"][0].as_str().unwrap());
      let filename = match recorded {
        Recorded::Staged => staged.to_path_buf(),
        Recorded::Tilde => Path::new("~").join(staged.strip_prefix(store::home_of(&path).unwrap()).unwrap()),
        Recorded::Copy => path.with_file_name("Attachments").join("card.txt"),
      };
      if matches!(recorded, Recorded::Copy) {
        std::fs::copy(staged, &filename).unwrap();
      } else {
        std::fs::remove_file(staged).unwrap();
      }
      let conn = Connection::open(&path).unwrap();
      let message = insert_message(
        &conn,
        &Msg {
          guid: "SCOPED-FILE",
          chat: 1,
          text: Some("\u{FFFC}"),
          minute: 500,
          from_me: true,
          delivered: true,
          ..Msg::default()
        },
      );
      insert_attachment(&conn, message, "A-SENT", filename.to_str().unwrap(), "card.txt", None);
      Ok(ScriptOutcome::Accepted { sent: 1 })
    });
    let _budget = set_test_budget(Duration::ZERO);
    let ids = [id_of(&store.path, DIRECT)];
    let ctx = Context {
      read_attachments,
      chat_ids: selected.then_some(&ids),
      ..Context::store_only()
    };
    let arguments = json!({ "to": JORDAN, "file_paths": [home_file(&store, "card.txt")] });
    let result = send_message(&store.path, &arguments, &ctx, None);
    if confirmed {
      let sent = result.expect("confirmed");
      assert_eq!(
        sent["messages"][0]["attachments"][0]["title"], "card.txt",
        "{recorded:?}"
      );
    } else {
      let error = result.expect_err("unconfirmed");
      assert_eq!(error.code, "send_unconfirmed", "{recorded:?}");
      assert!(error.message.contains("confirmed 0 of 1"));
      assert!(error.message.contains("Check Messages before retrying"));
    }
    assert_eq!(requests.lock().unwrap().len(), 1);
  }
}

#[test]
fn an_unreadable_copy_does_not_hide_the_next_staged_file() {
  // Whether the agent may read attachments, and whether the copy Messages recorded for the first file exists.
  for (read_attachments, copy_exists) in [(false, true), (true, false), (true, true)] {
    for (selected, second_fails) in [(true, false), (false, false), (true, true), (false, true)] {
      let store = sample_store();
      let path = store.path.clone();
      let (requests, _guard) = runner(move |request| {
        let conn = Connection::open(&path).unwrap();
        let copy = path.with_file_name("Attachments").join("first.txt");
        if copy_exists {
          std::fs::copy(request["files"][0].as_str().unwrap(), &copy).unwrap();
        }
        // The recorded staging path is proof even after Messages removes the file.
        let second = request["files"][1].as_str().unwrap();
        std::fs::remove_file(second).unwrap();
        for (guid, name, filename) in [
          ("FIRST", "first.txt", copy.to_str().unwrap()),
          ("SECOND", "second.txt", second),
        ] {
          let failed = second_fails && guid == "SECOND";
          let row = insert_message(
            &conn,
            &Msg {
              guid,
              chat: 1,
              minute: 500,
              text: Some("\u{fffc}"),
              from_me: true,
              delivered: !failed,
              error: if failed { 22 } else { 0 },
              ..Msg::default()
            },
          );
          insert_attachment(&conn, row, guid, filename, name, None);
        }
        Ok(ScriptOutcome::Accepted { sent: 2 })
      });
      let _budget = set_test_budget(Duration::ZERO);
      let ids = [id_of(&store.path, DIRECT)];
      let ctx = Context {
        read_attachments,
        chat_ids: selected.then_some(&ids),
        ..Context::store_only()
      };
      let arguments = json!({
        "chat_identifier": DIRECT,
        "file_paths": [home_file(&store, "first.txt"), home_file(&store, "second.txt")],
      });
      let result = send_message(&store.path, &arguments, &ctx, None);
      let first_confirmed = read_attachments && copy_exists;
      if first_confirmed && !second_fails {
        let sent = result.expect("both files confirmed");
        assert_eq!(sent["messages"].as_array().map(Vec::len), Some(2));
      } else {
        let error = result.expect_err("a file failed or is unconfirmed");
        let (code, words) = match (second_fails, first_confirmed) {
          (true, true) => ("send_failed", "Confirmed sent: 1. Unconfirmed: 0."),
          (true, false) => ("send_failed", "Confirmed sent: 0. Unconfirmed: 1."),
          (false, _) => ("send_unconfirmed", "confirmed 1 of 2"),
        };
        assert_eq!(error.code, code);
        assert!(error.message.contains(words), "{}", error.message);
        assert_eq!(error.message.contains("1 of 2 as not delivered"), second_fails);
        assert!(error.message.contains("Check Messages before retrying"));
      }
      assert_eq!(requests.lock().unwrap().len(), 1);
    }
  }
}

#[test]
fn a_missing_text_does_not_hide_an_exact_staged_file() {
  for (delivered, error, code, words) in [
    (true, 0, "send_unconfirmed", "found 1 of 2"),
    (true, 0, "send_unconfirmed", "confirmed 1 of 2"),
    (false, 22, "send_failed", "1 of 2 as not delivered"),
    (false, 22, "send_failed", "Confirmed sent: 0. Unconfirmed: 1."),
    (false, 0, "send_unconfirmed", "found 1 of 2"),
    (false, 0, "send_unconfirmed", "confirmed 0 of 2"),
  ] {
    for (selected, read_attachments) in [(true, false), (true, true), (false, false), (false, true)] {
      let store = sample_store();
      let path = store.path.clone();
      let (requests, _guard) = runner(move |request| {
        let conn = Connection::open(&path).unwrap();
        let row = insert_message(
          &conn,
          &Msg {
            guid: "FILE-ONLY",
            chat: 1,
            minute: 500,
            text: Some("\u{fffc}"),
            from_me: true,
            delivered,
            error,
            pending: !delivered && error == 0,
            ..Msg::default()
          },
        );
        let staged = request["files"][0].as_str().unwrap();
        insert_attachment(&conn, row, "A-FILE", staged, "card.txt", None);
        Ok(ScriptOutcome::Accepted { sent: 2 })
      });
      let _budget = set_test_budget(Duration::ZERO);
      let ids = [id_of(&store.path, DIRECT)];
      let ctx = Context {
        read_attachments,
        chat_ids: selected.then_some(&ids),
        ..Context::store_only()
      };
      let arguments = json!({
        "chat_identifier": DIRECT, "text": "Hello", "file_paths": [home_file(&store, "card.txt")],
      });
      let failure = send_message(&store.path, &arguments, &ctx, None).expect_err("the text never appeared");
      assert_eq!(failure.code, code, "selected {selected}, read {read_attachments}");
      assert!(failure.message.contains(words), "{words}: {}", failure.message);
      assert_eq!(requests.lock().unwrap().len(), 1);
    }
  }
}

#[test]
fn a_file_that_grows_after_validation_is_not_staged() {
  let store = sample_store();
  let first = home_file(&store, "first.txt");
  let grown = home_file(&store, "grown.txt");
  for file in [&first, &grown] {
    check_file(file).expect("small enough when checked");
  }
  // Sparse: only the length grows.
  std::fs::OpenOptions::new()
    .write(true)
    .open(&grown)
    .unwrap()
    .set_len(MAX_FILE_BYTES + 1)
    .unwrap();
  let error = stage_files(&store.path, &[first, grown], None).expect_err("too large");
  assert_eq!(error.code, "invalid_arguments");
  assert!(error.message.contains("larger than 100 MiB"), "{}", error.message);
  assert!(error.message.contains("nothing was sent"), "{}", error.message);
  assert_eq!(staged(&store), 0);
}

#[test]
fn refuses_anything_but_an_exact_selected_chat_before_staging() {
  let store = sample_store();
  let (requests, _guard) = delivering(&store);
  let ids = [id_of(&store.path, DIRECT)];
  let file = home_file(&store, "card.txt");
  for selector in [
    json!({ "to": JORDAN, "service": "sms" }),
    json!({ "to": "555 555 0101" }),
    json!({ "to": "+15555550199" }),
    json!({ "to": "+15555550103", "service": "sms" }),
    json!({ "chat_name": "(555) 555-0101" }),
    json!({ "chat_name": "+15555550103" }),
    json!({ "chat_name": "Trip Crew" }),
    json!({ "chat_identifier": SMS }),
    json!({ "chat_identifier": "iMessage;-;nobody" }),
    json!({ "chat_identifier": DIRECT, "service": "sms" }),
  ] {
    let mut arguments = selector;
    arguments["file_paths"] = json!([file]);
    let error = send(&store, &ids, &arguments).expect_err("refused");
    assert_eq!(error.code, "chat_not_found", "{arguments}");
    assert!(error.message.contains("nothing was sent"), "{}", error.message);
    assert!(error.candidates.is_none());
  }
  assert!(send(&store, &[], &json!({ "to": JORDAN, "text": "Hello" })).is_err());
  assert!(requests.lock().unwrap().is_empty());
  assert_eq!(staged(&store), 0);
}

#[test]
fn several_selected_chats_never_fall_back_to_the_newest() {
  let store = sample_store();
  add_jordan_sms(&store);
  let (requests, _guard) = runner(|_| {
    Ok(ScriptOutcome::NotStarted {
      number: 1,
      no_account: false,
    })
  });
  let ids = [id_of(&store.path, DIRECT), id_of(&store.path, JORDAN_SMS)];
  let error = send(&store, &ids, &json!({ "chat_name": JORDAN, "text": "Hello" })).expect_err("two chats");
  assert_eq!(error.code, "chat_name_ambiguous");
  assert_eq!(error.json()["candidates"].as_array().map(Vec::len), Some(2));
  assert!(requests.lock().unwrap().is_empty());

  for (arguments, guid) in [
    (json!({ "to": JORDAN, "text": "Hello" }), DIRECT),
    (
      json!({ "chat_name": JORDAN, "service": "sms", "text": "Hello" }),
      JORDAN_SMS,
    ),
  ] {
    send(&store, &ids, &arguments).expect_err("the fake refuses");
    assert_eq!(requests.lock().unwrap().last().unwrap()["chat_guid"], guid);
  }
}

#[test]
fn only_eligible_selected_namesakes_compete_for_a_group_name() {
  const NAMESAKE: &str = "any;+;chat2";
  // The namesake's service, whether it is selected too, the requested service, and the chat used or the refusal.
  for (stored, selected, service, expected) in [
    ("SMS", true, None, Err("chat_name_ambiguous")),
    ("SMS", true, Some("sms"), Ok(NAMESAKE)),
    ("SMS", true, Some("imessage"), Ok(GROUP)),
    ("SMS", false, Some("sms"), Err("chat_not_found")),
    ("RCS", true, Some("sms"), Err("chat_not_found")),
    ("Jabber", true, None, Ok(GROUP)),
  ] {
    let case = format!("{stored}, selected {selected}, service {service:?}");
    let store = sample_store();
    let conn = store.connection();
    conn
      .execute(
        "INSERT INTO chat (guid, style, service_name, display_name) VALUES (?1, 43, ?2, 'Trip Crew')",
        params![NAMESAKE, stored],
      )
      .unwrap();
    conn
      .execute(
        "INSERT INTO chat_handle_join (chat_id, handle_id) \
         SELECT ?1, handle_id FROM chat_handle_join WHERE chat_id = 2",
        params![conn.last_insert_rowid()],
      )
      .unwrap();
    let mut ids = vec![id_of(&store.path, GROUP)];
    if selected {
      ids.push(id_of(&store.path, NAMESAKE));
    }
    let (requests, _guard) = delivering(&store);
    let mut arguments = json!({ "chat_name": "Trip Crew", "text": "Hello" });
    if let Some(service) = service {
      arguments["service"] = service.into();
    }
    let result = send(&store, &ids, &arguments);
    let requests = requests.lock().unwrap();
    match expected {
      Ok(guid) => {
        result.expect(&case);
        assert_eq!(requests.len(), 1, "{case}");
        assert_eq!(requests[0]["chat_guid"], guid, "{case}");
      }
      Err(code) => {
        let error = result.expect_err(&case);
        assert_eq!(error.code, code, "{case}");
        assert!(error.message.contains("nothing was sent"), "{case}: {}", error.message);
        let candidates = (code == "chat_name_ambiguous").then_some(2);
        assert_eq!(
          error.json()["candidates"].as_array().map(Vec::len),
          candidates,
          "{case}"
        );
        assert!(requests.is_empty(), "{case}");
      }
    }
  }
}

#[test]
fn a_stale_or_malformed_selection_cannot_send() {
  for change in [
    "INSERT INTO chat_handle_join (chat_id, handle_id) VALUES (1, 3)",
    "UPDATE chat_handle_join SET handle_id = 3 WHERE chat_id = 1",
    "DELETE FROM chat_handle_join WHERE chat_id = 1",
    "DELETE FROM chat WHERE ROWID = 1",
  ] {
    let store = sample_store();
    let (requests, _guard) = delivering(&store);
    let ids = [id_of(&store.path, DIRECT)];
    store.connection().execute(change, []).unwrap();
    for selector in ["to", "chat_identifier"] {
      let target = if selector == "to" { JORDAN } else { DIRECT };
      send(&store, &ids, &json!({ (selector): target, "text": "Hello" })).expect_err(change);
    }
    assert!(requests.lock().unwrap().is_empty(), "{change}");
  }
}

#[test]
fn ask_shows_only_selected_chats_and_refuses_later_changes() {
  let store = sample_store();
  let (requests, _guard) = delivering(&store);
  let ids = [id_of(&store.path, DIRECT)];
  let file = home_file(&store, "card.txt");
  let hidden = json!({ "chat_identifier": SMS, "file_paths": [file] });
  let error = with_review(
    "messages_send_message",
    &[],
    |_| panic!("a hidden chat must not reach the prompt"),
    |review| send_message(&store.path, &hidden, &context(&ids), Some(review)),
  )
  .expect_err("hidden");
  assert_eq!(error.code, "chat_not_found");

  let arguments = json!({ "to": JORDAN, "file_paths": [file] });
  let error = with_review(
    "messages_send_message",
    &[],
    |preview| {
      assert_eq!(preview["recipient"]["chat_identifier"], DIRECT);
      store
        .connection()
        .execute("INSERT INTO chat_handle_join (chat_id, handle_id) VALUES (1, 3)", [])
        .unwrap();
      true
    },
    |review| send_message(&store.path, &arguments, &context(&ids), Some(review)),
  )
  .expect_err("membership changed");
  assert_eq!(error.code, "approval_target_changed");
  assert!(requests.lock().unwrap().is_empty());
  assert_eq!(staged(&store), 0);
}

#[test]
fn a_chat_that_cannot_be_verified_after_staging_is_not_sent() {
  let store = sample_store();
  let (requests, _guard) = delivering(&store);
  let ids = [id_of(&store.path, DIRECT)];
  let file = home_file(&store, "card.txt");
  // The first read resolves the chat; the one after staging fails.
  let _faults = store::fail_snapshots_after(1);
  let error = send(&store, &ids, &json!({ "to": JORDAN, "file_paths": [file] })).expect_err("unverified");
  assert_eq!(error.code, "approval_target_changed");
  assert!(requests.lock().unwrap().is_empty());
  assert_eq!(staged(&store), 0);
}

#[test]
fn a_live_mismatch_is_a_generic_change() {
  for report in [
    r#"{"ok":false,"phase":"not_started","number":0,"reason":"target_changed","sent":0}"#,
    r#"{"ok":false,"phase":"not_started","number":-1728,"sent":0}"#,
  ] {
    let store = sample_store();
    let (_, _guard) = runner(move |_| parse_outcome(report));
    let ids = [id_of(&store.path, DIRECT)];
    let file = home_file(&store, "card.txt");
    let error = send(&store, &ids, &json!({ "to": JORDAN, "file_paths": [file] })).expect_err("live chat differs");
    assert_eq!(error.code, "approval_target_changed");
    assert_eq!(staged(&store), 0);
  }
}

#[test]
fn a_live_participant_change_retires_only_the_original_group_even_without_a_database_event() {
  for selected in [true, false] {
    for (reason, phase, sent, code) in [
      ("participants_changed", "not_started", 0, "approval_target_changed"),
      ("participants_changed", "dispatch_started", 1, "send_unconfirmed"),
      ("target_changed", "not_started", 0, "approval_target_changed"),
    ] {
      let store = sample_store();
      let ids = [id_of(&store.path, GROUP), id_of(&store.path, DIRECT)];
      let (requests, _guard) =
        runner(move |_| parse_outcome(&json!({"ok":false, "phase":phase, "sent":sent, "reason":reason}).to_string()));
      let file = home_file(&store, "report.txt");
      let args = json!({"chat_identifier": GROUP, "text":"Review", "file_paths":[file]});
      let result = if selected {
        send(&store, &ids, &args)
      } else {
        with_review(
          "messages_send_message",
          &[],
          |_| true,
          |review| send_message(&store.path, &args, &Context::store_only(), Some(review)),
        )
      };
      let error = result.unwrap_err();
      assert_eq!(error.code, code);
      assert!(!error.message.contains(GROUP));
      assert_eq!(staged(&store), sent);
      assert_eq!(requests.lock().unwrap().len(), 1);
      // The store never saw the intervening membership. The original grant must still be gone.
      let accessible =
        |guid| store::with_scoped_snapshot(&store.path, Some(&ids), |conn| chat_by_guid(conn, guid)).is_ok();
      assert_eq!(accessible(GROUP), reason != "participants_changed");
      assert!(accessible(DIRECT));
      assert_eq!(ids[0] == id_of(&store.path, GROUP), reason != "participants_changed");
    }
  }
}

#[test]
fn a_late_script_result_does_not_revoke_a_fresh_reselection() {
  let store = sample_store();
  let ids = [id_of(&store.path, GROUP)];
  let path = store.path.clone();
  let replacement = Arc::new(Mutex::new(String::new()));
  let issued = Arc::clone(&replacement);
  let (requests, _guard) = runner(move |_| {
    let conn = Connection::open(&path).unwrap();
    conn
      .execute("INSERT INTO chat_handle_join (chat_id, handle_id) VALUES (2, 3)", [])
      .unwrap();
    settings_chats(&path).unwrap();
    conn
      .execute("DELETE FROM chat_handle_join WHERE chat_id=2 AND handle_id=3", [])
      .unwrap();
    *issued.lock().unwrap() = id_of(&path, GROUP);
    parse_outcome(r#"{"phase":"not_started","reason":"participants_changed","sent":0}"#)
  });
  let error = send(&store, &ids, &json!({"chat_identifier": GROUP, "text":"Review"})).unwrap_err();
  assert_eq!(error.code, "approval_target_changed");
  let replacement = replacement.lock().unwrap();
  assert_ne!(ids[0], *replacement);
  assert_eq!(id_of(&store.path, GROUP), *replacement);
  assert_eq!(requests.lock().unwrap().len(), 1);
}

#[test]
fn an_interrupted_comparison_is_not_a_difference_or_proof_of_equality() {
  let store = sample_store();
  let bytes = [7; 40 * 1024];
  let one = home_file(&store, "one.txt").canonicalize().unwrap();
  let two = home_file(&store, "two.txt").canonicalize().unwrap();
  std::fs::write(&one, bytes).unwrap();
  std::fs::write(&two, bytes).unwrap();
  let mut checked = Vec::new();
  let mut compare = || super::same_bytes(&one, &two, std::time::Instant::now(), &mut checked).unwrap();
  assert!(matches!(compare(), super::FileMatch::Inconclusive));
  std::fs::write(&two, [8; 40 * 1024]).unwrap();
  assert!(matches!(compare(), super::FileMatch::Different));
  assert!(checked.is_empty());
}

#[test]
fn confirmation_stays_inside_the_selection() {
  let store = sample_store();
  let path = store.path.clone();
  let (requests, _guard) = runner(move |request| {
    let accepted = deliver(&path, request);
    Connection::open(&path)
      .unwrap()
      .execute("INSERT INTO chat_handle_join (chat_id, handle_id) VALUES (1, 3)", [])
      .unwrap();
    accepted
  });
  let _budget = set_test_budget(Duration::ZERO);
  let ids = [id_of(&store.path, DIRECT)];
  let error = send(&store, &ids, &json!({ "to": JORDAN, "text": "Hello" })).expect_err("no longer visible");
  assert_eq!(error.code, "send_unconfirmed");
  assert_eq!(requests.lock().unwrap().len(), 1);
}

#[test]
fn an_old_row_that_becomes_visible_does_not_confirm_a_send() {
  // The old send may reappear either when a duplicate join is resolved or when Recently Deleted is restored.
  for (hide, restore) in [
    (
      "INSERT INTO chat_message_join (chat_id, message_id) VALUES (2, ?1)",
      "DELETE FROM chat_message_join WHERE chat_id = 2 AND message_id = ?1",
    ),
    (
      "INSERT INTO chat_recoverable_message_join (chat_id, message_id, delete_date) VALUES (1, ?1, 1)",
      "DELETE FROM chat_recoverable_message_join WHERE message_id = ?1",
    ),
  ] {
    for (timed_out, failed) in [(false, false), (false, true), (true, false), (true, true)] {
      let case = format!("{restore}, timed out {timed_out}, old row failed {failed}");
      let store = sample_store();
      let ids = [id_of(&store.path, DIRECT)];
      let conn = store.connection();
      let old = insert_message(
        &conn,
        &Msg {
          guid: "OLD-SEND",
          chat: 1,
          text: Some("Hello"),
          minute: 400,
          from_me: true,
          delivered: !failed,
          error: if failed { 22 } else { 0 },
          ..Msg::default()
        },
      );
      conn.execute(hide, params![old]).unwrap();
      let visible = || {
        store::with_scoped_snapshot(&store.path, Some(&ids), |conn| {
          Ok(
            conn.query_row("SELECT COUNT(*) FROM message WHERE ROWID = ?1", params![old], |row| {
              row.get::<_, i64>(0)
            })?,
          )
        })
        .unwrap()
      };
      assert_eq!(visible(), 0, "{case}");

      let path = store.path.clone();
      let (requests, _guard) = runner(move |_| {
        // The old row returns to the selection; no row is added for this send.
        Connection::open(&path).unwrap().execute(restore, params![old]).unwrap();
        Ok(if timed_out {
          ScriptOutcome::TimedOut
        } else {
          ScriptOutcome::Accepted { sent: 1 }
        })
      });
      let _budget = set_test_budget(Duration::ZERO);
      let error = send(&store, &ids, &json!({ "to": JORDAN, "text": "Hello" })).expect_err(&case);
      assert_eq!(visible(), 1, "{case}");
      assert_eq!(error.code, "send_unconfirmed", "{case}");
      for words in ["found 0 of 1", "confirmed 0 of 1", "Check Messages before retrying"] {
        assert!(error.message.contains(words), "{case}: {}", error.message);
      }
      assert_eq!(requests.lock().unwrap().len(), 1, "{case}");
    }
  }
}

#[test]
fn a_busy_group_registry_cannot_pin_confirmation_or_settling() {
  bounded_reads(false);
}

#[test]
fn expensive_scope_sql_cannot_pin_confirmation_or_settling() {
  bounded_reads(true);
}

fn bounded_reads(expensive_sql: bool) {
  use super::super::scope::hold_markers;
  use crate::private_dir::OpenDir;

  thread_local! {
    static HELD: std::cell::Cell<Option<(Option<OpenDir>, std::time::Instant)>> = const { std::cell::Cell::new(None) };
  }
  fn hold(path: &Path) {
    HELD.set(Some((Some(hold_markers(path)), std::time::Instant::now())));
  }
  fn slow_projection(path: &Path) {
    // No locks: the attachment projection itself needs more VM steps than a poll can afford.
    Connection::open(path)
      .unwrap()
      .execute_batch(
        "DROP TABLE message_attachment_join;
       CREATE VIEW message_attachment_join AS
       WITH RECURSIVE seq(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM seq WHERE i<10000000)
       SELECT max(i) AS message_id, -1 AS attachment_id FROM seq;",
      )
      .unwrap();
    HELD.set(Some((None, std::time::Instant::now())));
  }

  let stall: fn(&Path) = if expensive_sql { slow_projection } else { hold };
  for settling in [false, true] {
    let store = sample_store();
    let ids = [id_of(&store.path, DIRECT)];
    let path = store.path.clone();
    let release = Arc::new(Mutex::new(None));
    let release_lock = Arc::clone(&release);
    let (requests, _guard) = runner(move |request| {
      deliver(&path, request)?;
      if settling {
        Connection::open(&path)
          .unwrap()
          .execute(
            "UPDATE message SET is_sent = 0, is_delivered = 0, date_delivered = 0 WHERE guid = 'SCOPED-SEND'",
            [],
          )
          .unwrap();
        // Consume part of confirmation before the row can be observed. Settling gets a fresh budget.
        let held = hold_markers(&path);
        *release_lock.lock().unwrap() = Some(std::thread::spawn(move || {
          std::thread::sleep(Duration::from_millis(110));
          drop(held);
        }));
        RUN_ON_SETTLE.set(Some(stall));
      } else {
        stall(&path);
      }
      Ok(ScriptOutcome::Accepted { sent: 1 })
    });
    // Settling must enter another snapshot before expiry, not just sleep out its first 100 ms.
    let _budget = set_test_budget(Duration::from_millis(240));
    let result = send(&store, &ids, &json!({ "to": JORDAN, "text": "Hello" }));
    if let Some(thread) = release.lock().unwrap().take() {
      thread.join().unwrap();
    }
    let (_, start) = HELD.take().expect("fixture active through the deadline");
    assert!(
      (Duration::from_millis(170)..Duration::from_millis(475)).contains(&start.elapsed()),
      "store read ignored the 240 ms budget (expensive_sql={expensive_sql}, settling={settling})"
    );
    if settling {
      assert_eq!(result.unwrap()["messages"][0]["status"], "sending");
    } else {
      assert_eq!(result.unwrap_err().code, "send_unconfirmed");
    }
    assert_eq!(requests.lock().unwrap().len(), 1);
  }
}

#[test]
fn a_timed_out_send_whose_membership_changed_does_not_ask_for_permission() {
  fn add_member(path: &Path) {
    Connection::open(path)
      .unwrap()
      .execute("INSERT INTO chat_handle_join (chat_id, handle_id) VALUES (1, 3)", [])
      .unwrap();
  }
  // Before the first confirmation read, or after one that showed the row still pending.
  for row_seen in [false, true] {
    let store = sample_store();
    let path = store.path.clone();
    let ids = [id_of(&store.path, DIRECT)];
    let (requests, _guard) = runner(move |request| {
      deliver(&path, request)?;
      if row_seen {
        Connection::open(&path)
          .unwrap()
          .execute(
            "UPDATE message SET is_sent = 0, is_delivered = 0, date_delivered = 0 WHERE guid = 'SCOPED-SEND'",
            [],
          )
          .unwrap();
        RUN_ON_SETTLE.set(Some(add_member));
      } else {
        add_member(&path);
      }
      Ok(ScriptOutcome::TimedOut)
    });
    let _budget = set_test_budget(Duration::from_millis(200));
    let error = send(&store, &ids, &json!({ "to": JORDAN, "text": "Hello" })).expect_err("no longer visible");
    assert_eq!(error.code, "send_unconfirmed");
    assert!(error.message.contains("may have been sent"), "{}", error.message);
    assert!(error.message.contains("before retrying"), "{}", error.message);
    assert!(!error.message.contains("permission"), "{}", error.message);
    assert!(!error.message.contains("accepted"), "{}", error.message);
    assert_eq!(requests.lock().unwrap().len(), 1);
  }
}

#[test]
fn refused_files_all_give_the_same_error() {
  let store = sample_store();
  let (requests, _guard) = delivering(&store);
  let home = store::home_of(&store.path).unwrap();
  let symlink = home.join("notes.txt");
  std::os::unix::fs::symlink(&store.path, &symlink).unwrap();
  let hard_link = home.join("linked.txt");
  std::fs::hard_link(home_file(&store, "original.txt"), &hard_link).unwrap();
  let dangling = home.join("dangling.txt");
  std::os::unix::fs::symlink(home.join("gone.txt"), &dangling).unwrap();
  let unreadable = home_file(&store, "unreadable.txt");
  std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o000)).unwrap();
  let missing = home.join("missing.txt");
  for file in [
    &store.path,
    &symlink,
    &hard_link,
    &dangling,
    &unreadable,
    &missing,
    &home,
  ] {
    let arguments = json!({ "chat_identifier": DIRECT, "file_paths": [file] });
    let error = send_message(&store.path, &arguments, &Context::store_only(), None).expect_err("refused");
    assert_eq!(error.code, "invalid_arguments");
    assert_eq!(
      error.message,
      "file_paths has a file that cannot be sent; nothing was sent"
    );
  }
  assert!(requests.lock().unwrap().is_empty());
  assert_eq!(staged(&store), 0);
}
