//! `messages_send_message`: sends through the fixed JXA script and confirms in `chat.db`.
//!
//! Sends are serialized. Before the script runs, the store's newest message ROWID is the baseline; afterwards the
//! store is polled for the new outgoing rows of that chat (or recipient), one per part (the text, then each file).
//! All parts present is success, returned in the message shape. A part Messages marked with an error is
//! `send_failed`. Parts that never appear are `send_unconfirmed`: they may have been sent. Nothing is retried, and
//! every error says whether anything was sent. Files are copied into `~/Library/Messages/Attachments/abridge/` first,
//! where Messages can read them.

use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::Context;
use super::args;
use super::contacts::{Names, normalize_email, phone_digits, same_handle};
use super::error::MessagesError;
use super::osascript::{self, ScriptOutcome};
use super::query::{self, ChatSet, chat_by_guid, chat_not_found, resolve_chat};
use super::rows::{self, MessageRow};
use super::shape::{self, ChatInfo};
use super::store;

/// Longest text, in characters.
pub(crate) const MAX_TEXT_CHARS: usize = 20_000;
/// Most files in one send.
pub(crate) const MAX_FILES: usize = 10;
/// Largest file, the most iMessage carries.
pub(crate) const MAX_FILE_BYTES: u64 = 100 * 1024 * 1024;

const CONFIRM_BUDGET: Duration = Duration::from_secs(10);
/// How long a new row may stay unmarked before the send returns it with status `sending`.
const SETTLE_BUDGET: Duration = Duration::from_secs(3);
/// iMessage reports delivery: how long a `sent` iMessage row is watched for `delivered` (or a failure).
const DELIVERY_BUDGET: Duration = Duration::from_secs(8);
const CONFIRM_STEP: Duration = Duration::from_millis(100);

static SENDS: Mutex<()> = Mutex::new(());
static STAGE_COUNTER: AtomicU64 = AtomicU64::new(0);

enum Target {
  Chat(ChatInfo),
  To { handle: String, service: &'static str },
}

struct Request {
  target: Target,
  text: Option<String>,
  files: Vec<PathBuf>,
}

impl Request {
  fn parts(&self) -> usize {
    usize::from(self.text.is_some()) + self.files.len()
  }
}

pub(crate) fn send_message(path: &Path, arguments: &Value, ctx: &Context<'_>) -> Result<Value, MessagesError> {
  let chat_identifier = args::optional_string(arguments, "chat_identifier")?;
  let chat_name = args::optional_string(arguments, "chat_name")?;
  let to = args::optional_string(arguments, "to")?;
  let requested_service = service(arguments)?;
  let service = requested_service.unwrap_or("imessage");
  let text = text(arguments)?;
  let files = files(arguments)?;
  if text.is_none() && files.is_empty() {
    return Err(nothing_sent("pass text, file_paths, or both"));
  }
  let given = [chat_identifier.is_some(), chat_name.is_some(), to.is_some()]
    .into_iter()
    .filter(|given| *given)
    .count();
  if given != 1 {
    return Err(nothing_sent("pass exactly one of chat_identifier, chat_name, or to"));
  }
  let recipient = to.map(recipient).transpose()?;
  let names = ctx.names();
  let _guard = SENDS.lock().unwrap_or_else(|err| err.into_inner());
  let (target, baseline) = store::with_snapshot(path, |conn| {
    let target = match recipient {
      Some(handle) => Target::To { handle, service },
      None => {
        let set = resolve_chat(conn, arguments, &names, true)?.ok_or_else(chat_not_found)?;
        Target::Chat(pick_chat(set, requested_service, chat_name.is_some())?)
      }
    };
    let baseline: i64 = conn.query_row("SELECT COALESCE(MAX(ROWID), 0) FROM message", [], |row| row.get(0))?;
    Ok((target, baseline))
  })
  .map_err(before_send)?;
  let request = Request { target, text, files };
  let staged = stage_files(path, &request.files)?;
  let script_request = match &request.target {
    Target::Chat(chat) => json!({
      "chat_guid": chat.guid, "text": request.text, "files": staged, "service": Value::Null
    }),
    Target::To { handle, service } => json!({
      "to": handle, "service": service, "text": request.text, "files": staged
    }),
  };
  let parts = request.parts();
  match osascript::run(&script_request)? {
    ScriptOutcome::Accepted { .. } => confirm(path, &request, baseline, parts, &names).map_err(|not| not.error),
    ScriptOutcome::TimedOut => confirm(path, &request, baseline, parts, &names).map_err(|not| {
      // The permission-prompt explanation fits only a send that left no trace in the store.
      if not.rows_seen || not.error.code != "send_unconfirmed" {
        return not.error;
      }
      MessagesError::new(
        "send_unconfirmed",
        "Messages did not answer within 60 seconds and the message has not appeared in the Messages store. A \
         macOS permission prompt asking whether ABridge may control Messages may be waiting on the server Mac's screen: \
         answer it there (or allow ABridge under System Settings > Privacy & Security > Automation), then try \
         again. It may still have been sent; check with messages_list_messages before retrying",
      )
    }),
    ScriptOutcome::NotStarted { number: -1743, .. } => Err(osascript::automation_denied()),
    ScriptOutcome::NotStarted { no_account: true, .. } => Err(MessagesError::new(
      "service_unavailable",
      if service == "sms" {
        "Messages has no SMS account (turn on Text Message Forwarding on the iPhone); nothing was sent"
      } else {
        "Messages has no enabled iMessage account (sign in to iMessage in Messages); nothing was sent"
      },
    )),
    ScriptOutcome::NotStarted { number: -1728, .. } if matches!(request.target, Target::Chat(_)) => {
      Err(MessagesError::new(
        "chat_not_found",
        "Messages could not open this chat; nothing was sent. Pass to with the recipient instead",
      ))
    }
    ScriptOutcome::NotStarted { number, .. } => Err(MessagesError::new(
      "send_failed",
      format!("Messages refused the send (error {number}); nothing was sent"),
    )),
    ScriptOutcome::DispatchFailed { number, sent } => Err(MessagesError::new(
      "send_unconfirmed",
      format!(
        "Messages failed during the send (error {number}) after accepting {sent} of {parts} part(s); some or all \
         may have been sent. Check with messages_list_messages before retrying"
      ),
    )),
  }
}

/// `service`: `imessage` or `sms`; `None` when not given.
fn service(arguments: &Value) -> Result<Option<&'static str>, MessagesError> {
  match args::optional_string(arguments, "service")? {
    None => Ok(None),
    Some("imessage") => Ok(Some("imessage")),
    Some("sms") => Ok(Some("sms")),
    Some(_) => Err(nothing_sent("service must be imessage or sms")),
  }
}

/// The chat a send goes to: the most recently active of the named chats (one person's chats are newest first), on
/// `service` when given. With `chat_identifier`, `service` must be that chat's service.
fn pick_chat(set: ChatSet, service: Option<&str>, by_name: bool) -> Result<ChatInfo, MessagesError> {
  let word = |chat: &ChatInfo| chat.service.as_deref().map(shape::service_word).unwrap_or_default();
  let Some(wanted) = service else {
    return set.chats.into_iter().next().ok_or_else(chat_not_found);
  };
  let mut services: Vec<String> = set.chats.iter().map(word).filter(|word| !word.is_empty()).collect();
  services.sort_unstable();
  services.dedup();
  match set.chats.into_iter().find(|chat| word(chat) == wanted) {
    Some(chat) => Ok(chat),
    None if by_name => Err(MessagesError::new(
      "chat_service_mismatch",
      format!(
        "this person has no {wanted} chat; their chats use {}. Pass that service, or to with a handle to start a \
         {wanted} chat; nothing was sent",
        services.join(", ")
      ),
    )),
    None => Err(MessagesError::new(
      "chat_service_mismatch",
      format!(
        "this chat uses {}, not {wanted}; drop service, or pass to with a handle to start a {wanted} chat; nothing \
         was sent",
        services.join(", ")
      ),
    )),
  }
}

fn text(arguments: &Value) -> Result<Option<String>, MessagesError> {
  match arguments.get("text") {
    None | Some(Value::Null) => Ok(None),
    Some(Value::String(text)) if text.trim().is_empty() => Err(nothing_sent("text must not be blank")),
    Some(Value::String(text)) if text.chars().count() > MAX_TEXT_CHARS => Err(nothing_sent(format!(
      "text is longer than {MAX_TEXT_CHARS} characters; send it in parts"
    ))),
    Some(Value::String(text)) => Ok(Some(text.clone())),
    Some(_) => Err(nothing_sent("text must be a string")),
  }
}

fn files(arguments: &Value) -> Result<Vec<PathBuf>, MessagesError> {
  let items = match arguments.get("file_paths") {
    None | Some(Value::Null) => return Ok(Vec::new()),
    Some(Value::Array(items)) if !items.is_empty() => items,
    Some(_) => return Err(nothing_sent("file_paths must be a non-empty list of absolute paths")),
  };
  if items.len() > MAX_FILES {
    return Err(nothing_sent(format!("at most {MAX_FILES} files per send")));
  }
  items
    .iter()
    .map(|item| {
      let text = item
        .as_str()
        .filter(|text| !text.trim().is_empty())
        .ok_or_else(|| nothing_sent("file_paths entries must be absolute paths"))?;
      check_file(Path::new(text))
    })
    .collect()
}

fn check_file(path: &Path) -> Result<PathBuf, MessagesError> {
  let shown = path.display();
  if !path.is_absolute()
    || path
      .components()
      .any(|part| matches!(part, std::path::Component::ParentDir))
  {
    return Err(nothing_sent(format!("{shown} is not an absolute path without ..")));
  }
  let file = crate::private_dir::open_regular(path)
    .map_err(|_| nothing_sent(format!("{shown} is not a readable regular file on the server Mac")))?;
  let size = file
    .metadata()
    .map_err(|_| nothing_sent(format!("{shown} could not be read")))?
    .len();
  if size > MAX_FILE_BYTES {
    return Err(nothing_sent(format!(
      "{shown} is larger than {} MiB, the most Messages sends",
      MAX_FILE_BYTES / 1024 / 1024
    )));
  }
  if path
    .file_name()
    .and_then(|name| name.to_str())
    .and_then(crate::attachment::export::component)
    .is_none()
  {
    return Err(nothing_sent(format!("{shown} has no usable file name")));
  }
  Ok(path.to_path_buf())
}

/// A phone number (digits, with a leading + kept) or an email address, as Messages takes it.
fn recipient(to: &str) -> Result<String, MessagesError> {
  if let Some(email) = normalize_email(to) {
    return Ok(email);
  }
  let Some(digits) = phone_digits(to) else {
    return Err(nothing_sent("to must be a phone number or an email address"));
  };
  Ok(if to.trim().starts_with('+') {
    format!("+{digits}")
  } else {
    digits
  })
}

fn nothing_sent(message: impl Into<String>) -> MessagesError {
  MessagesError::invalid(format!("{}; nothing was sent", message.into()))
}

/// Copies each file into its own new folder under `<home>/Library/Messages/Attachments/abridge/`. The copies stay:
/// Messages reads them after the script returns. If any copy fails, nothing is sent and the folders made for this
/// call are removed.
pub(crate) fn stage_files(store_path: &Path, files: &[PathBuf]) -> Result<Vec<String>, MessagesError> {
  if files.is_empty() {
    return Ok(Vec::new());
  }
  let home = store::home_of(store_path).ok_or_else(staging_failed)?;
  let root = home.join("Library/Messages/Attachments/abridge");
  let mut made: Vec<PathBuf> = Vec::with_capacity(files.len());
  let mut staged = Vec::with_capacity(files.len());
  for file in files {
    match stage_one(&root, file, &mut made) {
      Ok(destination) => staged.push(destination),
      Err(error) => {
        for dir in &made {
          let _ = std::fs::remove_dir_all(dir);
        }
        return Err(error);
      }
    }
  }
  Ok(staged)
}

fn stage_one(root: &Path, file: &Path, made: &mut Vec<PathBuf>) -> Result<String, MessagesError> {
  let name = file.file_name().ok_or_else(staging_failed)?;
  let dir = root.join(unique_folder());
  std::fs::create_dir_all(&dir).map_err(|_| staging_failed())?;
  made.push(dir.clone());
  let destination = dir.join(name);
  std::fs::copy(file, &destination).map_err(|_| staging_failed())?;
  Ok(destination.to_string_lossy().into_owned())
}

/// An error before the script ran: nothing was sent. Errors that already say so pass through.
fn before_send(mut error: MessagesError) -> MessagesError {
  let store_or_chat = matches!(
    error.code,
    "full_disk_access_required"
      | "messages_store_not_found"
      | "messages_error"
      | "chat_not_found"
      | "chat_name_ambiguous"
      | "invalid_arguments"
  );
  if store_or_chat && !error.message.to_lowercase().contains("nothing was sent") {
    error.message = format!("{}; nothing was sent", error.message);
  }
  error
}

/// An error after Messages accepted the send: the outcome is unknown unless Messages marked a part as failed.
fn after_accept(error: MessagesError) -> MessagesError {
  if error.code == "send_failed" || error.code == "send_unconfirmed" {
    return error;
  }
  MessagesError::new(
    "send_unconfirmed",
    format!(
      "Messages accepted the send, but reading the Messages store to confirm it failed ({}: {}); it may have been \
       sent. Check with messages_list_messages before retrying",
      error.code, error.message
    ),
  )
}

fn unique_folder() -> String {
  let nanos = SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map(|elapsed| elapsed.as_nanos())
    .unwrap_or(0);
  let counter = STAGE_COUNTER.fetch_add(1, Ordering::Relaxed);
  format!("{nanos:x}-{:x}-{counter}", std::process::id())
}

fn staging_failed() -> MessagesError {
  MessagesError::new(
    "send_failed",
    "could not copy the files where Messages can read them; nothing was sent",
  )
}

/// One confirmation read.
enum Poll {
  /// Not every part has a row yet.
  Waiting,
  /// Every part has a row; Messages may still mark them. The shaped rows as they stand.
  Settling(Result<Value, MessagesError>),
  /// Done: the shaped rows, or `send_failed` for a part Messages marked failed.
  Done(Result<Value, MessagesError>),
}

/// A confirmation that did not succeed, and whether any new row had been seen (after a script timeout, only an
/// unseen send may be waiting on a permission prompt).
struct NotConfirmed {
  error: MessagesError,
  rows_seen: bool,
}

/// Polls for the request's new outgoing rows after `baseline`, then waits up to the settle budget for Messages to
/// mark them sent, delivered, or failed. Every phase ends at its deadline, whatever the reads do: rows never seen
/// are `send_unconfirmed`; rows seen return as the last good read showed them. A part marked failed in any good
/// read is `send_failed` at once.
fn confirm(path: &Path, request: &Request, baseline: i64, parts: usize, names: &Names) -> Result<Value, NotConfirmed> {
  let deadline = Instant::now() + confirm_budget();
  let mut settle_deadline: Option<Instant> = None;
  let mut last_good: Option<Value> = None;
  let mut found = 0;
  loop {
    let outcome = store::with_snapshot(path, |conn| {
      let rowids = new_rows(conn, &request.target, baseline)?;
      let present = rowids.len().min(parts);
      found = found.max(present);
      let rows = rows::messages_by_rowid(conn, &rowids[..present])?;
      if rows.iter().any(|row| row.error != 0) {
        return Ok(Poll::Done(finish(conn, path, rows, names)));
      }
      if present < parts {
        return Ok(Poll::Waiting);
      }
      // SMS and RCS stop at `sent`; iMessage keeps waiting for `delivered` or a failure.
      let imessage = rows.iter().any(|row| {
        row
          .service
          .as_deref()
          .is_some_and(|service| service.eq_ignore_ascii_case("iMessage"))
      });
      let unresolved = rows.iter().any(|row| {
        let status = shape::status(row);
        status == "sending" || (imessage && status == "sent")
      });
      let settle = *settle_deadline.get_or_insert_with(|| Instant::now() + settle_budget(imessage));
      let shaped = finish(conn, path, rows, names);
      if unresolved && Instant::now() < settle {
        Ok(Poll::Settling(shaped))
      } else {
        Ok(Poll::Done(shaped))
      }
    });
    let rows_seen = found > 0 || settle_deadline.is_some();
    let fail = |error: MessagesError| NotConfirmed {
      error: after_accept(error),
      rows_seen,
    };
    match outcome {
      Ok(Poll::Done(result)) => return result.map_err(fail),
      Ok(Poll::Settling(Ok(shaped))) => last_good = Some(shaped),
      Ok(Poll::Settling(Err(_)) | Poll::Waiting) => {}
      Err(error) if error.code == "messages_error" => {}
      Err(error) => return Err(fail(error)),
    }
    match settle_deadline {
      Some(settle) if Instant::now() >= settle => {
        return last_good.ok_or_else(|| NotConfirmed {
          error: MessagesError::new(
            "send_unconfirmed",
            "the sent message appeared in the Messages store but could not be read back; it was most likely sent. \
             Check with messages_list_messages before retrying",
          ),
          rows_seen: true,
        });
      }
      None if Instant::now() >= deadline => {
        return Err(NotConfirmed {
          error: MessagesError::new(
            "send_unconfirmed",
            format!(
              "Messages accepted the send, but only {found} of {parts} part(s) appeared in the Messages store \
               within {} seconds; the rest may have been sent. Check with messages_list_messages before retrying",
              CONFIRM_BUDGET.as_secs()
            ),
          ),
          rows_seen,
        });
      }
      _ => {}
    }
    thread::sleep(CONFIRM_STEP);
  }
}

fn finish(conn: &Connection, path: &Path, rows: Vec<MessageRow>, names: &Names) -> Result<Value, MessagesError> {
  let failed: Vec<&MessageRow> = rows.iter().filter(|row| row.error != 0).collect();
  if let Some(first) = failed.first() {
    let delivered = rows.len() - failed.len();
    return Err(MessagesError::new(
      "send_failed",
      format!(
        "Messages marked {} of {} part(s) as not delivered (error {}); {delivered} part(s) were sent. Resend only the \
         failed part(s), after checking with messages_list_messages",
        failed.len(),
        rows.len(),
        first.error
      ),
    ));
  }
  let chat_guid: Option<String> = match rows.first() {
    Some(row) => conn
      .query_row(
        "SELECT c.guid FROM chat c JOIN chat_message_join j ON j.chat_id = c.ROWID WHERE j.message_id = ?1 \
         ORDER BY c.ROWID LIMIT 1",
        params![row.rowid],
        |found| found.get(0),
      )
      .ok(),
    None => None,
  };
  let mut object = serde_json::Map::new();
  if let Some(guid) = chat_guid
    && let Ok(chat) = chat_by_guid(conn, &guid)
  {
    object.insert("chat".into(), shape::chat_header(&chat, names));
  }
  let messages = query::shaped_messages(conn, path, &rows, names)?;
  object.insert(
    "messages".into(),
    Value::Array(messages.into_iter().map(Value::Object).collect()),
  );
  if let Some(note) = names.note() {
    object.insert("names_note".into(), note.into());
  }
  Ok(Value::Object(object))
}

/// Outgoing message rows newer than `baseline` for the target, oldest first.
fn new_rows(conn: &Connection, target: &Target, baseline: i64) -> Result<Vec<i64>, MessagesError> {
  const OUTGOING: &str = "m.ROWID > ?1 AND m.is_from_me = 1 AND COALESCE(m.associated_message_type, 0) = 0 \
    AND m.item_type = 0";
  match target {
    Target::Chat(chat) => {
      let sql = format!(
        "SELECT m.ROWID FROM message m JOIN chat_message_join j ON j.message_id = m.ROWID \
         WHERE j.chat_id = ?2 AND {OUTGOING} ORDER BY m.ROWID"
      );
      let mut stmt = conn.prepare(&sql)?;
      let rowids = stmt
        .query_map(params![baseline, chat.rowid], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<i64>>>()?;
      Ok(rowids)
    }
    Target::To { handle, .. } => {
      let sql = format!(
        "SELECT m.ROWID, h.id, (SELECT group_concat(ph.id, char(31)) FROM chat_message_join j \
           JOIN chat_handle_join chj ON chj.chat_id = j.chat_id JOIN handle ph ON ph.ROWID = chj.handle_id \
           WHERE j.message_id = m.ROWID) \
         FROM message m LEFT JOIN handle h ON h.ROWID = m.handle_id WHERE {OUTGOING} ORDER BY m.ROWID"
      );
      let mut stmt = conn.prepare(&sql)?;
      let mut found = Vec::new();
      let mut query = stmt.query(params![baseline])?;
      while let Some(row) = query.next()? {
        let sender: Option<String> = row.get(1)?;
        let participants: Option<String> = row.get(2)?;
        let direct_to_handle = match participants.as_deref() {
          Some(list) => {
            let handles: Vec<&str> = list.split('\u{1f}').collect();
            handles.len() == 1 && same_handle(handles[0], handle)
          }
          None => false,
        };
        if direct_to_handle || sender.as_deref().is_some_and(|sender| same_handle(sender, handle)) {
          found.push(row.get(0)?);
        }
      }
      Ok(found)
    }
  }
}

fn confirm_budget() -> Duration {
  #[cfg(test)]
  if let Some(budget) = TEST_BUDGET.with(std::cell::Cell::get) {
    return budget;
  }
  CONFIRM_BUDGET
}

fn settle_budget(imessage: bool) -> Duration {
  #[cfg(test)]
  if let Some(budget) = TEST_BUDGET.with(std::cell::Cell::get) {
    return budget;
  }
  if imessage { DELIVERY_BUDGET } else { SETTLE_BUDGET }
}

#[cfg(test)]
thread_local! {
  static TEST_BUDGET: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
}

/// Shortens the confirmation and settle waits on this thread until dropped.
#[cfg(test)]
pub(crate) struct BudgetGuard;

#[cfg(test)]
impl Drop for BudgetGuard {
  fn drop(&mut self) {
    TEST_BUDGET.with(|cell| cell.set(None));
  }
}

#[cfg(test)]
pub(crate) fn set_test_budget(budget: Duration) -> BudgetGuard {
  TEST_BUDGET.with(|cell| cell.set(Some(budget)));
  BudgetGuard
}
