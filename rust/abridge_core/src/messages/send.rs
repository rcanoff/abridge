//! `messages_send_message`: sends through the fixed JXA script and confirms in `chat.db`.
//!
//! Sends are serialized. Before the script runs, the store's newest message ROWID is the baseline; afterwards the
//! store is polled for the new outgoing rows of that chat (or recipient), one per part (the text, then each file).
//! All parts present is success, returned in the message shape. A part Messages marked with an error is
//! `send_failed`. Parts that never appear are `send_unconfirmed`: they may have been sent. Nothing is retried, and
//! every error says whether anything was sent. Files are copied into `~/Library/Messages/Attachments/abridge/` first,
//! where Messages can read them.
//!
//! An agent limited to selected chats (`Context::chat_ids`) sends only to one existing chat in that selection, never
//! to a bare recipient. Every store read is scoped, and the script compares the live chat, service, and participants
//! before each part.

use crate::approval::{Refusal, Review};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::fs::File;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::Context;
use super::args;
use super::contacts::{Names, normalize_email, phone_digits};
use super::error::MessagesError;
use super::osascript::{self, ScriptOutcome};
use super::query::{self, ChatSet, chat_by_guid, chat_not_found, resolve_chat};
use super::rows::{self, MessageRow};
use super::scope;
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
  files: Vec<String>,
}

impl Request {
  fn parts(&self) -> usize {
    usize::from(self.text.is_some()) + self.files.len()
  }
}

fn describe(target: &Target, names: &Names) -> Result<Value, MessagesError> {
  match target {
    Target::To { handle, service } => Ok(json!({"handle":handle,"service":service})),
    Target::Chat(chat) if !chat.participants.is_empty() => Ok(shape::chat_header(chat, names)),
    Target::Chat(_) => Err(Refusal::Changed.into()),
  }
}

pub(super) fn send_message(
  path: &Path,
  arguments: &Value,
  ctx: &Context<'_>,
  review: Option<Review<'_>>,
) -> Result<Value, MessagesError> {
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
  let resolve = |recipient: Option<String>, mut names: Names| {
    store::with_scoped_snapshot(path, ctx.chat_ids, |conn| {
      names.bind_handles(conn, arguments)?;
      let target = match recipient {
        _ if ctx.chat_ids.is_some() => Target::Chat(selected_chat(conn, arguments, &names, requested_service)?),
        Some(handle) => {
          if names.ambiguous_local(&handle) {
            // Use the same candidate response as a lookup by number, before staging or dispatch.
            query::chats_by_name(conn, &handle, &names)?;
          }
          Target::To { handle, service }
        }
        None => {
          let set = resolve_chat(conn, arguments, &names, true)?.ok_or_else(chat_not_found)?;
          Target::Chat(pick_chat(set, requested_service, chat_name.is_some())?)
        }
      };
      // Only this high-water mark is store-wide: a hidden row can later become visible without being new.
      let baseline: i64 = conn.query_row("SELECT COALESCE(MAX(ROWID), 0) FROM main.message", [], |row| row.get(0))?;
      Ok((target, baseline, names))
    })
    .map_err(before_send)
  };
  let approved = if let Some(review) = review {
    let (target, _, names) = resolve(recipient.clone(), ctx.names())?;
    let destination = describe(&target, &names)?;
    let identities = files
      .iter()
      .map(|file| fingerprint(file, std::io::sink()))
      .collect::<Result<Vec<_>, _>>()?;
    let attachments: Vec<_> = files
      .iter()
      .zip(&identities)
      .map(|(file, identity)| {
        json!({
          "path":file, "bytes":identity.bytes, "resolved_path":identity.path,
        })
      })
      .collect();
    review.present(json!({"recipient":destination,"text":text,"files":attachments}))?;
    Some((destination, identities))
  } else {
    None
  };
  let names = ctx.names();
  let _guard = SENDS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
  let execution = review.map(Review::execution).transpose()?;
  let (target, baseline, names) = resolve(recipient, names).map_err(|error| {
    if approved.is_some() {
      Refusal::Changed.into()
    } else {
      error
    }
  })?;
  if let Some((destination, _)) = &approved
    && describe(&target, &names)? != *destination
  {
    return Err(Refusal::Changed.into());
  }
  let request = Request {
    target,
    text,
    files: stage_files(
      path,
      &files,
      execution
        .as_ref()
        .zip(approved.as_ref().map(|(_, files)| files.as_slice())),
    )?,
  };
  let mut script_request = match &request.target {
    Target::Chat(chat) => json!({
      "chat_guid": chat.guid, "text": request.text, "files": request.files, "service": Value::Null
    }),
    Target::To { handle, service } => json!({
      "to": handle, "service": service, "text": request.text, "files": request.files
    }),
  };
  if review.is_some() || ctx.chat_ids.is_some() {
    script_request["expected_handles"] = match &request.target {
      Target::Chat(chat) => json!(chat.participants),
      Target::To { handle, .. } => json!([handle]),
    };
  }
  if ctx.chat_ids.is_some()
    && let Target::Chat(chat) = &request.target
  {
    script_request["expected_service"] = json!(known_service(chat));
  }
  let parts = request.parts();
  let outcome = verify_target(path, ctx, &request.target, review.is_some()).and_then(|group| {
    let result = osascript::run(&script_request);
    if matches!(result, Ok(ScriptOutcome::ParticipantsChanged { .. }))
      && let Some(marker) = group
    {
      scope::retire_live(path, marker);
    }
    result
  });
  // Only a definitive refusal before dispatch can release these copies. Messages may still be reading
  // them after a timeout, a partial send, or any other uncertain outcome.
  if osascript::refused_before_dispatch(&outcome) {
    for file in &request.files {
      let _ = std::fs::remove_file(file);
      if let Some(dir) = Path::new(file).parent() {
        let _ = std::fs::remove_dir(dir);
      }
    }
  }
  match outcome? {
    ScriptOutcome::Accepted { .. } => {
      confirm(path, ctx, &request, baseline, &names, false).map_err(|not| not.error)
    }
    ScriptOutcome::TimedOut => confirm(path, ctx, &request, baseline, &names, true).map_err(|not| {
      if matches!(not.read, ConfirmationRead::Seen) || not.error.code != "send_unconfirmed" {
        return not.error;
      }
      if matches!(not.read, ConfirmationRead::Unavailable) {
        return MessagesError::new(
          "send_unconfirmed",
          format!(
            "Messages did not answer within 60 seconds. Of the requested parts, ABridge confirmed 0 of {parts}. \
             The message may have been sent. Check Messages before retrying"
          ),
        );
      }
      // The chat may have left the selection, or a copied file could not be verified in time.
      if ctx.chat_ids.is_some() || !request.files.is_empty() {
        return not.error;
      }
      MessagesError::new(
        "send_unconfirmed",
        "Messages did not answer within 60 seconds and the message has not appeared in the Messages store. A \
         macOS permission prompt asking whether ABridge may control Messages may be waiting on the server Mac's screen: \
         answer it there (or allow ABridge under System Settings > Privacy & Security > Automation). \
         It may still have been sent; check with messages_list_messages before retrying",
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
    ScriptOutcome::NotStarted { number: -1728, .. } if ctx.chat_ids.is_some() => Err(Refusal::Changed.into()),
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
    ScriptOutcome::ParticipantsChanged { started: false, .. } => Err(Refusal::Changed.into()),
    ScriptOutcome::ParticipantsChanged { started: true, sent } => Err(MessagesError::new(
      "send_unconfirmed",
      format!("Messages stopped after accepting {sent} of {parts} part(s) because the target changed. Check Messages before retrying"),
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

/// The one selected chat a call names. `conn` shows only the selection, so a chat outside it is simply not found. A
/// phone number or address must be the whole handle, and several matches are refused instead of taking the newest. Text
/// that looks like a handle but is not a full one is never taken as a group's or a contact's name.
fn selected_chat(
  conn: &Connection,
  arguments: &Value,
  names: &Names,
  service: Option<&str>,
) -> Result<ChatInfo, MessagesError> {
  let to = args::optional_string(arguments, "to")?;
  let name = args::optional_string(arguments, "chat_name")?;
  let service = service.or(to.map(|_| "imessage"));
  let not_found = || {
    MessagesError::new(
      "chat_not_found",
      "no chat this agent can use matches this recipient and service. Pass a full number with country code, or a \
       chat_identifier from messages_list_chats; nothing was sent",
    )
  };
  let eligible = |chat: &ChatInfo| {
    !chat.participants.is_empty() && known_service(chat).is_some_and(|live| service.is_none_or(|wanted| live == wanted))
  };
  let direct = |handle: &str| -> Result<_, MessagesError> {
    let mut chats = direct_chats(conn, handle)?;
    chats.retain(eligible);
    Ok(chats)
  };
  let mut chats = match (to, name) {
    (Some(to), _) => direct(&recipient(to)?)?,
    (None, Some(name)) => match recipient(name) {
      Ok(handle) => direct(&handle)?,
      Err(_) if looks_like_handle(name) => return Err(not_found()),
      Err(_) => query::selected_chats_by_name(conn, name, names, eligible)?.chats,
    },
    (None, None) => {
      return resolve_chat(conn, arguments, names, true)?
        .and_then(|mut set| set.chats.pop())
        .filter(eligible)
        .ok_or_else(not_found);
    }
  };
  if chats.len() > 1 {
    let candidates = chats.iter().map(|chat| shape::chat_header(chat, names)).collect();
    return Err(
      MessagesError::new(
        "chat_name_ambiguous",
        "this matches more than one chat; pass the chat_identifier of one candidate; nothing was sent",
      )
      .with_candidates(Value::Array(candidates)),
    );
  }
  chats.pop().ok_or_else(not_found)
}

/// Whether a name `recipient` does not accept still reads as an address or a phone number: a leading `+`, digits
/// without letters, a full number before other text, or a number with an extension. `2026-2027 Ski Trip` does not.
fn looks_like_handle(text: &str) -> bool {
  let text = text.trim();
  if text.starts_with('+') || text.contains('@') {
    return true;
  }
  let (number, rest) = text.split_at(text.find(char::is_alphabetic).unwrap_or(text.len()));
  let (word, tail) = rest.split_at(rest.find(|c: char| !c.is_alphabetic()).unwrap_or(rest.len()));
  let extension = matches!(word.to_lowercase().as_str(), "x" | "ext" | "extn" | "extension");
  match number.chars().filter(|c| c.is_numeric()).count() {
    0 => false,
    1..=6 => rest.is_empty() || (extension && !tail.contains(char::is_alphabetic)),
    7..=9 => rest.is_empty() || extension,
    _ => true,
  }
}

/// The chat's service, when a send limited to selected chats supports it.
fn known_service(chat: &ChatInfo) -> Option<String> {
  chat.service.as_deref().and_then(selected_service)
}

/// The normalized service, when it is one Messages scripting can report for a live chat.
pub(super) fn selected_service(value: &str) -> Option<String> {
  Some(shape::service_word(value)).filter(|word| matches!(word.as_str(), "imessage" | "sms" | "rcs"))
}

/// Direct chats whose only participant is exactly `handle`, in the form `recipient` returns.
fn direct_chats(conn: &Connection, handle: &str) -> Result<Vec<ChatInfo>, MessagesError> {
  let mut stmt = conn.prepare(
    "SELECT DISTINCT c.guid, h.id FROM chat c JOIN chat_handle_join chj ON chj.chat_id = c.ROWID \
     JOIN handle h ON h.ROWID = chj.handle_id WHERE c.style = 45",
  )?;
  let mut rows = stmt.query([])?;
  let mut chats = Vec::new();
  while let Some(row) = rows.next()? {
    let participant: String = row.get(1)?;
    if recipient(&participant).is_ok_and(|found| found == handle) {
      let chat = chat_by_guid(conn, &row.get::<_, String>(0)?)?;
      if chat.participants.len() == 1 {
        chats.push(chat);
      }
    }
  }
  Ok(chats)
}

/// Copying files and waiting for approval take time: a selected chat must still be the same one just before the script.
fn verify_target(
  path: &Path,
  ctx: &Context<'_>,
  target: &Target,
  reviewed: bool,
) -> Result<Option<String>, MessagesError> {
  let Target::Chat(expected) = target else {
    return Ok(None);
  };
  if (reviewed || ctx.chat_ids.is_some()) && expected.kind() == "group" {
    let group = scope::group_before_dispatch(path, expected, ctx.chat_ids).map_err(|_| Refusal::Changed)?;
    if ctx.chat_ids.is_some() && group.is_none() {
      return Err(Refusal::Changed.into());
    }
    return Ok(group);
  }
  if ctx.chat_ids.is_none() {
    return Ok(None);
  }
  let current = store::with_scoped_snapshot(path, ctx.chat_ids, |conn| chat_by_guid(conn, &expected.guid))
    .map_err(|_| Refusal::Changed)?;
  if current.rowid == expected.rowid
    && current.style == expected.style
    && current.service == expected.service
    && current.participants == expected.participants
  {
    Ok(None)
  } else {
    Err(Refusal::Changed.into())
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
  let (file, _) = open_source(path)?;
  let size = file.metadata().map_err(|_| refused_file())?.len();
  if size > MAX_FILE_BYTES {
    return Err(too_large(path));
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

fn too_large(path: &Path) -> MessagesError {
  nothing_sent(format!(
    "{} is larger than {} MiB, the most Messages sends",
    path.display(),
    MAX_FILE_BYTES / 1024 / 1024
  ))
}

/// Opens a file to send, with its resolved path. Refuses the private stores of Apple apps, also through a symlink or
/// a hard link, and a path that changed while it was opened. A missing or unreadable file gives the same error, so it
/// does not say what exists.
fn open_source(path: &Path) -> Result<(File, PathBuf), MessagesError> {
  if crate::private_dir::is_apple_store_file(path) {
    return Err(refused_file());
  }
  let file = crate::private_dir::open_regular(path).map_err(|_| refused_file())?;
  let resolved = path.canonicalize().map_err(|_| refused_file())?;
  let opened = file.metadata().map_err(|_| refused_file())?;
  let named = resolved.symlink_metadata().map_err(|_| refused_file())?;
  if crate::private_dir::is_apple_store_file(&resolved)
    || (opened.dev(), opened.ino()) != (named.dev(), named.ino())
    || opened.nlink() != 1
  {
    return Err(refused_file());
  }
  Ok((file, resolved))
}

fn refused_file() -> MessagesError {
  nothing_sent("file_paths has a file that cannot be sent")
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

#[derive(PartialEq)]
pub(super) struct FileIdentity {
  path: PathBuf,
  bytes: u64,
  digest: [u8; 32],
}

// Hash exactly the bytes copied. Reopening by path after comparison would allow a substitution.
fn fingerprint(source: &Path, mut output: impl std::io::Write) -> Result<FileIdentity, MessagesError> {
  let (mut input, path) = open_source(source).map_err(|_| Refusal::Changed)?;
  if path.to_str().is_none() {
    return Err(Refusal::Changed.into());
  }
  let mut hash = Sha256::new();
  let mut bytes = 0;
  let mut buffer = [0; 32 * 1024];
  loop {
    let len = input.read(&mut buffer).map_err(|_| Refusal::Changed)?;
    if len == 0 {
      break;
    }
    bytes += len as u64;
    if bytes > MAX_FILE_BYTES {
      return Err(Refusal::Changed.into());
    }
    hash.update(&buffer[..len]);
    output.write_all(&buffer[..len]).map_err(|_| staging_failed())?;
  }
  Ok(FileIdentity {
    path,
    bytes,
    digest: hash.finalize().into(),
  })
}

/// Copies each file into its own new folder under `<home>/Library/Messages/Attachments/abridge/`. The copies stay:
/// Messages reads them after the script returns. If any copy fails, nothing is sent and the folders made for this
/// call are removed.
pub(super) fn stage_files(
  store_path: &Path,
  files: &[PathBuf],
  approved: Option<(&crate::approval::Execution, &[FileIdentity])>,
) -> Result<Vec<String>, MessagesError> {
  if files.is_empty() {
    if let Some((review, _)) = approved {
      review.start()?;
    }
    return Ok(Vec::new());
  }
  let home = store::home_of(store_path).ok_or_else(staging_failed)?;
  let root = home.join("Library/Messages/Attachments/abridge");
  let mut made: Vec<PathBuf> = Vec::with_capacity(files.len());
  let result = (|| {
    let mut staged = Vec::with_capacity(files.len());
    for (index, file) in files.iter().enumerate() {
      let expected = approved.map(|(_, files)| &files[index]);
      staged.push(stage_one(&root, file, &mut made, expected)?);
    }
    if let Some((review, _)) = approved {
      review.start()?;
    }
    Ok(staged)
  })();
  if result.is_err() {
    for dir in made {
      let _ = std::fs::remove_dir_all(dir);
    }
  }
  result
}

fn stage_one(
  root: &Path,
  file: &Path,
  made: &mut Vec<PathBuf>,
  expected: Option<&FileIdentity>,
) -> Result<String, MessagesError> {
  let name = file.file_name().ok_or_else(staging_failed)?;
  let dir = root.join(unique_folder());
  std::fs::create_dir_all(&dir).map_err(|_| staging_failed())?;
  made.push(dir.clone());
  let destination = dir.join(name);
  let mut output = std::fs::OpenOptions::new()
    .write(true)
    .create_new(true)
    .mode(0o600)
    .open(&destination)
    .map_err(|_| staging_failed())?;
  if let Some(expected) = expected {
    if fingerprint(file, output)? != *expected {
      return Err(Refusal::Changed.into());
    }
  } else {
    // Copy from the checked handle: reopening by path would allow a substitution.
    let (input, _) = open_source(file).map_err(|_| staging_failed())?;
    // The file may have grown since `check_file`, and may still grow during the copy.
    if input.metadata().map_err(|_| staging_failed())?.len() > MAX_FILE_BYTES {
      return Err(too_large(file));
    }
    let copied = std::io::copy(&mut input.take(MAX_FILE_BYTES + 1), &mut output).map_err(|_| staging_failed())?;
    if copied > MAX_FILE_BYTES {
      return Err(too_large(file));
    }
  }
  destination.into_os_string().into_string().map_err(|_| staging_failed())
}

/// An error before the script ran: nothing was sent. Errors that already say so pass through.
fn before_send(mut error: MessagesError) -> MessagesError {
  let store_or_chat = matches!(
    error.code,
    "folder_access_required"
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

/// An error after the script ran: the outcome is unknown unless Messages marked a part as failed. `answer` says
/// whether Messages accepted the send or the script timed out.
fn after_dispatch(error: MessagesError, answer: &str) -> MessagesError {
  if error.code == "send_failed" || error.code == "send_unconfirmed" {
    return error;
  }
  MessagesError::new(
    "send_unconfirmed",
    format!(
      "{answer}, but ABridge could not read the Messages store to confirm it ({}: {}); it may have been sent. Check \
       with messages_list_messages before retrying",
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
    "could not copy the files; check Messages attachments access on the server Mac; nothing was sent",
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

/// An unreadable store is not evidence that an outgoing message never appeared.
#[derive(Clone, Copy)]
enum ConfirmationRead {
  Seen,
  Absent,
  Unavailable,
}

struct NotConfirmed {
  error: MessagesError,
  read: ConfirmationRead,
}

/// Polls for the request's new outgoing rows after `baseline`, then waits up to the settle budget for Messages to
/// mark them sent, delivered, or failed. Every phase ends at its deadline, whatever the reads do: rows never seen
/// are `send_unconfirmed`; rows seen return as the last good read showed them. A part marked failed in any good
/// read is `send_failed` at once. A file comparison that the deadline cuts off, or whose files change meanwhile, proves
/// nothing: it confirms no new row and does not reject one already matched. After `timed_out`, no error claims that
/// Messages accepted the send.
fn confirm(
  path: &Path,
  ctx: &Context<'_>,
  request: &Request,
  baseline: i64,
  names: &Names,
  timed_out: bool,
) -> Result<Value, NotConfirmed> {
  let parts = request.parts();
  let answer = if timed_out {
    "Messages did not answer within 60 seconds"
  } else {
    "Messages accepted the send"
  };
  // The response checks attachment files only for an agent that may read them.
  let attachment_store = ctx.read_attachments.then_some(path);
  let budget = confirm_budget();
  let deadline = Instant::now() + budget;
  let mut settle_deadline: Option<Instant> = None;
  let mut last_good: Option<Value> = None;
  // A row that appeared may still be pending, so rows seen and parts marked sent are counted apart.
  let (mut found, mut sent) = (0, 0);
  let mut matched = Vec::new();
  let mut verified = Vec::new();
  loop {
    let file_deadline = settle_deadline.unwrap_or(deadline);
    // A zero wait requests one immediate snapshot without polling. A timed poll includes all its store work.
    let read_until = (!budget.is_zero()).then_some(file_deadline);
    let outcome = store::with_snapshot_until(path, ctx.chat_ids, read_until, |conn| {
      let pinned = matched.len() == parts;
      let mut inconclusive = Vec::new();
      let file_offset =
        |rowid: i64, slots: &[Option<i64>], next_copy: Option<usize>, filename: &str, transfer: Option<&str>| {
          // The staging path is unique to one part, so it is proof without touching a file, in any order. An earlier
          // part that is missing or cannot be verified must not hide it.
          let recorded = recorded_path(path, filename)?;
          if let Some(exact) = request.files.iter().position(|file| Path::new(file) == recorded) {
            return slots[exact].is_none().then_some(exact);
          }
          if !ctx.read_attachments {
            return None;
          }
          let next = next_copy?;
          let staged = Path::new(request.files.get(next)?);
          let matched = match file_matches(path, staged, filename, transfer, file_deadline, &mut verified) {
            FileMatch::Same => true,
            FileMatch::Different => false,
            // A pinned row keeps its slot for the next poll, but this read cannot establish its delivery or failure.
            FileMatch::Inconclusive if pinned => {
              inconclusive.push(rowid);
              true
            }
            FileMatch::Inconclusive => false,
          };
          matched.then_some(next)
        };
      // Recheck the parts in this same snapshot, without replacing a pinned row with a later send.
      let current = new_rows(conn, file_offset, request, baseline, names, &matched)?;
      let changed = pinned && current != matched;
      // Never replace a complete pin with a partial one, even if reading the survivors fails and we retry.
      let candidates = if changed {
        last_good = None;
        &current
      } else {
        matched = current;
        &matched
      };
      found = found.max(candidates.len());
      let mut rows = rows::page_messages(conn, candidates, ctx)?;
      if !inconclusive.is_empty() {
        rows.retain(|row| !inconclusive.contains(&row.rowid));
      }
      sent = sent.max(sent_parts(&rows));
      if let Some(mut error) = failed_parts(&rows, parts) {
        if timed_out {
          error.message = format!("{answer}. {}", error.message);
        }
        return Ok(Poll::Done(Err(error)));
      }
      if changed {
        return Ok(Poll::Done(Err(MessagesError::new(
          "send_unconfirmed",
          "the outgoing message changed during confirmation; it may have been sent. Check with messages_list_messages before retrying",
        ))));
      }
      if rows.len() < parts {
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
      let shaped = finish(conn, attachment_store, rows, names);
      let now = Instant::now();
      if read_until.is_some_and(|end| now >= end) {
        return Ok(Poll::Waiting);
      }
      let settle = *settle_deadline.get_or_insert_with(|| now + settle_budget(imessage));
      if unresolved && now < settle {
        Ok(Poll::Settling(shaped))
      } else {
        Ok(Poll::Done(shaped))
      }
    });
    let read = if found > 0 || settle_deadline.is_some() {
      ConfirmationRead::Seen
    } else if outcome.is_ok() {
      ConfirmationRead::Absent
    } else {
      ConfirmationRead::Unavailable
    };
    let fail = |error: MessagesError| NotConfirmed {
      error: after_dispatch(error, answer),
      read,
    };
    #[cfg(test)]
    if matches!(&outcome, Ok(Poll::Waiting) | Err(_))
      && let Some(run) = super::send_tests::RUN_ON_INCOMPLETE.take()
    {
      run(path);
    }
    match outcome {
      Ok(Poll::Done(result)) => return result.map_err(fail),
      Ok(Poll::Settling(Ok(shaped))) => {
        last_good = Some(shaped);
        #[cfg(test)]
        super::send_tests::after_pending_read(path);
      }
      Ok(Poll::Waiting | Poll::Settling(Err(_))) => {}
      Err(error) if error.code == "messages_error" => {}
      Err(error) => return Err(fail(error)),
    }
    thread::sleep(
      CONFIRM_STEP.min(
        settle_deadline
          .unwrap_or(deadline)
          .saturating_duration_since(Instant::now()),
      ),
    );
    match settle_deadline {
      Some(settle) if Instant::now() >= settle => {
        return last_good.ok_or_else(|| NotConfirmed {
          error: MessagesError::new(
            "send_unconfirmed",
            "the sent message appeared in the Messages store but could not be read back; it was most likely sent. \
             Check with messages_list_messages before retrying",
          ),
          read: ConfirmationRead::Seen,
        });
      }
      None if Instant::now() >= deadline => {
        return Err(NotConfirmed {
          error: MessagesError::new(
            "send_unconfirmed",
            format!(
              "{answer}. In {} seconds, ABridge found {found} of {parts} requested parts in the Messages store and \
               confirmed {sent} of {parts} as sent. The rest may have been sent. Check Messages before retrying",
              CONFIRM_BUDGET.as_secs()
            ),
          ),
          read,
        });
      }
      _ => {}
    }
  }
}

/// Parts Messages marked sent, delivered, or read; a pending row is not one.
fn sent_parts(rows: &[MessageRow]) -> usize {
  rows
    .iter()
    .filter(|row| matches!(shape::status(row), "sent" | "delivered" | "read"))
    .count()
}

/// An exact failure does not settle a missing, pending or unverifiable part of the same request.
fn failed_parts(rows: &[MessageRow], parts: usize) -> Option<MessagesError> {
  let mut failures = rows.iter().filter(|row| row.error != 0);
  let first = failures.next()?;
  let failed = 1 + failures.count();
  let sent = sent_parts(rows);
  let unknown = parts - sent - failed;
  Some(MessagesError::new(
    "send_failed",
    format!(
      "Messages marked {failed} of {parts} as not delivered (error {}). Confirmed sent: {sent}. Unconfirmed: {unknown}. \
       Check Messages before retrying. Resend only failed parts.",
      first.error
    ),
  ))
}

fn finish(
  conn: &Connection,
  attachment_store: Option<&Path>,
  rows: Vec<MessageRow>,
  names: &Names,
) -> Result<Value, MessagesError> {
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
  let messages = query::shaped_messages(conn, attachment_store, &rows, names)?;
  object.insert(
    "messages".into(),
    Value::Array(messages.into_iter().map(Value::Object).collect()),
  );
  if let Some(note) = names.note() {
    object.insert("names_note".into(), note.into());
  }
  Ok(Value::Object(object))
}

/// Match each requested part to its own row, ignoring other clients' outgoing messages (including their failures).
/// Rows are read oldest first and must share one chat; the result is in the requested order. The text and exact
/// staging paths match in any order. A copied file matches only after the text and every file matched before it.
/// `file_offset` takes the candidate row, matched file slots, next copy slot, and recorded name and title.
fn new_rows(
  conn: &Connection,
  mut file_offset: impl FnMut(i64, &[Option<i64>], Option<usize>, &str, Option<&str>) -> Option<usize>,
  request: &Request,
  baseline: i64,
  names: &Names,
  pinned: &[i64],
) -> Result<Vec<i64>, MessagesError> {
  let (chat, service) = match &request.target {
    Target::Chat(chat) => (Some(chat.rowid), None),
    Target::To { service, .. } => (None, Some(*service)),
  };
  let mut stmt = conn.prepare(
    "SELECT m.ROWID, m.text, m.attributedBody, h.id, c.style, c.ROWID, \
       (SELECT group_concat(COALESCE(ph.id, CASE WHEN ?4 THEN '' END), char(31)) FROM chat_handle_join chj \
        LEFT JOIN handle ph ON ph.ROWID = chj.handle_id WHERE chj.chat_id = j.chat_id) \
     FROM message m LEFT JOIN handle h ON h.ROWID = m.handle_id \
     LEFT JOIN chat_message_join j ON j.message_id = m.ROWID LEFT JOIN chat c ON c.ROWID = j.chat_id \
     WHERE m.ROWID > ?1 AND m.is_from_me = 1 AND COALESCE(m.associated_message_type, 0) = 0 \
       AND m.item_type = 0 AND COALESCE(m.date_retracted, 0) = 0 AND COALESCE(m.is_system_message, 0) = 0 \
       AND COALESCE(m.reply_to_guid, '') = '' AND COALESCE(m.thread_originator_guid, '') = '' \
       AND COALESCE(m.schedule_type, 0) = 0 AND COALESCE(m.schedule_state, 0) = 0 \
       AND (?2 IS NULL OR j.chat_id = ?2) AND (?3 IS NULL OR m.service = ?3 COLLATE NOCASE) \
       AND (NOT ?4 OR (SELECT COUNT(*) FROM chat_message_join all_chats WHERE all_chats.message_id = m.ROWID) = 1) \
     ORDER BY m.ROWID",
  )?;
  let mut attachments = conn.prepare(
    "SELECT a.filename, a.transfer_name FROM message_attachment_join j JOIN attachment a ON a.ROWID = j.attachment_id \
     WHERE j.message_id = ?1 AND COALESCE(a.hide_attachment, 0) = 0 LIMIT 2",
  )?;
  let multipart = request.parts() > 1;
  let mut query = stmt.query(params![baseline, chat, service, multipart && chat.is_none()])?;
  let text_parts = usize::from(request.text.is_some());
  let complete = pinned.len() == request.parts();
  let mut slots: Vec<Option<i64>> = vec![None; request.parts()];
  let mut matched_chat = chat;
  while let Some(row) = query.next()? {
    let rowid: i64 = row.get(0)?;
    let pinned_part = if complete {
      let Some(part) = pinned.iter().position(|&id| id == rowid) else {
        continue;
      };
      Some(part)
    } else {
      None
    };
    let chat_id: Option<i64> = row.get(5)?;
    if (chat_id.is_none() && multipart)
      || slots.contains(&Some(rowid))
      || (matched_chat.is_some() && matched_chat != chat_id)
    {
      continue;
    }
    if let Target::To { handle, .. } = &request.target {
      let style: Option<i64> = row.get(4)?;
      if style == Some(43) || (multipart && style != Some(45)) {
        continue;
      }
      let participants: Option<String> = row.get(6)?;
      let recipient = match participants {
        Some(list) if list.contains('\u{1f}') => continue,
        Some(single) => Some(single),
        None if multipart => continue,
        None => row.get(3)?,
      };
      if !recipient.is_some_and(|id| names.matches_recipient(&id, handle)) {
        continue;
      }
    }
    let text: Option<String> = row.get(1)?;
    let body: Option<Vec<u8>> = row.get(2)?;
    let actual = rows::raw_text(text.as_deref(), body.as_deref());
    let mut files = attachments.query([rowid])?;
    let attachment = files.next()?;
    let part = if let Some(attachment) = attachment {
      if !matches!(actual.as_ref(), "" | "\u{fffc}") {
        continue;
      }
      let filename: Option<String> = attachment.get(0)?;
      let transfer: Option<String> = attachment.get(1)?;
      let Some(filename) = filename else { continue };
      if files.next()?.is_some() {
        continue;
      }
      // Copies must arrive in request order. Recheck a pinned copy against the original row order
      // even when a sibling disappears. On the first pass, never fill a gap behind a later part.
      let next_copy = match pinned_part {
        Some(part) => (pinned[..part].iter().all(|&id| id < rowid) && pinned[part + 1..].iter().all(|&id| id > rowid))
          .then_some(part),
        None => slots
          .iter()
          .position(Option::is_none)
          .filter(|&part| slots[part + 1..].iter().all(Option::is_none)),
      }
      .and_then(|part| part.checked_sub(text_parts));
      let Some(file) = file_offset(rowid, &slots[text_parts..], next_copy, &filename, transfer.as_deref()) else {
        continue;
      };
      text_parts + file
    } else if request.text.as_deref() == Some(&*actual) && slots[0].is_none() {
      0
    } else {
      continue;
    };
    // A surviving row can still establish a failure, but only for the part it originally proved.
    if pinned_part.is_some_and(|original| original != part) {
      continue;
    }
    matched_chat = chat_id;
    slots[part] = Some(rowid);
    if slots.iter().all(Option::is_some) {
      break;
    }
  }
  Ok(slots.into_iter().flatten().collect())
}

/// The path Messages recorded for an attachment, with `~/` expanded. Touches no file.
fn recorded_path<'a>(store: &Path, filename: &'a str) -> Option<Cow<'a, Path>> {
  match filename.strip_prefix("~/") {
    Some(rest) => store::home_of(store).map(|home| Cow::Owned(home.join(rest))),
    None => Some(Cow::Borrowed(Path::new(filename))),
  }
}

enum FileMatch {
  Same,
  Different,
  /// The deadline ended the comparison before any difference, or a file changed while it was read.
  Inconclusive,
}

/// Device, inode, size, and change time: any later write to the file changes it.
type FileStamp = (u64, u64, u64, i64, i64);

fn stamp(file: &File) -> std::io::Result<FileStamp> {
  let metadata = file.metadata()?;
  Ok((
    metadata.dev(),
    metadata.ino(),
    metadata.len(),
    metadata.ctime(),
    metadata.ctime_nsec(),
  ))
}

/// Messages can retain the unique staging path or copy the file into its own directory. A title alone is not proof.
fn file_matches(
  store: &Path,
  staged: &Path,
  filename: &str,
  transfer: Option<&str>,
  deadline: Instant,
  verified: &mut Vec<[FileStamp; 2]>,
) -> FileMatch {
  let resolve = |name: &str| super::attachment::resolve_file(store, name).ok();
  // The staging path is built from the home folder as given, which may contain a symlink.
  let (Some(actual), Some(staged)) = (resolve(filename), staged.to_str().and_then(resolve)) else {
    return FileMatch::Different;
  };
  if actual == staged {
    return FileMatch::Same;
  }
  let title = transfer
    .filter(|name| !name.is_empty())
    .or_else(|| actual.file_name()?.to_str());
  if title != staged.file_name().and_then(|name| name.to_str()) {
    return FileMatch::Different;
  }
  same_bytes(&staged, &actual, deadline, verified).unwrap_or(FileMatch::Different)
}

/// Both paths come from `resolve_file`, so they are canonical. `verified` holds the pairs already compared in full, so
/// a later poll reads the bytes again only when a file changed.
fn same_bytes(
  staged: &Path,
  actual: &Path,
  deadline: Instant,
  verified: &mut Vec<[FileStamp; 2]>,
) -> std::io::Result<FileMatch> {
  let mut source = crate::private_dir::open_attachment(staged)?;
  let mut copy = crate::private_dir::open_attachment(actual)?;
  let stamps = [stamp(&source)?, stamp(&copy)?];
  if verified.contains(&stamps) {
    return Ok(FileMatch::Same);
  }
  let mut left = stamps[0].2;
  if left > MAX_FILE_BYTES || left != stamps[1].2 {
    return Ok(FileMatch::Different);
  }
  let (mut a, mut b) = ([0; 16384], [0; 16384]);
  while left > 0 {
    let count = left.min(a.len() as u64) as usize;
    source.read_exact(&mut a[..count])?;
    copy.read_exact(&mut b[..count])?;
    left -= count as u64;
    if a[..count] != b[..count] {
      return Ok(FileMatch::Different);
    }
    if left > 0 && Instant::now() >= deadline {
      return Ok(FileMatch::Inconclusive);
    }
  }
  #[cfg(test)]
  super::send_tests::after_byte_comparison(staged, actual);
  // A file written during the comparison is compared again next time.
  if [stamp(&source)?, stamp(&copy)?] != stamps {
    return Ok(FileMatch::Inconclusive);
  }
  verified.push(stamps);
  Ok(FileMatch::Same)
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

#[cfg(test)]
mod scope_tests;
