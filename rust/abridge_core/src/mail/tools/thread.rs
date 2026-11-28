//! `mail_get_thread`: a thread oldest first, each message's new text, bounded from the oldest end.

use std::sync::Arc;

use abridge_mail_store::{BodyState, MessageDetail};
use serde_json::{Map, Value, json};

use super::args;
use super::ident::{self, IdKind};
use super::shape;
use crate::mail::account::MailAccount;
use crate::mail::error::{MailError, MailResult};
use crate::mail::runtime::MailRuntime;

/// Most body characters one call returns; older messages beyond it are left out.
pub(crate) const MAX_THREAD_CHARS: usize = 60_000;

pub(super) fn get_thread(runtime: &MailRuntime, arguments: &Value) -> MailResult<Value> {
  // With thread_identifier, message_identifier picks one message of it; alone, it names the thread to read.
  let (account, thread_id, text, pick) = match args::string(arguments, "thread_identifier") {
    Some(text) => {
      let (account, thread_id) = ident::resolve(runtime, IdKind::Thread, text)?;
      (
        account,
        thread_id,
        text.to_owned(),
        args::string(arguments, "message_identifier"),
      )
    }
    None => {
      let wanted = args::required_string(arguments, "message_identifier")?;
      let (account, message_id) = ident::resolve(runtime, IdKind::Message, wanted)?;
      let thread_id = account.readable_message(message_id)?.thread_id;
      let text = ident::format(IdKind::Thread, account.identifier(), thread_id);
      (account, thread_id, text, None)
    }
  };
  account.refresh_for_thread(thread_id);
  let detail = account.read(|store| store.thread(thread_id))?.ok_or_else(|| {
    MailError::new(
      "thread_not_found",
      format!("no cached thread {text:?}; list threads or search again for current identifiers"),
    )
  })?;
  let include_quoted = args::boolean(arguments, "include_quoted").unwrap_or(false);
  // A message whose last server location is gone is not readable, even before the orphan purge removes its row.
  let mut messages: Vec<_> = detail
    .messages
    .into_iter()
    .filter(|message| message.locations.iter().any(|location| !location.flags.deleted))
    .collect();
  if messages.is_empty() {
    return Err(MailError::new(
      "thread_not_found",
      format!("{text} was deleted or is no longer on the server; list threads or search again for current identifiers"),
    ));
  }
  let total = messages.len();
  let participants = shape::participants(&messages);
  // Messages left out by the call's own selection, and how to read them.
  let mut selection_cut = None;
  if let Some(wanted) = pick {
    let (owner, message_id) = ident::parse(IdKind::Message, wanted)?;
    let position = messages
      .iter()
      .position(|message| owner == account.identifier() && message.id == message_id);
    let Some(position) = position else {
      let choices = messages
        .iter()
        .map(|message| ident::format(IdKind::Message, account.identifier(), message.id))
        .collect::<Vec<_>>()
        .join(", ");
      return Err(MailError::new(
        "message_not_in_thread",
        format!("{wanted:?} is not a message of {text}; pass one of: {choices}"),
      ));
    };
    messages = vec![messages.swap_remove(position)];
    if total > 1 {
      selection_cut = Some((
        total - 1,
        format!("only {wanted} was returned; omit message_identifier to read all {total} messages of the thread"),
      ));
    }
  } else if let Some(last) = arguments.get("last").and_then(Value::as_u64) {
    let keep = usize::try_from(last).unwrap_or(usize::MAX).min(total);
    messages.drain(..total - keep);
    if keep < total {
      let older = total - keep;
      selection_cut = Some((
        older,
        format!("last {keep} left out the {older} older messages; pass a larger last, or omit it, to read them"),
      ));
    }
  }

  // Newest first until the budget is spent; everything older than the first message that does not fit is left out.
  let mut rendered = Vec::with_capacity(messages.len());
  let mut used = 0_usize;
  let mut left_out: Vec<String> = Vec::new();
  for message in messages.into_iter().rev() {
    if !left_out.is_empty() {
      left_out.push(ident::format(IdKind::Message, account.identifier(), message.id));
      continue;
    }
    let id = message.id;
    let shaped = render(&account, message, include_quoted);
    let size = body_chars(&shaped);
    if !rendered.is_empty() && used.saturating_add(size) > MAX_THREAD_CHARS {
      left_out.push(ident::format(IdKind::Message, account.identifier(), id));
      continue;
    }
    used = used.saturating_add(size);
    rendered.push(shaped);
  }
  rendered.reverse();
  left_out.reverse();
  let omitted = left_out.len();

  let summary = &detail.summary;
  let mut object = Map::new();
  shape::put(
    &mut object,
    "thread_identifier",
    json!(ident::format(IdKind::Thread, account.identifier(), thread_id)),
  );
  shape::put(&mut object, "subject", json!(summary.subject));
  shape::put(&mut object, "participants", participants);
  object.insert("message_count".into(), json!(summary.message_count));
  if summary.unread_count > 0 {
    object.insert("unread_count".into(), json!(summary.unread_count));
  }
  shape::put(&mut object, "account", json!(account.identifier()));
  object.insert("messages".into(), Value::Array(rendered));
  let size_cut = (omitted > 0).then(|| {
    format!(
      "the {omitted} oldest of the selected messages were left out to keep this response short; read them one at \
       a time with message_identifier: {}",
      left_out.join(", ")
    )
  });
  let (cut, hints): (usize, Vec<String>) = match (selection_cut, size_cut) {
    (Some((count, hint)), Some(size)) => (count + omitted, vec![hint, size]),
    (Some((count, hint)), None) => (count, vec![hint]),
    (None, Some(size)) => (omitted, vec![size]),
    (None, None) => (0, Vec::new()),
  };
  if cut > 0 {
    object.insert("omitted_messages".into(), json!(cut));
    object.insert("omitted_hint".into(), json!(hints.join("; ")));
  }
  Ok(Value::Object(object))
}

/// One message of the thread, fetching its body when it is not cached yet.
fn render(account: &Arc<MailAccount>, message: MessageDetail, include_quoted: bool) -> Value {
  let (message, fetch_error) = if message.body_state == BodyState::Missing {
    match account.ensure_body(message.id) {
      Ok(fetched) => (fetched, None),
      Err(error) => (message, Some(error)),
    }
  } else {
    (message, None)
  };
  let mut shaped = shape::message_detail(account, &message, include_quoted);
  if let Some(object) = shaped.as_object_mut() {
    object.remove("thread_identifier");
    object.remove("account");
    if let Some(error) = fetch_error {
      object.insert(
        "body_unavailable".into(),
        json!(format!("{} ({})", error.message, error.code)),
      );
    }
  }
  shaped
}

fn body_chars(shaped: &Value) -> usize {
  ["body", "quoted", "signature"]
    .iter()
    .filter_map(|key| shaped.get(*key).and_then(Value::as_str))
    .map(|text| text.chars().count())
    .sum()
}
