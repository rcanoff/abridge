//! `messages_send_message` against fixture stores, with a fake script runner that writes the rows Messages would.
//! Never runs osascript or reaches the real Messages app.

use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::fixture::{DIRECT, Fixture, JORDAN, Msg, insert_attachment, insert_message, sample_store};
use super::osascript::{ScriptOutcome, set_runner_for_test};
use super::send::{MAX_FILES, set_test_budget};
use super::{Context, MessagesError, call_with_store};

static SENT_COUNTER: AtomicUsize = AtomicUsize::new(0);

/// What the fake Messages does with an accepted request.
#[derive(Clone, Copy)]
enum Fake {
  /// Writes one outgoing row per part.
  Deliver,
  /// Writes the rows with an error code.
  Fail,
  /// Accepts and writes nothing.
  Silent,
  /// Writes the rows, not yet marked sent.
  Pending,
  /// Writes the rows marked sent, never delivered.
  SentOnly,
  /// The first part waits to be sent; every later part is marked failed.
  FirstPendingRestFailed,
  /// osascript times out after only the first part reached the store, in this state.
  TimeoutPartial(RowState),
  /// osascript times out and nothing reaches the store (an unanswered consent prompt).
  TimeoutSilent,
  /// osascript times out, but the rows appear.
  TimeoutDeliver,
  /// Accepts, then the store disappears before confirmation.
  RemoveStore,
  /// An independent Messages client writes alongside (or instead of) the requested parts.
  Outbox(fn(&Path, &Value)),
  /// The same writes, but osascript times out.
  TimeoutOutbox(fn(&Path, &Value)),
  /// Reports the outcome without writing anything.
  Report(fn() -> ScriptOutcome),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowState {
  Delivered,
  Failed,
  Pending,
  Sent,
  FirstPendingRestFailed,
}

struct Runner {
  calls: Arc<AtomicUsize>,
  requests: Arc<std::sync::Mutex<Vec<Value>>>,
  _guard: super::osascript::RunnerGuard,
}

impl Runner {
  fn calls(&self) -> usize {
    self.calls.load(Ordering::SeqCst)
  }

  fn request(&self) -> Value {
    self
      .requests
      .lock()
      .ok()
      .and_then(|list| list.last().cloned())
      .unwrap_or_default()
  }
}

fn fake(store: &Fixture, behavior: Fake) -> Runner {
  let calls = Arc::new(AtomicUsize::new(0));
  let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
  let path = store.path.clone();
  let (seen, recorded) = (Arc::clone(&calls), Arc::clone(&requests));
  let guard = set_runner_for_test(move |request: &Value| -> Result<ScriptOutcome, MessagesError> {
    seen.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut list) = recorded.lock() {
      list.push(request.clone());
    }
    let parts = usize::from(request["text"].is_string()) + request["files"].as_array().map_or(0, Vec::len);
    match behavior {
      Fake::Report(outcome) => return Ok(outcome()),
      Fake::Silent => {}
      Fake::Outbox(write) => write(&path, request),
      Fake::TimeoutOutbox(write) => {
        write(&path, request);
        return Ok(ScriptOutcome::TimedOut);
      }
      Fake::TimeoutSilent => return Ok(ScriptOutcome::TimedOut),
      Fake::TimeoutDeliver => {
        write_rows(&path, request, parts, RowState::Delivered);
        return Ok(ScriptOutcome::TimedOut);
      }
      Fake::RemoveStore => {
        let _ = std::fs::remove_file(&path);
      }
      Fake::Deliver => write_rows(&path, request, parts, RowState::Delivered),
      Fake::Fail => write_rows(&path, request, parts, RowState::Failed),
      Fake::Pending => write_rows(&path, request, parts, RowState::Pending),
      Fake::SentOnly => write_rows(&path, request, parts, RowState::Sent),
      Fake::FirstPendingRestFailed => write_rows(&path, request, parts, RowState::FirstPendingRestFailed),
      Fake::TimeoutPartial(state) => {
        write_rows(&path, request, 1, state);
        return Ok(ScriptOutcome::TimedOut);
      }
    }
    Ok(ScriptOutcome::Accepted { sent: parts as u64 })
  });
  Runner {
    calls,
    requests,
    _guard: guard,
  }
}

fn write_rows(path: &Path, request: &Value, parts: usize, state: RowState) {
  let conn = Connection::open(path).expect("open fixture");
  let chat = match request["chat_guid"].as_str() {
    Some(guid) => conn
      .query_row("SELECT ROWID FROM chat WHERE guid = ?1", params![guid], |row| {
        row.get(0)
      })
      .expect("chat"),
    None => new_direct_chat(&conn, request["to"].as_str().unwrap_or_default(), &request["service"]),
  };
  let chat_service: String = conn
    .query_row("SELECT service_name FROM chat WHERE ROWID = ?1", params![chat], |row| {
      row.get(0)
    })
    .unwrap_or_else(|_| "iMessage".to_owned());
  let texts: Vec<String> = request["text"]
    .as_str()
    .map(str::to_owned)
    .into_iter()
    .chain(std::iter::repeat_n(
      "\u{FFFC}".to_owned(),
      parts.saturating_sub(usize::from(request["text"].is_string())),
    ))
    .collect();
  for (index, text) in texts.iter().enumerate() {
    let state = match state {
      RowState::FirstPendingRestFailed if index == 0 => RowState::Pending,
      RowState::FirstPendingRestFailed => RowState::Failed,
      other => other,
    };
    let guid = format!("SENT-{chat}-{index}-{}", SENT_COUNTER.fetch_add(1, Ordering::SeqCst));
    let message = insert_message(
      &conn,
      &Msg {
        guid: &guid,
        chat,
        text: Some(text),
        minute: 100 + index as i64,
        from_me: true,
        delivered: state == RowState::Delivered,
        error: if state == RowState::Failed { 22 } else { 0 },
        pending: state == RowState::Pending,
        service: &chat_service,
        ..Msg::default()
      },
    );
    if let Some(file_index) = index.checked_sub(usize::from(request["text"].is_string())) {
      let filename = request["files"][file_index].as_str().expect("staged file");
      let name = Path::new(filename)
        .file_name()
        .and_then(|name| name.to_str())
        .expect("file name");
      insert_attachment(&conn, message, &format!("A-{guid}"), filename, name, None);
    }
  }
}

fn new_direct_chat(conn: &Connection, handle: &str, service: &Value) -> i64 {
  let service = if service == "sms" { "SMS" } else { "iMessage" };
  let existing: Option<i64> = conn
    .query_row(
      "SELECT chj.chat_id FROM chat_handle_join chj JOIN handle h ON h.ROWID = chj.handle_id \
       JOIN chat c ON c.ROWID = chj.chat_id WHERE h.id = ?1 AND h.service = ?2 AND c.style = 45 LIMIT 1",
      params![handle, service],
      |row| row.get(0),
    )
    .ok();
  if let Some(chat) = existing {
    return chat;
  }
  conn
    .execute(
      "INSERT INTO handle (id, service) VALUES (?1, ?2)",
      params![handle, service],
    )
    .expect("handle");
  let handle_rowid = conn.last_insert_rowid();
  conn
    .execute(
      "INSERT INTO chat (guid, style, service_name, chat_identifier) VALUES (?1, 45, ?2, ?3)",
      params![format!("{service};-;{handle}"), service, handle],
    )
    .expect("chat");
  let chat = conn.last_insert_rowid();
  conn
    .execute(
      "INSERT INTO chat_handle_join (chat_id, handle_id) VALUES (?1, ?2)",
      params![chat, handle_rowid],
    )
    .expect("chat handle");
  chat
}

/// A scripted outcome, the error code it maps to, and words its message must contain.
type FailureCase = (fn() -> ScriptOutcome, &'static str, &'static str);

fn send(store: &Fixture, arguments: Value) -> Result<Value, MessagesError> {
  call_with_store(&store.path, "send_message", &arguments, &Context::store_only()).map(|output| output.payload)
}

fn home_file(store: &Fixture, name: &str, bytes: &[u8]) -> PathBuf {
  let path = store
    .path
    .parent()
    .and_then(Path::parent)
    .and_then(Path::parent)
    .map(|home| home.join(name))
    .expect("home");
  std::fs::write(&path, bytes).expect("write file");
  path
}

#[test]
fn sends_text_to_a_chat_and_returns_the_sent_message() {
  let store = sample_store();
  let runner = fake(&store, Fake::Deliver);
  let sent = send(&store, json!({ "chat_identifier": DIRECT, "text": "On my way" })).expect("sent");
  assert_eq!(runner.calls(), 1);
  assert_eq!(
    runner.request(),
    json!({ "chat_guid": DIRECT, "text": "On my way", "files": [], "service": null })
  );
  assert_eq!(sent["chat"]["chat_identifier"], DIRECT);
  let messages = sent["messages"].as_array().expect("messages");
  assert_eq!(messages.len(), 1);
  assert_eq!(messages[0]["text"], "On my way");
  assert_eq!(messages[0]["from_me"], true);
  assert_eq!(messages[0]["status"], "delivered");
}

#[test]
fn sends_text_and_a_staged_file_to_a_new_recipient() {
  let store = sample_store();
  let runner = fake(&store, Fake::Deliver);
  let file = home_file(&store, "receipt.pdf", b"%PDF-1.4 fixture");
  let sent = send(
    &store,
    json!({ "to": "+1 (555) 555-0199", "service": "sms", "text": "Receipt attached", "file_paths": [file] }),
  )
  .expect("sent");
  let request = runner.request();
  assert_eq!(request["to"], "+15555550199");
  assert_eq!(request["service"], "sms");
  let staged = request["files"][0].as_str().unwrap_or_default().to_owned();
  assert!(staged.contains("/Library/Messages/Attachments/abridge/"), "{staged}");
  assert!(staged.ends_with("/receipt.pdf"));
  assert_eq!(
    std::fs::read(&staged).ok().as_deref(),
    Some(b"%PDF-1.4 fixture".as_slice())
  );
  assert_eq!(sent["messages"].as_array().map(Vec::len), Some(2));
  assert_eq!(sent["messages"][1]["attachments"][0]["title"], "receipt.pdf");
  assert_eq!(sent["chat"]["chat_identifier"], "SMS;-;+15555550199");
  assert_eq!(sent["chat"]["kind"], "direct");
}

#[test]
fn a_row_marked_with_an_error_is_send_failed() {
  let store = sample_store();
  let _runner = fake(&store, Fake::Fail);
  let error = send(&store, json!({ "to": JORDAN, "text": "Running late" })).expect_err("failed");
  assert_eq!(error.code, "send_failed");
  assert!(
    error.message.contains("1 of 1 as not delivered") && error.message.contains("Confirmed sent: 0. Unconfirmed: 0."),
    "{}",
    error.message
  );
}

#[test]
fn rows_that_never_appear_are_send_unconfirmed() {
  let store = sample_store();
  let _runner = fake(&store, Fake::Silent);
  let _budget = set_test_budget(Duration::ZERO);
  let error = send(&store, json!({ "chat_identifier": DIRECT, "text": "Hello" })).expect_err("unconfirmed");
  assert_eq!(error.code, "send_unconfirmed");
  assert!(error.message.contains("may have been sent") && error.message.contains("Check Messages before retrying"));
}

#[test]
fn an_older_outgoing_row_does_not_confirm_a_new_send() {
  let store = sample_store();
  let _runner = fake(&store, Fake::Silent);
  let _budget = set_test_budget(Duration::ZERO);
  // The fixture already has outgoing rows in this chat; only rows after the baseline count.
  let error = send(&store, json!({ "to": JORDAN, "text": "Running late" })).expect_err("unconfirmed");
  assert_eq!(error.code, "send_unconfirmed");
}

#[test]
fn a_reply_or_scheduled_message_cannot_confirm_an_immediate_send() {
  let store = sample_store();
  let runner = fake(
    &store,
    Fake::Outbox(|path, request| {
      let conn = Connection::open(path).expect("fixture");
      for field in [
        "reply_to_guid = 'M-001'",
        "thread_originator_guid = 'M-001'",
        "schedule_type = 1",
        "schedule_state = 1",
      ] {
        write_rows(path, request, 1, RowState::Delivered);
        conn
          .execute(
            &format!("UPDATE message SET {field} WHERE ROWID = (SELECT MAX(ROWID) FROM message)"),
            [],
          )
          .expect("independent message");
      }
    }),
  );
  let _budget = set_test_budget(Duration::ZERO);
  let error = send(&store, json!({"chat_identifier": DIRECT, "text": "Hello"})).expect_err("not an immediate send");
  assert_eq!(error.code, "send_unconfirmed");
  assert_eq!(runner.calls(), 1);
}

thread_local! {
  static CHANGE_ON_SETTLE: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
  /// Runs once, after the first read that shows the rows still pending.
  pub(super) static RUN_ON_SETTLE: std::cell::Cell<Option<fn(&Path)>> = const { std::cell::Cell::new(None) };
  /// Runs after the first incomplete or unreadable confirmation snapshot.
  pub(super) static RUN_ON_INCOMPLETE: std::cell::Cell<Option<fn(&Path)>> = const { std::cell::Cell::new(None) };
}

pub(super) fn after_pending_read(path: &Path) {
  if let Some(run) = RUN_ON_SETTLE.take() {
    run(path);
  }
  if let Some(change) = CHANGE_ON_SETTLE.take() {
    Connection::open(path)
      .expect("fixture")
      .execute(
        &format!("UPDATE message SET {change} WHERE ROWID = (SELECT MAX(ROWID) FROM message)"),
        [],
      )
      .expect("change pending row");
    write_rows(
      path,
      &json!({"chat_guid": DIRECT, "text": "Hello"}),
      1,
      RowState::Delivered,
    );
  }
}

#[test]
fn changed_pending_rows_invalidate_success_without_switching_sends() {
  let store = sample_store();
  let runner = fake(&store, Fake::Pending);
  let _budget = set_test_budget(Duration::from_secs(2));
  for change in [
    "text = 'Changed', is_delivered = 1",
    "date_retracted = 1, is_delivered = 1",
  ] {
    CHANGE_ON_SETTLE.set(Some(change));
    let error = send(&store, json!({"chat_identifier": DIRECT, "text": "Hello"})).expect_err("original row changed");
    assert_eq!(error.code, "send_unconfirmed");
    assert!(error.message.contains("messages_list_messages"));
  }
  assert_eq!(runner.calls(), 2);
}

#[test]
fn a_different_outgoing_message_never_confirms_or_retries() {
  let store = sample_store();
  let runner = fake(
    &store,
    Fake::Outbox(|path, _| {
      write_rows(
        path,
        &json!({"chat_guid": DIRECT, "text": "Other message"}),
        1,
        RowState::Delivered,
      );
      write_rows(
        path,
        &json!({"chat_guid": DIRECT, "text": "Hello "}),
        1,
        RowState::Failed,
      );
    }),
  );
  let _budget = set_test_budget(Duration::ZERO);
  let error = send(&store, json!({"chat_identifier": DIRECT, "text": "Hello"})).expect_err("no exact text");
  assert_eq!(error.code, "send_unconfirmed");
  assert!(!error.message.contains("Other message"));
  assert_eq!(runner.calls(), 1);
}

#[test]
fn a_new_local_recipient_does_not_confirm_by_suffix_alone() {
  let store = sample_store();
  let runner = fake(
    &store,
    Fake::Outbox(|path, _| {
      write_rows(
        path,
        &json!({"to": "+442075550142", "text": "Hi"}),
        1,
        RowState::Delivered,
      );
    }),
  );
  let _budget = set_test_budget(Duration::ZERO);
  let error = send(&store, json!({"to": "207 555 0142", "text": "Hi"})).expect_err("unknown full number");
  assert_eq!(error.code, "send_unconfirmed");
  assert_eq!(runner.calls(), 1);
}

#[test]
fn attributes_confirm_exact_text_past_unrelated_failures() {
  let store = sample_store();
  let runner = fake(
    &store,
    Fake::Outbox(|path, _| {
      write_rows(
        path,
        &json!({"chat_guid": DIRECT, "text": "Hello"}),
        1,
        RowState::Failed,
      );
      let conn = Connection::open(path).expect("fixture");
      insert_message(
        &conn,
        &Msg {
          guid: "ATTRIBUTED-SEND",
          chat: 1,
          from_me: true,
          delivered: true,
          body: Some(super::typedstream::encode_for_tests(" Hello\n")),
          ..Msg::default()
        },
      );
    }),
  );
  let _budget = set_test_budget(Duration::ZERO);
  let result = send(&store, json!({"chat_identifier": DIRECT, "text": " Hello\n"})).expect("exact archived text");
  assert_eq!(result["messages"][0]["message_identifier"], "ATTRIBUTED-SEND");
  assert_eq!(runner.calls(), 1);
}

#[test]
fn raw_recipient_confirmation_requires_the_full_handle_and_service() {
  let store = sample_store();
  let runner = fake(
    &store,
    Fake::Outbox(|path, _| {
      for (to, service) in [("+445555550101", "imessage"), (JORDAN, "sms")] {
        write_rows(
          path,
          &json!({"to": to, "service": service, "text": "Hello"}),
          1,
          RowState::Delivered,
        );
      }
    }),
  );
  let _budget = set_test_budget(Duration::ZERO);
  let error = send(&store, json!({"to": JORDAN, "text": "Hello"})).expect_err("different recipient or service");
  assert_eq!(error.code, "send_unconfirmed");
  assert_eq!(runner.calls(), 1);
}

#[test]
fn a_different_file_with_the_same_name_and_size_does_not_confirm() {
  let store = sample_store();
  let runner = fake(
    &store,
    Fake::Outbox(|path, request| {
      write_rows(path, request, 1, RowState::Delivered);
      let other = path.with_file_name("Attachments").join("card.txt");
      std::fs::write(&other, b"wrong").expect("unrelated file");
      write_rows(
        path,
        &json!({"chat_guid": DIRECT, "files": [other]}),
        1,
        RowState::Delivered,
      );
    }),
  );
  let _budget = set_test_budget(Duration::ZERO);
  let file = home_file(&store, "card.txt", b"right");
  let error = send(
    &store,
    json!({"chat_identifier": DIRECT, "text": "Card", "file_paths": [file]}),
  )
  .expect_err("only text matched");
  assert_eq!(error.code, "send_unconfirmed");
  assert!(error.message.contains("confirmed 1 of 2"));
  assert_eq!(runner.calls(), 1);
}

#[test]
fn file_only_send_skips_unrelated_text_and_confirms_a_messages_copy() {
  let store = sample_store();
  let runner = fake(
    &store,
    Fake::Outbox(|path, request| {
      write_rows(
        path,
        &json!({"chat_guid": DIRECT, "text": "Unrelated"}),
        1,
        RowState::Delivered,
      );
      let copy = path.with_file_name("Attachments").join("card.txt");
      std::fs::copy(request["files"][0].as_str().expect("staged"), &copy).expect("Messages copy");
      write_rows(
        path,
        &json!({"chat_guid": DIRECT, "files": [copy]}),
        1,
        RowState::Delivered,
      );
    }),
  );
  let _budget = set_test_budget(Duration::ZERO);
  let file = home_file(&store, "card.txt", b"right");
  let result = send(&store, json!({"chat_identifier": DIRECT, "file_paths": [file]})).expect("copied file");
  assert_eq!(result["messages"][0]["attachments"][0]["title"], "card.txt");
  assert_eq!(runner.calls(), 1);
}

#[test]
fn a_send_only_agent_does_not_learn_whether_the_file_is_there() {
  for read_attachments in [false, true] {
    let store = sample_store();
    let _runner = fake(&store, Fake::Deliver);
    let file = home_file(&store, "card.txt", b"right");
    let ctx = Context {
      read_attachments,
      ..Context::store_only()
    };
    let arguments = json!({"chat_identifier": DIRECT, "file_paths": [file]});
    let sent = call_with_store(&store.path, "send_message", &arguments, &ctx)
      .expect("sent")
      .payload;
    let card = &sent["messages"][0]["attachments"][0];
    assert_eq!(card["title"], "card.txt");
    assert_eq!(card.get("file_unavailable").is_some(), !read_attachments);
  }
}

/// Longer than one comparison step, so a comparison at the deadline stops before the end.
const LONG_FILE: [u8; 40 * 1024] = [7; 40 * 1024];

fn messages_copy(path: &Path) -> PathBuf {
  path.with_file_name("Attachments").join("card.txt")
}

fn write_copied_file(path: &Path, request: &Value) {
  let copy = messages_copy(path);
  std::fs::copy(request["files"][0].as_str().expect("staged"), &copy).expect("Messages copy");
  write_rows(
    path,
    &json!({"chat_guid": DIRECT, "files": [copy]}),
    1,
    RowState::Pending,
  );
}

/// What changes after the first pending read, and the status or error code the send returns.
type SettleCase = (fn(&Path), Result<&'static str, &'static str>);

#[test]
fn settling_rechecks_changed_copies_and_detects_a_failed_delivery() {
  let cases: [SettleCase; 4] = [
    (|_| {}, Ok("sending")),
    // Rewritten with the same bytes: the pending result still applies.
    (
      |path| std::fs::write(messages_copy(path), LONG_FILE).expect("rewrite"),
      Ok("sending"),
    ),
    (
      |path| std::fs::write(messages_copy(path), [8; LONG_FILE.len()]).expect("replace"),
      Err("send_unconfirmed"),
    ),
    (
      |path| {
        std::fs::write(messages_copy(path), LONG_FILE).expect("rewrite");
        Connection::open(path)
          .expect("fixture")
          .execute(
            "UPDATE message SET error = 22 WHERE ROWID = (SELECT MAX(ROWID) FROM message)",
            [],
          )
          .expect("mark failed");
      },
      Err("send_failed"),
    ),
  ];
  for (change, expected) in cases {
    let store = sample_store();
    let runner = fake(&store, Fake::Outbox(write_copied_file));
    let file = home_file(&store, "card.txt", &LONG_FILE);
    let _budget = set_test_budget(Duration::from_millis(240));
    RUN_ON_SETTLE.set(Some(change));
    let result = send(&store, json!({"chat_identifier": DIRECT, "file_paths": [file]}));
    let status = match &result {
      Ok(sent) => Ok(sent["messages"][0]["status"].as_str().expect("status")),
      Err(error) => Err(error.code),
    };
    assert_eq!(status, expected);
    assert_eq!(runner.calls(), 1);
  }
}

thread_local! {
  /// Runs once, after equal bytes are read and before the files are checked for changes.
  static RUN_AFTER_COMPARE: std::cell::Cell<Option<fn(&Path, &Path)>> = const { std::cell::Cell::new(None) };
}

/// Clears an unused hook, also when the test panics.
struct CompareHookGuard;

impl Drop for CompareHookGuard {
  fn drop(&mut self) {
    RUN_AFTER_COMPARE.set(None);
  }
}

pub(super) fn after_byte_comparison(source: &Path, copy: &Path) {
  if let Some(run) = RUN_AFTER_COMPARE.take() {
    run(source, copy);
  }
}

/// One more byte, so the size changes whatever the clock resolution.
fn append_byte(path: &Path) {
  use std::io::Write;
  std::fs::OpenOptions::new()
    .append(true)
    .open(path)
    .and_then(|mut file| file.write_all(b"!"))
    .expect("append");
}

#[test]
fn a_file_changed_during_comparison_does_not_confirm() {
  let changes: [fn(&Path, &Path); 2] = [|source, _| append_byte(source), |_, copy| append_byte(copy)];
  for change in changes {
    let store = sample_store();
    let runner = fake(
      &store,
      Fake::Outbox(|path, request| {
        let copy = messages_copy(path);
        std::fs::copy(request["files"][0].as_str().expect("staged"), &copy).expect("Messages copy");
        write_rows(
          path,
          &json!({"chat_guid": DIRECT, "files": [copy]}),
          1,
          RowState::Delivered,
        );
      }),
    );
    let _budget = set_test_budget(Duration::ZERO);
    let file = home_file(&store, "card.txt", b"right");
    let _hook = CompareHookGuard;
    RUN_AFTER_COMPARE.set(Some(change));
    let error = send(&store, json!({"chat_identifier": DIRECT, "file_paths": [file]})).expect_err("unstable file");
    assert!(RUN_AFTER_COMPARE.take().is_none(), "the files were never compared");
    assert_eq!(error.code, "send_unconfirmed");
    assert_eq!(runner.calls(), 1);
  }
}

#[test]
fn an_undecided_copy_does_not_hide_the_next_exact_row() {
  let store = sample_store();
  let runner = fake(
    &store,
    Fake::Outbox(|path, request| {
      // Same name, size, and first block; only the last byte differs.
      let mut bytes = LONG_FILE;
      bytes[LONG_FILE.len() - 1] = 8;
      let other = messages_copy(path);
      std::fs::write(&other, bytes).expect("unrelated file");
      write_rows(
        path,
        &json!({"chat_guid": DIRECT, "files": [other]}),
        1,
        RowState::Pending,
      );
      write_rows(path, request, 1, RowState::Delivered);
    }),
  );
  let _budget = set_test_budget(Duration::ZERO);
  let file = home_file(&store, "card.txt", &LONG_FILE);
  let sent = send(&store, json!({"chat_identifier": DIRECT, "file_paths": [file]})).expect("exact row");
  assert_eq!(sent["messages"].as_array().map(Vec::len), Some(1));
  // Only the exact row is delivered; the unrelated one is pending.
  assert_eq!(sent["messages"][0]["status"], "delivered");
  assert_eq!(runner.calls(), 1);
}

#[test]
fn parts_that_arrive_out_of_order_return_in_the_requested_order() {
  let store = sample_store();
  let runner = fake(
    &store,
    Fake::Outbox(|path, request| {
      let (first, second) = (&request["files"][0], &request["files"][1]);
      for (rows, state) in [
        (json!({"chat_guid": DIRECT, "files": [second]}), RowState::Pending),
        // Already matched: neither reused for the first file nor counted as a failure.
        (json!({"chat_guid": DIRECT, "files": [second]}), RowState::Failed),
        (json!({"chat_guid": DIRECT, "text": "Hello"}), RowState::Pending),
        (json!({"chat_guid": DIRECT, "files": [first]}), RowState::Pending),
      ] {
        write_rows(path, &rows, 1, state);
      }
    }),
  );
  // Long enough for a second read, which checks the rows already matched.
  let _budget = set_test_budget(Duration::from_millis(240));
  let files = [
    home_file(&store, "first.txt", b"same"),
    home_file(&store, "second.txt", b"same"),
  ];
  let sent = send(
    &store,
    json!({"chat_identifier": DIRECT, "text": "Hello", "file_paths": files}),
  )
  .expect("every part appeared");
  let messages = sent["messages"].as_array().expect("messages");
  assert_eq!(messages.len(), 3);
  assert_eq!(messages[0]["text"], "Hello");
  assert_eq!(messages[1]["attachments"][0]["title"], "first.txt");
  assert_eq!(messages[2]["attachments"][0]["title"], "second.txt");
  assert_eq!(runner.calls(), 1);
}

#[test]
fn a_repeated_staged_file_confirms_only_its_own_part() {
  let store = sample_store();
  let _runner = fake(
    &store,
    Fake::Outbox(|path, request| {
      let rows = json!({"chat_guid": DIRECT, "files": [request["files"][1]]});
      write_rows(path, &rows, 1, RowState::Delivered);
      write_rows(path, &rows, 1, RowState::Delivered);
    }),
  );
  let _budget = set_test_budget(Duration::ZERO);
  // The same name and bytes, so only the staging path tells them apart.
  let file = home_file(&store, "card.txt", b"same");
  let error = send(&store, json!({"chat_identifier": DIRECT, "file_paths": [file, file]})).expect_err("one part");
  assert_eq!(error.code, "send_unconfirmed");
  assert!(error.message.contains("confirmed 1 of 2"), "{}", error.message);
}

#[test]
fn a_copy_never_confirms_an_earlier_part_out_of_order() {
  let cases: [(fn(&Path, &Value), Value); 2] = [
    // The copy appears before the text.
    (
      |path, _| {
        write_rows(
          path,
          &json!({"chat_guid": DIRECT, "text": "Hello"}),
          1,
          RowState::Delivered,
        );
      },
      json!({"text": "Hello", "file_paths": ["card.txt"]}),
    ),
    // The copy of the first file appears after the second file.
    (|_, _| {}, json!({"file_paths": ["card.txt", "second.txt"]})),
  ];
  for (after_copy, mut arguments) in cases {
    let store = sample_store();
    let path = store.path.clone();
    let _runner = set_runner_for_test(move |request| {
      if request["files"][1].is_string() {
        let second = json!({"chat_guid": DIRECT, "files": [request["files"][1]]});
        write_rows(&path, &second, 1, RowState::Delivered);
      }
      let copy = messages_copy(&path);
      std::fs::copy(request["files"][0].as_str().expect("staged"), &copy).expect("Messages copy");
      let copied = json!({"chat_guid": DIRECT, "files": [copy]});
      write_rows(&path, &copied, 1, RowState::Delivered);
      after_copy(&path, request);
      Ok(ScriptOutcome::Accepted { sent: 2 })
    });
    let _budget = set_test_budget(Duration::ZERO);
    arguments["chat_identifier"] = DIRECT.into();
    for file in arguments["file_paths"].as_array_mut().expect("files") {
      *file = json!(home_file(&store, file.as_str().expect("name"), b"right"));
    }
    let error = send(&store, arguments).expect_err("the copy is out of order");
    assert_eq!(error.code, "send_unconfirmed");
    assert!(error.message.contains("confirmed 1 of 2"), "{}", error.message);
  }
}

#[test]
fn replacing_an_out_of_order_staging_path_with_a_copy_does_not_confirm_it() {
  for with_text in [true, false] {
    let store = sample_store();
    let runner = fake(
      &store,
      Fake::Outbox(|path, request| {
        std::fs::copy(request["files"][0].as_str().unwrap(), messages_copy(path)).unwrap();
        if request["files"][1].is_string() {
          write_rows(
            path,
            &json!({"chat_guid":DIRECT, "files":[request["files"][1]]}),
            1,
            RowState::Pending,
          );
        }
        write_rows(
          path,
          &json!({"chat_guid":DIRECT, "files":request["files"]}),
          1,
          RowState::Pending,
        );
        if request["text"].is_string() {
          write_rows(path, &json!({"chat_guid":DIRECT, "text":"Hello"}), 1, RowState::Pending);
        }
      }),
    );
    RUN_ON_SETTLE.set(Some(|path| {
      Connection::open(path)
        .unwrap()
        .execute(
          "UPDATE attachment SET filename = ?1 WHERE ROWID = (SELECT MAX(ROWID) FROM attachment)",
          params![messages_copy(path).to_str().unwrap()],
        )
        .unwrap();
    }));
    let _budget = set_test_budget(Duration::from_millis(240));
    let file = home_file(&store, "card.txt", b"right");
    let args = if with_text {
      json!({"chat_identifier":DIRECT, "text":"Hello", "file_paths":[file]})
    } else {
      let second = home_file(&store, "second.txt", b"second");
      json!({"chat_identifier":DIRECT, "file_paths":[file, second]})
    };
    let err = send(&store, args).unwrap_err();
    assert_eq!(err.code, "send_unconfirmed");
    assert_eq!(runner.calls(), 1);
  }
}

/// Marks the newest row failed, and records a copy that is not there for the attachment `back` rows before the newest.
fn fail_newest_and_lose_copy(path: &Path, back: i64) {
  let conn = Connection::open(path).expect("fixture");
  conn
    .execute(
      "UPDATE message SET error = 22 WHERE ROWID = (SELECT MAX(ROWID) FROM message)",
      [],
    )
    .expect("mark failed");
  conn
    .execute(
      "UPDATE attachment SET filename = ?1 WHERE ROWID = (SELECT MAX(ROWID) FROM attachment) - ?2",
      params![messages_copy(path).to_str().expect("path"), back],
    )
    .expect("replace staging path");
}

#[test]
fn only_a_verified_part_reports_its_failure_after_a_row_changes() {
  let failed: &[&str] = &["1 of 2 as not delivered", "Confirmed sent: 0. Unconfirmed: 1."];
  type ChangedPart = (fn(&Path), &'static str, &'static [&'static str]);
  let cases: [ChangedPart; 2] = [
    // The first file is lost; the failed second one keeps its staging path.
    (|path| fail_newest_and_lose_copy(path, 1), "send_failed", failed),
    // The failed second file is the one lost, so its error proves nothing about this send.
    (
      |path| fail_newest_and_lose_copy(path, 0),
      "send_unconfirmed",
      &["may have been sent"],
    ),
  ];
  for read_attachments in [false, true] {
    for (change, code, words) in cases {
      let store = sample_store();
      let runner = fake(&store, Fake::Pending);
      let _budget = set_test_budget(Duration::from_secs(2));
      let files = [
        home_file(&store, "first.txt", b"one"),
        home_file(&store, "second.txt", b"two"),
      ];
      let ctx = Context {
        read_attachments,
        ..Context::store_only()
      };
      RUN_ON_SETTLE.set(Some(change));
      let arguments = json!({"chat_identifier": DIRECT, "file_paths": files});
      let error = call_with_store(&store.path, "send_message", &arguments, &ctx)
        .map(|output| output.payload)
        .expect_err("a row changed");
      assert!(RUN_ON_SETTLE.take().is_none(), "both files were never seen pending");
      assert_eq!(error.code, code, "{}", error.message);
      for expected in words {
        assert!(error.message.contains(expected), "{expected}: {}", error.message);
      }
      assert_eq!(runner.calls(), 1);
    }
  }
}

#[test]
fn a_copy_changed_during_settling_cannot_report_its_own_failure_or_hide_another() {
  for failed_copy in [true, false] {
    let store = sample_store();
    let runner = fake(&store, Fake::Pending);
    let _budget = set_test_budget(Duration::from_secs(2));
    let files = [
      home_file(&store, "first.txt", b"one"),
      home_file(&store, "second.txt", b"two"),
    ];
    let _hook = CompareHookGuard;
    // The exact sibling's failure must surface on this poll, even if the store never responds again.
    let _faults = (!failed_copy).then(|| super::store::fail_snapshots_after(3));
    RUN_ON_SETTLE.set(Some(if failed_copy {
      |path| {
        std::fs::write(messages_copy(path), b"two").expect("copy second file");
        fail_newest_and_lose_copy(path, 0);
      }
    } else {
      |path| {
        std::fs::write(messages_copy(path), b"one").expect("copy first file");
        fail_newest_and_lose_copy(path, 1);
      }
    }));
    RUN_AFTER_COMPARE.set(Some(|_, copy| append_byte(copy)));
    let error = send(&store, json!({"chat_identifier": DIRECT, "file_paths": files})).expect_err("copy changed");
    assert!(RUN_AFTER_COMPARE.take().is_none(), "the files were never compared");
    if failed_copy {
      assert_eq!(error.code, "send_unconfirmed", "{}", error.message);
    } else {
      assert_eq!(error.code, "send_failed", "{}", error.message);
      assert!(error.message.contains("Confirmed sent: 0. Unconfirmed: 1."));
    }
    assert_eq!(runner.calls(), 1);
  }
}

#[test]
fn a_surviving_copy_can_report_failure_after_a_preceding_copy_disappears() {
  let store = sample_store();
  let runner = fake(
    &store,
    Fake::Outbox(|path, request| {
      let copies = ["first.txt", "second.txt"].map(|name| path.with_file_name("Attachments").join(name));
      for (index, copy) in copies.iter().enumerate() {
        std::fs::copy(request["files"][index].as_str().expect("staged"), copy).expect("copy");
      }
      write_rows(
        path,
        &json!({"chat_guid": DIRECT, "files": copies}),
        2,
        RowState::Pending,
      );
    }),
  );
  let _budget = set_test_budget(Duration::from_secs(2));
  let files = [
    home_file(&store, "first.txt", b"one"),
    home_file(&store, "second.txt", b"two"),
  ];
  RUN_ON_SETTLE.set(Some(|path| {
    std::fs::remove_file(path.with_file_name("Attachments").join("first.txt")).expect("first copy disappeared");
    Connection::open(path)
      .unwrap()
      .execute(
        "UPDATE message SET error = 22 WHERE ROWID = (SELECT MAX(ROWID) FROM message)",
        [],
      )
      .unwrap();
  }));
  let error = send(&store, json!({"chat_identifier": DIRECT, "file_paths": files})).expect_err("failed second copy");
  assert_eq!(error.code, "send_failed", "{}", error.message);
  assert!(error.message.contains("Confirmed sent: 0. Unconfirmed: 1."));
  assert_eq!(runner.calls(), 1);
}

#[test]
fn a_failed_detail_read_cannot_release_an_already_matched_row() {
  let store = sample_store();
  let runner = fake(&store, Fake::Pending);
  let _budget = set_test_budget(Duration::from_secs(2));
  let file = home_file(&store, "card.txt", b"right");
  RUN_ON_SETTLE.set(Some(|path| {
    // The text no longer matches. The file row still matches, but cannot be decoded in page_messages.
    Connection::open(path)
      .unwrap()
      .execute_batch(
        "UPDATE message SET text = 'changed' WHERE guid LIKE 'SENT-%' AND text = 'Hello';
       UPDATE message SET date_read = X'00' WHERE ROWID = (SELECT MAX(ROWID) FROM message);",
      )
      .unwrap();
  }));
  RUN_ON_INCOMPLETE.set(Some(|path| {
    // A different send adds the same text while the file's metadata recovers.
    Connection::open(path).unwrap().execute(
      "UPDATE message SET date_read = 0, is_sent = 1, is_delivered = 1 WHERE ROWID = (SELECT MAX(ROWID) FROM message)", []
    ).unwrap();
    write_rows(path, &json!({"chat_guid": DIRECT, "text": "Hello"}), 1, RowState::Delivered);
  }));
  let error = send(
    &store,
    json!({"chat_identifier": DIRECT, "text": "Hello", "file_paths": [file]}),
  )
  .expect_err("the later text is not ours");
  assert!(
    RUN_ON_INCOMPLETE.take().is_none(),
    "the unreadable snapshot was not exercised"
  );
  assert_eq!(error.code, "send_unconfirmed", "{}", error.message);
  assert!(error.message.contains("changed during confirmation"));
  assert_eq!(runner.calls(), 1);
}

#[test]
fn an_early_file_keeps_the_later_text_in_the_same_chat() {
  for joined in [true, false] {
    let store = sample_store();
    store
      .connection()
      .execute_batch(
        "INSERT INTO chat (guid, style, service_name, chat_identifier) \
         VALUES ('iMessage;-;other', 45, 'iMessage', '+15555550101'); \
       INSERT INTO chat_handle_join (chat_id, handle_id) \
         SELECT (SELECT ROWID FROM chat WHERE guid = 'iMessage;-;other'), handle_id \
         FROM chat_handle_join WHERE chat_id = 1;",
      )
      .expect("second chat with the same person");
    let path = store.path.clone();
    let _runner = set_runner_for_test(move |request| {
      write_rows(
        &path,
        &json!({"chat_guid":DIRECT, "files":request["files"]}),
        1,
        RowState::Delivered,
      );
      if !joined {
        Connection::open(&path)
          .unwrap()
          .execute_batch(
            "UPDATE message SET handle_id=1 WHERE ROWID=(SELECT MAX(ROWID) FROM message);
         DELETE FROM chat_message_join WHERE message_id=(SELECT MAX(ROWID) FROM message);",
          )
          .unwrap();
      }
      write_rows(
        &path,
        &json!({"chat_guid":"iMessage;-;other", "text":"Hello"}),
        1,
        RowState::Delivered,
      );
      Ok(ScriptOutcome::Accepted { sent: 2 })
    });
    let _budget = set_test_budget(Duration::ZERO);
    let file = home_file(&store, "card.txt", b"right");
    let error = send(&store, json!({"to": JORDAN, "text": "Hello", "file_paths": [file]})).expect_err("two chats");
    assert_eq!(error.code, "send_unconfirmed");
    assert!(error.message.contains("confirmed 1 of 2"), "{}", error.message);
  }
}

/// Each message carries Jordan's handle; the chat's own evidence can arrive separately.
fn write_parts_with_own_handle(path: &Path, request: &Value, change: &str, file_first: bool) {
  let files = request["files"].as_array().map_or(0, Vec::len);
  if file_first {
    write_rows(
      path,
      &json!({"chat_guid": DIRECT, "files": request["files"]}),
      files,
      RowState::Delivered,
    );
    if request["text"].is_string() {
      write_rows(
        path,
        &json!({"chat_guid": DIRECT, "text": request["text"]}),
        1,
        RowState::Delivered,
      );
    }
  } else {
    write_rows(
      path,
      &json!({"chat_guid": DIRECT, "text": request["text"], "files": request["files"]}),
      files + usize::from(request["text"].is_string()),
      RowState::Delivered,
    );
  }
  Connection::open(path)
    .expect("fixture")
    .execute_batch(&format!(
      "PRAGMA foreign_keys=OFF; UPDATE message SET handle_id = 1 WHERE guid LIKE 'SENT-%'; {change};"
    ))
    .expect("change chat");
}

const NO_PARTICIPANTS: &str = "DELETE FROM chat_handle_join WHERE chat_id = 1";

#[test]
fn several_parts_need_a_verified_direct_chat() {
  for file_first in [true, false] {
    for change in [
      NO_PARTICIPANTS,
      "UPDATE chat SET style = 43 WHERE ROWID = 1",
      "UPDATE chat_message_join SET chat_id = 999 WHERE chat_id=1",
      "INSERT INTO chat_message_join (chat_id, message_id) SELECT 2, message_id FROM chat_message_join WHERE chat_id=1",
      // A second participant whose handle row is missing.
      "INSERT INTO chat_handle_join (chat_id, handle_id) VALUES (1, 999)",
    ] {
      let store = sample_store();
      let path = store.path.clone();
      let _runner = set_runner_for_test(move |request| {
        write_parts_with_own_handle(&path, request, change, file_first);
        Ok(ScriptOutcome::Accepted { sent: 2 })
      });
      let _budget = set_test_budget(Duration::ZERO);
      let file = home_file(&store, "card.txt", b"right");
      let error = send(&store, json!({"to": JORDAN, "text": "Hello", "file_paths": [file]})).expect_err(change);
      assert_eq!(error.code, "send_unconfirmed", "{change}");
      assert!(
        error.message.contains("confirmed 0 of 2"),
        "{change}: {}",
        error.message
      );
    }
  }
}

#[test]
fn a_single_part_may_carry_the_recipient_itself() {
  for change in [
    NO_PARTICIPANTS,
    "UPDATE chat_handle_join SET handle_id = 999 WHERE chat_id = 1",
  ] {
    let store = sample_store();
    let path = store.path.clone();
    let _runner = set_runner_for_test(move |request| {
      write_parts_with_own_handle(&path, request, change, true);
      Ok(ScriptOutcome::Accepted { sent: 1 })
    });
    let _budget = set_test_budget(Duration::ZERO);
    let file = home_file(&store, "card.txt", b"right");
    for arguments in [
      json!({"to": JORDAN, "text": "Hello"}),
      json!({"to": JORDAN, "file_paths": [file]}),
    ] {
      let sent = send(&store, arguments).expect("the row names the recipient");
      assert_eq!(sent["messages"].as_array().map(Vec::len), Some(1));
      assert_eq!(sent["messages"][0]["status"], "delivered");
    }
  }
}

#[test]
fn several_parts_confirm_once_the_participant_appears() {
  for file_first in [true, false] {
    let store = sample_store();
    let path = store.path.clone();
    let _runner = set_runner_for_test(move |request| {
      write_parts_with_own_handle(&path, request, NO_PARTICIPANTS, file_first);
      Ok(ScriptOutcome::Accepted { sent: 2 })
    });
    RUN_ON_INCOMPLETE.set(Some(|path| {
      Connection::open(path)
        .expect("fixture")
        .execute("INSERT INTO chat_handle_join (chat_id, handle_id) VALUES (1, 1)", [])
        .expect("restore participant");
    }));
    let _budget = set_test_budget(Duration::from_secs(2));
    let file = home_file(&store, "card.txt", b"right");
    let result = send(&store, json!({"to": JORDAN, "text": "Hello", "file_paths": [file]}));
    assert!(
      RUN_ON_INCOMPLETE.take().is_none(),
      "confirmation did not wait for the missing participant"
    );
    let sent = result.expect("both parts in the verified chat");
    // Only a read after the restore can show the participant.
    assert_eq!(sent["chat"]["participants"][0]["handle"], JORDAN);
    assert_eq!(sent["messages"].as_array().map(Vec::len), Some(2));
    assert_eq!(sent["messages"][0]["text"], "Hello");
    assert_eq!(sent["messages"][1]["attachments"][0]["title"], "card.txt");
  }
}

#[test]
fn an_unverified_copy_does_not_prompt_a_retry_after_timeout() {
  for read_attachments in [false, true] {
    let store = sample_store();
    let runner = fake(&store, Fake::TimeoutOutbox(write_copied_file));
    let _budget = set_test_budget(Duration::ZERO);
    let file = home_file(&store, "card.txt", &LONG_FILE);
    let ctx = Context {
      read_attachments,
      ..Context::store_only()
    };
    let arguments = json!({"chat_identifier": DIRECT, "file_paths": [file]});
    let error = call_with_store(&store.path, "send_message", &arguments, &ctx)
      .map(|output| output.payload)
      .expect_err("no file access or comparison budget");
    assert_eq!(error.code, "send_unconfirmed");
    assert!(error.message.contains("Messages did not answer"), "{}", error.message);
    assert!(error.message.contains("may have been sent"), "{}", error.message);
    assert!(error.message.contains("confirmed 0 of 1"), "{}", error.message);
    assert!(
      error.message.contains("Check Messages before retrying"),
      "{}",
      error.message
    );
    assert!(!error.message.contains("permission"), "{}", error.message);
    assert_eq!(runner.calls(), 1);
  }
}

#[test]
fn maps_script_failures() {
  let store = sample_store();
  let cases: [FailureCase; 4] = [
    (
      || ScriptOutcome::NotStarted {
        number: -1743,
        no_account: false,
      },
      "automation_denied",
      "Nothing was sent",
    ),
    (
      || ScriptOutcome::NotStarted {
        number: 0,
        no_account: true,
      },
      "service_unavailable",
      "nothing was sent",
    ),
    (
      || ScriptOutcome::NotStarted {
        number: -1728,
        no_account: false,
      },
      "chat_not_found",
      "nothing was sent",
    ),
    (
      || ScriptOutcome::DispatchFailed { number: -1708, sent: 0 },
      "send_unconfirmed",
      "may have been sent",
    ),
  ];
  for (outcome, code, says) in cases {
    let _runner = fake(&store, Fake::Report(outcome));
    let error = send(&store, json!({ "chat_identifier": DIRECT, "text": "Hi" })).expect_err(code);
    assert_eq!(error.code, code);
    assert!(error.message.contains(says), "{}", error.message);
  }
  let denied = super::osascript::automation_denied();
  assert!(denied.message.contains("Automation") && denied.message.contains("Messages"));
}

#[test]
fn rejects_bad_requests_before_running_the_script() {
  let store = sample_store();
  let runner = fake(&store, Fake::Deliver);
  let file = home_file(&store, "note.txt", b"hi");
  let directory = store.path.parent().map(Path::to_path_buf).unwrap_or_default();
  let too_many: Vec<&PathBuf> = std::iter::repeat_n(&file, MAX_FILES + 1).collect();
  let bad = [
    json!({ "text": "Hi" }),
    json!({ "chat_identifier": DIRECT, "to": JORDAN, "text": "Hi" }),
    json!({ "chat_identifier": DIRECT }),
    json!({ "chat_identifier": DIRECT, "text": "   " }),
    json!({ "to": "not a number", "text": "Hi" }),
    json!({ "to": JORDAN, "text": "Hi", "service": "fax" }),
    json!({ "to": JORDAN, "file_paths": ["relative.txt"] }),
    json!({ "to": JORDAN, "file_paths": ["/nonexistent/abridge/file.txt"] }),
    json!({ "to": JORDAN, "file_paths": [directory] }),
    json!({ "to": JORDAN, "file_paths": too_many }),
    json!({ "to": JORDAN, "text": "x".repeat(super::send::MAX_TEXT_CHARS + 1) }),
  ];
  for arguments in bad {
    let error = send(&store, arguments.clone()).expect_err("invalid");
    assert_eq!(error.code, "invalid_arguments", "{arguments}");
    assert!(error.message.contains("nothing was sent"), "{}", error.message);
  }
  let missing = send(&store, json!({ "chat_identifier": "iMessage;-;nobody", "text": "Hi" })).expect_err("missing");
  assert_eq!(missing.code, "chat_not_found");
  assert_eq!(runner.calls(), 0);
}

#[test]
fn a_store_error_before_the_script_says_nothing_was_sent() {
  let missing = std::env::temp_dir().join("abridge-messages-send-missing/Library/Messages/chat.db");
  let error = call_with_store(
    &missing,
    "send_message",
    &json!({ "to": JORDAN, "text": "Hi" }),
    &Context::store_only(),
  )
  .expect_err("missing store");
  assert_eq!(error.code, "messages_store_not_found");
  assert!(error.message.ends_with("nothing was sent"), "{}", error.message);
}

#[test]
fn a_store_error_after_acceptance_is_send_unconfirmed() {
  let store = sample_store();
  let _runner = fake(&store, Fake::RemoveStore);
  let error = send(&store, json!({ "chat_identifier": DIRECT, "text": "Hi" })).expect_err("unconfirmed");
  assert_eq!(error.code, "send_unconfirmed");
  assert!(
    error.message.contains("may have been sent") && error.message.contains("messages_list_messages"),
    "{}",
    error.message
  );
}

#[test]
fn a_failed_staging_removes_the_copies_already_made() {
  let store = sample_store();
  let first = home_file(&store, "first.txt", b"one");
  let gone = store.path.with_file_name("missing-second.txt");
  let error = super::send::stage_files(&store.path, &[first, gone], None).expect_err("second copy fails");
  assert_eq!(error.code, "send_failed");
  assert!(error.message.contains("nothing was sent"));
  let root = store
    .path
    .parent()
    .map(|messages| messages.join("Attachments/abridge"))
    .expect("root");
  let left = std::fs::read_dir(&root).map(|entries| entries.count()).unwrap_or(0);
  assert_eq!(left, 0, "staged folders must be removed");
}

#[test]
fn a_send_reports_sending_until_messages_marks_it() {
  let store = sample_store();
  let _runner = fake(&store, Fake::Pending);
  let _budget = set_test_budget(Duration::ZERO);
  let sent = send(&store, json!({ "chat_identifier": DIRECT, "text": "Hello" })).expect("sent");
  assert_eq!(sent["messages"][0]["status"], "sending");
}

#[test]
fn a_timeout_still_confirms_a_row_that_appeared() {
  let store = sample_store();
  let _runner = fake(&store, Fake::TimeoutDeliver);
  let sent = send(&store, json!({ "chat_identifier": DIRECT, "text": "Hello" })).expect("confirmed after timeout");
  assert_eq!(sent["messages"][0]["status"], "delivered");
}

#[test]
fn a_timeout_with_an_unreadable_store_does_not_blame_permissions() {
  let store = sample_store();
  let runner = fake(&store, Fake::TimeoutDeliver);
  let _budget = set_test_budget(Duration::ZERO);
  let _faults = super::store::fail_snapshots_after(1);
  let error = send(&store, json!({ "chat_identifier": DIRECT, "text": "Hello" })).expect_err("unconfirmed");
  assert_eq!(error.code, "send_unconfirmed");
  assert!(error.message.contains("may have been sent"));
  assert!(!error.message.contains("permission"));
  assert_eq!(runner.calls(), 1);
}

#[test]
fn a_timeout_without_a_row_names_the_permission_prompt() {
  for budget in [Duration::ZERO, Duration::from_millis(150)] {
    let store = sample_store();
    let _runner = fake(&store, Fake::TimeoutSilent);
    let _budget = set_test_budget(budget);
    let error = send(&store, json!({ "chat_identifier": DIRECT, "text": "Hello" })).expect_err("unconfirmed");
    assert_eq!(error.code, "send_unconfirmed");
    for words in [
      "permission",
      "prompt",
      "may still have been sent",
      "messages_list_messages",
    ] {
      assert!(error.message.contains(words), "{words}: {}", error.message);
    }
  }
}

#[test]
fn a_local_number_cannot_choose_between_countries() {
  let store = sample_store();
  let conn = store.connection();
  let chat = new_direct_chat(&conn, "+445555550101", &json!("imessage"));
  insert_message(
    &conn,
    &Msg {
      guid: "UK-1",
      chat,
      text: Some("Other country"),
      minute: 300,
      ..Msg::default()
    },
  );
  drop(conn);
  let runner = fake(&store, Fake::Deliver);
  for field in ["chat_name", "to"] {
    let error = send(&store, json!({ (field): "555 555 0101", "text": "Hello" })).expect_err("ambiguous number");
    assert_eq!(error.code, "chat_name_ambiguous");
    assert!(error.message.contains("nothing was sent"));
    let candidates = &error.json()["candidates"];
    assert_eq!(candidates[0]["participants"][0]["handle"], "+445555550101");
    assert_eq!(candidates[1]["participants"][0]["handle"], JORDAN);
  }
  assert_eq!(runner.calls(), 0);
  let sent = send(&store, json!({"chat_name": "+1 (555) 555-0101", "text": "Hello"})).expect("full number");
  assert_eq!(sent["chat"]["chat_identifier"], DIRECT);
  assert_eq!(runner.request()["chat_guid"], DIRECT);
  assert_eq!(runner.calls(), 1);
}

#[test]
fn sends_to_a_chat_by_name_and_refuses_ambiguous_names() {
  let store = sample_store();
  let runner = fake(&store, Fake::Deliver);
  let sent = send(&store, json!({ "chat_name": "(555) 555-0101", "text": "Hi" })).expect("sent by handle");
  assert_eq!(runner.request()["chat_guid"], DIRECT);
  assert_eq!(sent["chat"]["chat_identifier"], DIRECT);
  assert_eq!(sent["chat"]["participants"][0]["handle"], JORDAN);
  assert!(sent["names_note"].as_str().is_some());

  let conn = Connection::open(&store.path).expect("open fixture");
  let sms_chat = new_direct_chat(&conn, "+15555550101", &json!("sms"));
  insert_message(
    &conn,
    &Msg {
      guid: "SMS-JORDAN-1",
      chat: sms_chat,
      text: Some("Old SMS thread"),
      minute: 200,
      service: "SMS",
      ..Msg::default()
    },
  );
  conn
    .execute(
      "INSERT INTO chat (guid, style, service_name, display_name, chat_identifier) \
       VALUES ('iMessage;+;chat-trip-2', 43, 'iMessage', 'Trip Crew', 'chat-trip-2')",
      [],
    )
    .expect("second group");
  let second_group = conn.last_insert_rowid();
  insert_message(
    &conn,
    &Msg {
      guid: "TRIP-2-1",
      chat: second_group,
      handle: 2,
      text: Some("Another trip"),
      minute: 61,
      ..Msg::default()
    },
  );
  drop(conn);
  // One handle on iMessage and SMS is one person: the send goes to the most recently active chat.
  let sent = send(&store, json!({ "chat_name": "+1 555 555 0101", "text": "Hi again" })).expect("most recent chat");
  assert_eq!(runner.request()["chat_guid"], "SMS;-;+15555550101");
  assert_eq!(sent["chat"]["chat_identifier"], "SMS;-;+15555550101");
  assert_eq!(sent["chat"]["service"], "sms");
  assert_eq!(sent["chat"]["participants"][0]["handle"], JORDAN);

  let before = runner.calls();
  let error = send(&store, json!({ "chat_name": "Trip Crew", "text": "Hi" })).expect_err("two groups");
  assert_eq!(error.code, "chat_name_ambiguous");
  assert!(error.message.ends_with("nothing was sent"), "{}", error.message);
  assert_eq!(error.json()["candidates"].as_array().map(Vec::len), Some(2));
  let error = send(&store, json!({ "chat_name": "Nobody Here", "text": "Hi" })).expect_err("no chat");
  assert_eq!(error.code, "chat_not_found");
  assert!(error.message.ends_with("nothing was sent"));
  let both = send(&store, json!({ "chat_name": "Trip Crew", "to": JORDAN, "text": "Hi" })).expect_err("both");
  assert_eq!(both.code, "invalid_arguments");
  assert_eq!(runner.calls(), before, "nothing reached Messages");
}

#[test]
fn service_narrows_a_named_persons_chats() {
  let store = sample_store();
  let runner = fake(&store, Fake::Deliver);
  let conn = Connection::open(&store.path).expect("open fixture");
  let sms_chat = new_direct_chat(&conn, "+15555550101", &json!("sms"));
  insert_message(
    &conn,
    &Msg {
      guid: "SMS-JORDAN-2",
      chat: sms_chat,
      text: Some("Newer SMS thread"),
      minute: 300,
      service: "SMS",
      ..Msg::default()
    },
  );
  drop(conn);
  // The SMS chat is the most recent, but service imessage picks the iMessage chat.
  send(
    &store,
    json!({ "chat_name": "+15555550101", "service": "imessage", "text": "On iMessage" }),
  )
  .expect("imessage chat");
  assert_eq!(runner.request()["chat_guid"], DIRECT);
  send(
    &store,
    json!({ "chat_identifier": DIRECT, "service": "imessage", "text": "Same service" }),
  )
  .expect("matching service");
  let before = runner.calls();
  let mismatch = send(
    &store,
    json!({ "chat_identifier": DIRECT, "service": "sms", "text": "Hi" }),
  )
  .expect_err("other");
  assert_eq!(mismatch.code, "chat_service_mismatch");
  assert!(mismatch.message.contains("this chat uses imessage") && mismatch.message.ends_with("nothing was sent"));
  let none = send(
    &store,
    json!({ "chat_name": "Trip Crew", "service": "sms", "text": "Hi" }),
  )
  .expect_err("no sms");
  assert_eq!(none.code, "chat_service_mismatch");
  assert!(none.message.contains("their chats use imessage"), "{}", none.message);
  assert_eq!(runner.calls(), before, "nothing reached Messages");
}

#[test]
fn an_imessage_send_waits_for_delivery_and_sms_stops_at_sent() {
  let store = sample_store();
  let _runner = fake(&store, Fake::SentOnly);
  // Delivery wait is the test budget (2 s): iMessage waits it out; SMS returns at once.
  let _budget = set_test_budget(Duration::from_secs(2));
  let started = std::time::Instant::now();
  let sent = send(&store, json!({ "chat_identifier": DIRECT, "text": "Hello" })).expect("sent");
  assert_eq!(sent["messages"][0]["status"], "sent");
  assert!(
    started.elapsed() >= Duration::from_secs(2),
    "iMessage waited for delivery"
  );
  let started = std::time::Instant::now();
  let sms = send(
    &store,
    json!({ "chat_identifier": super::fixture::SMS, "text": "Hello" }),
  )
  .expect("sms");
  assert_eq!(sms["messages"][0]["status"], "sent");
  assert!(started.elapsed() < Duration::from_secs(2), "SMS stops at sent");
}

#[test]
fn a_store_that_fails_after_the_row_appears_still_ends() {
  let store = sample_store();
  let _runner = fake(&store, Fake::Pending);
  let _budget = set_test_budget(Duration::from_millis(200));
  // The baseline read and the first confirmation read succeed; every later read fails as a locked store.
  let faults = super::store::fail_snapshots_after(2);
  let sent = send(&store, json!({ "chat_identifier": DIRECT, "text": "Hello" })).expect("last good read");
  assert_eq!(sent["messages"][0]["status"], "sending");
  assert_eq!(sent["messages"][0]["text"], "Hello");
  drop(faults);

  let _faults = super::store::fail_snapshots_after(1);
  let error = send(&store, json!({ "chat_identifier": DIRECT, "text": "Again" })).expect_err("never read");
  assert_eq!(error.code, "send_unconfirmed");
  assert!(error.message.contains("may have been sent"));
}

#[test]
fn a_failed_part_in_any_good_read_wins() {
  let store = sample_store();
  let _runner = fake(&store, Fake::FirstPendingRestFailed);
  let _budget = set_test_budget(Duration::from_millis(200));
  let file = home_file(&store, "card.txt", b"card");
  // The first confirmation read shows the failed part; every later read fails.
  let _faults = super::store::fail_snapshots_after(2);
  let error = send(
    &store,
    json!({ "chat_identifier": DIRECT, "text": "Hello", "file_paths": [file] }),
  )
  .expect_err("a part failed");
  assert_eq!(error.code, "send_failed");
  assert!(error.message.contains("not delivered"), "{}", error.message);
}

#[test]
fn a_failed_part_after_a_timeout_reports_both() {
  let store = sample_store();
  let runner = fake(&store, Fake::TimeoutPartial(RowState::Failed));
  let _budget = set_test_budget(Duration::ZERO);
  let file = home_file(&store, "card.txt", b"card");
  let error = send(
    &store,
    json!({ "chat_identifier": DIRECT, "text": "Hello", "file_paths": [file] }),
  )
  .expect_err("one part failed, one missing");
  assert_eq!(error.code, "send_failed");
  for words in [
    "Messages did not answer",
    "1 of 2 as not delivered",
    "Confirmed sent: 0. Unconfirmed: 1.",
    "Check Messages before retrying",
  ] {
    assert!(error.message.contains(words), "{words}: {}", error.message);
  }
  assert_eq!(runner.calls(), 1);
}

#[test]
fn a_timeout_after_rows_appeared_does_not_blame_a_permission_prompt() {
  for (state, sent) in [(RowState::Pending, 0), (RowState::Sent, 1)] {
    let store = sample_store();
    let runner = fake(&store, Fake::TimeoutPartial(state));
    let _budget = set_test_budget(Duration::ZERO);
    let file = home_file(&store, "card.txt", b"card");
    let error = send(
      &store,
      json!({ "chat_identifier": DIRECT, "text": "Hello", "file_paths": [file] }),
    )
    .expect_err("one part missing");
    assert_eq!(error.code, "send_unconfirmed");
    for words in [
      "Messages did not answer",
      "found 1 of 2",
      format!("confirmed {sent} of 2").as_str(),
      "may have been sent",
      "Check Messages before retrying",
    ] {
      assert!(error.message.contains(words), "{words}: {}", error.message);
    }
    for words in ["permission", "accepted"] {
      assert!(!error.message.contains(words), "{words}: {}", error.message);
    }
    assert_eq!(runner.calls(), 1);
  }
}

#[test]
fn approval_binds_group_participants_and_file_bytes_before_send() {
  use crate::approval::tests::with_review;
  for case in ["deny", "participants", "file", "send"] {
    let store = sample_store();
    let runner = fake(&store, Fake::Deliver);
    let file = home_file(&store, "report.txt", b"public");
    let args = json!({"chat_name":"Trip Crew", "text":"Review me", "file_paths":[file]});
    let result = with_review(
      "messages_send_message",
      &[],
      |preview| {
        assert_eq!(preview["recipient"]["chat_identifier"], super::fixture::GROUP);
        assert_eq!(preview["recipient"]["participants"].as_array().unwrap().len(), 3);
        assert_eq!(preview["files"][0]["bytes"], 6);
        assert_eq!(preview["text"], "Review me");
        assert!(!store.path.with_file_name("Attachments").join("abridge").exists());
        if case == "participants" {
          store
            .connection()
            .execute("INSERT INTO chat_handle_join (chat_id, handle_id) VALUES (2,3)", [])
            .unwrap();
        } else if case == "file" {
          std::fs::write(&file, b"secret").unwrap();
        }
        case != "deny"
      },
      |review| super::send::send_message(&store.path, &args, &Context::store_only(), Some(review)),
    );
    if case == "send" {
      assert_eq!(result.unwrap()["messages"][0]["status"], "delivered");
      assert_eq!(runner.request()["expected_handles"].as_array().unwrap().len(), 3);
      assert_eq!(runner.calls(), 1);
      assert_eq!(runner.request()["chat_guid"], super::fixture::GROUP);
      assert_eq!(
        std::fs::read(runner.request()["files"][0].as_str().unwrap()).unwrap(),
        b"public"
      );
    } else {
      assert_eq!(
        result.unwrap_err().code,
        if case == "deny" {
          "approval_denied"
        } else {
          "approval_target_changed"
        }
      );
      assert_eq!(runner.calls(), 0);
    }
  }
}

#[test]
fn staged_files_are_removed_only_for_definite_pre_dispatch_failures() {
  use crate::approval::tests::with_review;
  for (phase, sent, code) in [
    ("launch_failed", 0, "send_failed"),
    ("unknown", 0, "send_unconfirmed"),
    ("not_started", 0, "approval_target_changed"),
    ("dispatch_started", 0, "send_unconfirmed"),
    ("dispatch_started", 1, "send_unconfirmed"),
  ] {
    let store = sample_store();
    let original = home_file(&store, "report.txt", b"private");
    let args = json!({"chat_name":"Trip Crew", "text":"Review me", "file_paths":[original]});
    let _runner = set_runner_for_test(move |request| {
      assert_eq!(
        std::fs::read(request["files"][0].as_str().unwrap()).unwrap(),
        b"private"
      );
      match phase {
        "launch_failed" => return Err(MessagesError::new("send_failed", "osascript could not be started")),
        "unknown" => return super::osascript::parse_outcome(""),
        _ => {}
      }
      super::osascript::parse_outcome(&json!({"phase":phase, "sent":sent, "reason":"target_changed"}).to_string())
    });
    let result = with_review(
      "messages_send_message",
      &[],
      |_| true,
      |review| super::send::send_message(&store.path, &args, &Context::store_only(), Some(review)),
    );
    assert_eq!(result.unwrap_err().code, code);
    let root = store.path.with_file_name("Attachments").join("abridge");
    let mut copies = std::fs::read_dir(root).unwrap();
    if code == "send_unconfirmed" {
      let copy = copies.next().unwrap().unwrap().path().join("report.txt");
      assert_eq!(std::fs::read(copy).unwrap(), b"private");
    }
    assert!(copies.next().is_none());
    assert_eq!(std::fs::read(original).unwrap(), b"private");
  }
}
