//! `messages_list_chats`, `messages_list_messages`, and how a call names a chat (`chat_identifier` or `chat_name`).

use rusqlite::{Connection, params};
use serde_json::{Map, Value, json};
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;

use super::Context;
use super::args;
use super::contacts::{Names, is_local, normalize_email, phone_digits, same_handle, sender_matches};
use super::error::MessagesError;
use super::rows::{self, MessageRow, UNREAD, VISIBLE};
use super::shape::{self, ChatInfo};
use crate::fuzzy::{self, Field};

const CHATS_DEFAULT: u64 = 25;
const CHATS_MAX: u64 = 100;
const MESSAGES_DEFAULT: u64 = 30;
const MESSAGES_MAX: u64 = 100;

const NAME_WEIGHT: u32 = 4;
const PARTICIPANT_WEIGHT: u32 = 2;

/// `attachment_kind` values: the attachment kinds, plus `any`.
pub(crate) const ATTACHMENT_KINDS: [&str; 8] = ["photo", "pdf", "audio", "video", "document", "text", "file", "any"];

/// A chat with its newest activity, its unread count, and its newest visible message.
pub(crate) struct ChatActivity {
  pub info: ChatInfo,
  pub last_date: i64,
  pub unread: i64,
  pub last_rowid: Option<i64>,
}

/// Every chat with at least one message, newest activity first.
pub(crate) fn load_chats(conn: &Connection) -> Result<Vec<ChatActivity>, MessagesError> {
  read_chats(conn, "JOIN")
}

/// `join` is `JOIN` for chats with messages, or `LEFT JOIN` to include chats without any.
fn read_chats(conn: &Connection, join: &'static str) -> Result<Vec<ChatActivity>, MessagesError> {
  let participants = load_participants(conn)?;
  let sql = format!(
    "SELECT c.ROWID, c.guid, c.display_name, c.style, c.service_name, MAX(cmj.message_date) AS last_date, \
       (SELECT m.ROWID FROM chat_message_join j JOIN message m ON m.ROWID = j.message_id \
         WHERE j.chat_id = c.ROWID AND {VISIBLE} ORDER BY m.date DESC, m.ROWID DESC LIMIT 1), \
       (SELECT COUNT(*) FROM chat_message_join j JOIN message m ON m.ROWID = j.message_id \
         WHERE j.chat_id = c.ROWID AND {UNREAD}) \
     FROM chat c {join} chat_message_join cmj ON cmj.chat_id = c.ROWID \
     GROUP BY c.ROWID ORDER BY last_date DESC, c.ROWID DESC"
  );
  let mut stmt = conn.prepare(&sql)?;
  let rows = stmt.query_map([], |row| {
    Ok(ChatActivity {
      info: chat_info(row)?,
      last_date: row.get::<_, Option<i64>>(5)?.unwrap_or(0),
      last_rowid: row.get(6)?,
      unread: row.get::<_, Option<i64>>(7)?.unwrap_or(0),
    })
  })?;
  let mut chats = rows.collect::<rusqlite::Result<Vec<_>>>()?;
  for chat in &mut chats {
    chat.info.participants = participants.get(&chat.info.rowid).cloned().unwrap_or_default();
  }
  Ok(chats)
}

/// A `ChatInfo` from columns ROWID, guid, display_name, style, service_name (participants filled later).
fn chat_info(row: &rusqlite::Row<'_>) -> rusqlite::Result<ChatInfo> {
  Ok(ChatInfo {
    rowid: row.get(0)?,
    guid: row.get(1)?,
    display_name: row.get::<_, Option<String>>(2)?.filter(|name| !name.trim().is_empty()),
    style: row.get::<_, Option<i64>>(3)?.unwrap_or(0),
    service: row
      .get::<_, Option<String>>(4)?
      .filter(|service| !service.trim().is_empty()),
    participants: Vec::new(),
  })
}

fn load_participants(conn: &Connection) -> Result<HashMap<i64, Vec<String>>, MessagesError> {
  let mut stmt = conn.prepare(
    "SELECT chj.chat_id, h.id FROM chat_handle_join chj JOIN handle h ON h.ROWID = chj.handle_id \
     ORDER BY chj.chat_id, h.ROWID",
  )?;
  let mut rows = stmt.query([])?;
  let mut out: HashMap<i64, Vec<String>> = HashMap::new();
  while let Some(row) = rows.next()? {
    let handle: Option<String> = row.get(1)?;
    if let Some(handle) = handle.filter(|handle| !handle.trim().is_empty()) {
      let list = out.entry(row.get(0)?).or_default();
      if !list.contains(&handle) {
        list.push(handle);
      }
    }
  }
  Ok(out)
}

/// The chat whose guid is `identifier`.
pub(crate) fn chat_by_guid(conn: &Connection, identifier: &str) -> Result<ChatInfo, MessagesError> {
  let found = conn.query_row(
    "SELECT ROWID, guid, display_name, style, service_name FROM chat WHERE guid = ?1",
    params![identifier],
    chat_info,
  );
  let mut chat = match found {
    Ok(chat) => chat,
    Err(rusqlite::Error::QueryReturnedNoRows) => return Err(chat_not_found()),
    Err(error) => return Err(error.into()),
  };
  chat.participants = load_participants(conn)?.remove(&chat.rowid).unwrap_or_default();
  Ok(chat)
}

pub(crate) fn chat_not_found() -> MessagesError {
  MessagesError::new(
    "chat_not_found",
    "no chat has this chat_identifier; pass chat_name, or call messages_list_chats for chat_identifier values",
  )
}

/// The chats a call names: one chat, or every direct chat of one person (or of one handle), most recently active
/// first. Never empty.
pub(crate) struct ChatSet {
  pub chats: Vec<ChatInfo>,
}

impl ChatSet {
  /// The most recently active chat: where a send goes, and the top-level `chat` of a read.
  pub(crate) fn primary(&self) -> &ChatInfo {
    &self.chats[0]
  }

  pub(crate) fn rowids(&self) -> Vec<i64> {
    self.chats.iter().map(|chat| chat.rowid).collect()
  }
}

/// The chats a call names with `chat_identifier` or `chat_name`. With `required`, exactly one of them; otherwise at
/// most one, and `None` when neither is given.
pub(crate) fn resolve_chat(
  conn: &Connection,
  arguments: &Value,
  names: &Names,
  required: bool,
) -> Result<Option<ChatSet>, MessagesError> {
  let identifier = args::optional_string(arguments, "chat_identifier")?;
  let name = args::optional_string(arguments, "chat_name")?;
  match (identifier, name) {
    (Some(_), Some(_)) => Err(MessagesError::invalid("pass chat_identifier or chat_name, not both")),
    (Some(identifier), None) => Ok(Some(ChatSet {
      chats: vec![chat_by_guid(conn, identifier)?],
    })),
    (None, Some(name)) => chats_by_name(conn, name, names).map(Some),
    (None, None) if required => Err(MessagesError::invalid("pass chat_identifier or chat_name")),
    (None, None) => Ok(None),
  }
}

/// `chat_name`, exact and case-insensitive. A phone number or address matches the direct chats with that handle. A
/// name matches a group's name, or the direct chats of a contact with that name. Identity is the contact (its
/// identifier from the lookup), so one person's phone and email chats are one match, and two contacts sharing a
/// name are two. More than one group or person is ambiguous: nothing is guessed.
pub(super) fn chats_by_name(conn: &Connection, name: &str, names: &Names) -> Result<ChatSet, MessagesError> {
  match_name(load_chats(conn)?, name, names)
}

/// A selected send can name an empty chat. Only chats eligible for this send compete for the name.
pub(super) fn selected_chats_by_name(
  conn: &Connection,
  name: &str,
  names: &Names,
  eligible: impl Fn(&ChatInfo) -> bool,
) -> Result<ChatSet, MessagesError> {
  let mut chats = read_chats(conn, "LEFT JOIN")?;
  chats.retain(|chat| eligible(&chat.info));
  match_name(chats, name, names)
}

fn match_name(chats: Vec<ChatActivity>, name: &str, names: &Names) -> Result<ChatSet, MessagesError> {
  let wanted = name.trim().to_lowercase();
  let phone = phone_digits(&wanted);
  let handle_mode = phone.is_some() || normalize_email(&wanted).is_some();
  let ambiguous_number = phone.is_some_and(|digits| is_local(&wanted, &digits) && names.ambiguous_local(&digits));
  let mut matches = Vec::new();
  for chat in chats {
    if let Some(identity) = identity(&chat.info, &wanted, handle_mode, names) {
      matches.push((identity, chat));
    }
  }
  match matches.first() {
    None if ambiguous_number => Err(MessagesError::invalid(
      "this local number matches several full numbers; include the country code with a leading +",
    )),
    None => {
      let mut message = format!(
        "no chat is named {name:?} (exact, case-insensitive: a group's name, a contact's name, or a phone number or \
         address); call messages_list_chats with query to look around"
      );
      if names.note().is_some() {
        message.push_str(". Contact names are not available for this call, so only group names and handles can match");
      }
      Err(MessagesError::new("chat_not_found", message))
    }
    Some((first, _))
      if !ambiguous_number && first != &Identity::Ambiguous && matches.iter().all(|(id, _)| id == first) =>
    {
      Ok(ChatSet {
        chats: matches.into_iter().map(|(_, chat)| chat.info).collect(),
      })
    }
    _ => {
      let candidates: Vec<Value> = matches
        .iter()
        .map(|(_, chat)| shape::chat_candidate(&chat.info, chat.last_date, names))
        .collect();
      Err(
        MessagesError::new(
          "chat_name_ambiguous",
          format!(
            "{name:?} matches more than one recipient; pass a full number with country code or the chat_identifier of one candidate"
          ),
        )
        .with_candidates(Value::Array(candidates)),
      )
    }
  }
}

#[derive(PartialEq, Eq)]
enum Identity<'a> {
  Group(i64),
  Person(&'a str),
  Handle(String),
  Ambiguous,
}

fn identity<'a>(chat: &ChatInfo, wanted: &str, handle_mode: bool, names: &'a Names) -> Option<Identity<'a>> {
  let direct = chat.kind() == "direct";
  if handle_mode {
    let handle = chat.participants.first()?;
    if !direct || !same_handle(handle, wanted) {
      return None;
    }
    return phone_digits(handle)
      .or_else(|| normalize_email(handle))
      .map(Identity::Handle);
  }
  if chat
    .display_name
    .as_deref()
    .is_some_and(|name| name.trim().to_lowercase() == wanted)
  {
    return Some(Identity::Group(chat.rowid));
  }
  if !direct {
    return None;
  }
  let (_, id) = names.contact(chat.participants.first()?, Some(wanted))?;
  Some(id.map_or(Identity::Ambiguous, Identity::Person))
}

/// Adds `next_offset` when more items remain after this page, and `names_note` when names were not resolved.
pub(crate) fn page_fields(object: &mut Map<String, Value>, total: usize, offset: usize, shown: usize, names: &Names) {
  object.insert("total".into(), json!(total));
  let next = offset.saturating_add(shown);
  if shown > 0 && next < total {
    object.insert("next_offset".into(), json!(next));
  }
  if let Some(note) = names.note() {
    object.insert("names_note".into(), note.into());
  }
}

pub(crate) fn list_chats(path: &Path, arguments: &Value, ctx: &Context<'_>) -> Result<Value, MessagesError> {
  let (limit, offset) = args::page(arguments, CHATS_DEFAULT, CHATS_MAX)?;
  let query = args::optional_string(arguments, "query")?;
  let unread_only = args::optional_bool(arguments, "unread")?;
  let mut names = ctx.names();
  super::store::with_scoped_snapshot(path, ctx.chat_ids, |conn| {
    names.bind_handles(conn, arguments)?;
    let mut chats: Vec<ChatActivity> = load_chats(conn)?
      .into_iter()
      .filter(|chat| !unread_only || chat.unread > 0)
      .collect();
    if let Some(query) = query {
      chats = matching_chats(chats, query, &names);
    }
    let total = chats.len();
    let page: Vec<ChatActivity> = chats.into_iter().skip(offset).take(limit).collect();
    let last_rowids: Vec<i64> = page.iter().filter_map(|chat| chat.last_rowid).collect();
    let last_rows: HashMap<i64, MessageRow> = rows::messages_by_rowid(conn, &last_rowids)?
      .into_iter()
      .map(|row| (row.rowid, row))
      .collect();
    let attachments = rows::attachment_kinds_for(conn, &last_rowids)?;
    let summaries: Vec<Value> = page
      .iter()
      .map(|chat| {
        let last = chat.last_rowid.and_then(|rowid| last_rows.get(&rowid)).map(|row| {
          let count = attachments.get(&row.rowid).map_or(0, Vec::len);
          (row, count)
        });
        shape::chat_summary(&chat.info, chat.unread, last, &names)
      })
      .collect();
    let mut object = Map::new();
    let shown = summaries.len();
    object.insert("chats".into(), Value::Array(summaries));
    page_fields(&mut object, total, offset, shown, &names);
    Ok(Value::Object(object))
  })
}

/// Chats whose name or participants match `query` (shared fuzzy syntax), keeping newest activity first.
fn matching_chats(chats: Vec<ChatActivity>, query: &str, names: &Names) -> Vec<ChatActivity> {
  let docs: Vec<Vec<Field<'_>>> = chats
    .iter()
    .map(|chat| {
      let mut fields = Vec::new();
      if let Some(name) = chat.info.name(names) {
        fields.push(Field {
          label: Cow::Borrowed("name"),
          text: name,
          weight: NAME_WEIGHT,
          per_line: false,
        });
      }
      for handle in &chat.info.participants {
        fields.push(Field {
          label: Cow::Borrowed("participant"),
          text: handle,
          weight: PARTICIPANT_WEIGHT,
          per_line: false,
        });
        if let Some(name) = names.name(handle) {
          fields.push(Field {
            label: Cow::Borrowed("participant"),
            text: name,
            weight: PARTICIPANT_WEIGHT,
            per_line: false,
          });
        }
      }
      fields
    })
    .collect();
  let mut matched: Vec<usize> = fuzzy::search(&docs, query, 0, usize::MAX)
    .into_iter()
    .map(|hit| hit.index)
    .collect();
  matched.sort_unstable();
  let mut keep = matched.into_iter().peekable();
  chats
    .into_iter()
    .enumerate()
    .filter(|(index, _)| {
      if keep.peek() == Some(index) {
        keep.next();
        true
      } else {
        false
      }
    })
    .map(|(_, chat)| chat)
    .collect()
}

/// The sender filters shared by list and search: `from` (a received message's handle or contact name) and
/// `from_me` (true: only yours; false: only received).
pub(crate) struct SenderFilter<'a> {
  pub from: Option<&'a str>,
  pub from_me: Option<bool>,
}

impl<'a> SenderFilter<'a> {
  pub(crate) fn read(arguments: &'a Value) -> Result<Self, MessagesError> {
    let from = args::optional_string(arguments, "from")?;
    let from_me = match arguments.get("from_me") {
      None | Some(Value::Null) => None,
      Some(Value::Bool(value)) => Some(*value),
      Some(_) => return Err(MessagesError::invalid("from_me must be true or false")),
    };
    if from.is_some() && from_me == Some(true) {
      return Err(MessagesError::invalid(
        "from matches messages you received; do not combine it with from_me true",
      ));
    }
    Ok(Self { from, from_me })
  }

  pub(crate) fn keeps(&self, from_me: bool, handle: Option<&str>, names: &Names) -> bool {
    if self.from_me.is_some_and(|wanted| wanted != from_me) {
      return false;
    }
    match self.from {
      None => true,
      Some(from) => !from_me && handle.is_some_and(|handle| sender_matches(handle, from, names)),
    }
  }
}

pub(crate) fn attachment_kind_argument(arguments: &Value) -> Result<Option<&str>, MessagesError> {
  match args::optional_string(arguments, "attachment_kind")? {
    Some(kind) if !ATTACHMENT_KINDS.contains(&kind) => Err(MessagesError::invalid(format!(
      "attachment_kind must be one of {}",
      ATTACHMENT_KINDS.join(", ")
    ))),
    other => Ok(other),
  }
}

pub(crate) fn list_messages(path: &Path, arguments: &Value, ctx: &Context<'_>) -> Result<Value, MessagesError> {
  let (limit, offset) = args::page(arguments, MESSAGES_DEFAULT, MESSAGES_MAX)?;
  let after = args::date_bound(arguments, "after")?;
  let before = args::date_bound(arguments, "before")?;
  let sender = SenderFilter::read(arguments)?;
  let kind = attachment_kind_argument(arguments)?;
  let file_available = args::optional_bool(arguments, "file_available")?;
  let mut names = ctx.names();
  super::store::with_scoped_snapshot(path, ctx.chat_ids, |conn| {
    names.bind_handles(conn, arguments)?;
    let set = resolve_chat(conn, arguments, &names, true)?.ok_or_else(chat_not_found)?;
    let rowids = set.rowids();
    let sql = format!(
      "SELECT m.ROWID, m.is_from_me, h.id, cmj.chat_id FROM chat_message_join cmj \
       JOIN message m ON m.ROWID = cmj.message_id LEFT JOIN handle h ON h.ROWID = m.handle_id \
       WHERE cmj.chat_id IN ({}) AND {VISIBLE} \
       AND (?1 IS NULL OR m.date > ?1) AND (?2 IS NULL OR m.date < ?2) \
       ORDER BY m.date DESC, m.ROWID DESC",
      (0..rowids.len())
        .map(|index| format!("?{}", index + 3))
        .collect::<Vec<_>>()
        .join(", ")
    );
    // With file_available, only attachments whose file is on the server Mac count; `kind` then defaults to any.
    let wanted_kind = kind.or(file_available.then_some("any"));
    let kinds = match wanted_kind {
      Some(_) if file_available => Some(rows::available_attachment_kinds(conn, path, Some(&rowids))?),
      Some(_) => Some(rows::attachment_kinds(conn, Some(&rowids))?),
      None => None,
    };
    let mut bindings: Vec<rusqlite::types::Value> = vec![after.into(), before.into()];
    // ?1 and ?2 are the date bounds; the chat ROWIDs are ?3 on.
    bindings.extend(rowids.iter().map(|rowid| rusqlite::types::Value::Integer(*rowid)));
    let mut stmt = conn.prepare(&sql)?;
    let mut query = stmt.query(rusqlite::params_from_iter(bindings))?;
    let mut matched: Vec<i64> = Vec::new();
    let mut chat_of: HashMap<i64, i64> = HashMap::new();
    while let Some(row) = query.next()? {
      let rowid: i64 = row.get(0)?;
      let from_me = row.get::<_, Option<i64>>(1)?.unwrap_or(0) != 0;
      let handle: Option<String> = row.get(2)?;
      if chat_of.contains_key(&rowid) || !sender.keeps(from_me, handle.as_deref(), &names) {
        continue;
      }
      if let (Some(kind), Some(kinds)) = (wanted_kind, kinds.as_ref())
        && !rows::kind_matches(kinds.get(&rowid), kind)
      {
        continue;
      }
      chat_of.insert(rowid, row.get(3)?);
      matched.push(rowid);
    }
    let total = matched.len();
    let page_ids: Vec<i64> = matched.into_iter().skip(offset).take(limit).collect();
    let mut page = rows::page_messages(conn, &page_ids, ctx)?;
    page.reverse();
    let merged = set.chats.len() > 1;
    let guid_of: HashMap<i64, &str> = set.chats.iter().map(|chat| (chat.rowid, chat.guid.as_str())).collect();
    let messages: Vec<Value> = shaped_messages(conn, ctx.read_attachments.then_some(path), &page, &names)?
      .into_iter()
      .zip(page.iter())
      .map(|(mut message, row)| {
        if merged && let Some(guid) = chat_of.get(&row.rowid).and_then(|chat| guid_of.get(chat)) {
          message.insert("chat_identifier".into(), (*guid).into());
        }
        Value::Object(message)
      })
      .collect();
    let mut object = Map::new();
    object.insert("chat".into(), shape::chat_header(set.primary(), &names));
    if merged {
      object.insert(
        "chats".into(),
        Value::Array(set.chats.iter().map(shape::chat_brief).collect()),
      );
    }
    let shown = messages.len();
    object.insert("messages".into(), Value::Array(messages));
    page_fields(&mut object, total, offset, shown, &names);
    Ok(Value::Object(object))
  })
}

/// Message shapes for rows, with their attachments and folded reactions.
pub(crate) fn shaped_messages(
  conn: &Connection,
  attachment_store: Option<&Path>,
  page: &[MessageRow],
  names: &Names,
) -> Result<Vec<Map<String, Value>>, MessagesError> {
  let rowids: Vec<i64> = page.iter().map(|row| row.rowid).collect();
  let guids: Vec<&str> = page.iter().map(|row| row.guid.as_str()).collect();
  let attachments = rows::attachments_for(conn, attachment_store, &rowids)?;
  let reactions = rows::reactions_for(conn, &guids)?;
  Ok(
    page
      .iter()
      .map(|row| {
        shape::message(
          row,
          attachments.get(&row.rowid).map_or(&[], Vec::as_slice),
          reactions.get(&row.guid).map_or(&[], Vec::as_slice),
          names,
        )
      })
      .collect(),
  )
}

#[cfg(test)]
mod scoped_tests;
