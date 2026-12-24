//! Message, reaction, and attachment rows read from `chat.db`, before shaping.
//!
//! Which `message` rows are messages: `associated_message_type` 0 (tapbacks, sticker placements, and other
//! associated rows are folded into their target or left out), and `item_type` 0 (a message) or a group event
//! (1 participant added or removed, 2 renamed, 3 left or photo changed). Other item types are bookkeeping.

use rusqlite::{Connection, Row, params_from_iter};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::Path;

use super::Context;
use super::error::MessagesError;
use super::shape::attachment_kind;
use super::typedstream;

/// SQL predicate for rows shown as messages or group events, over alias `m`.
pub(crate) const VISIBLE: &str = "COALESCE(m.associated_message_type, 0) = 0 \
  AND (m.item_type IN (0, 1, 2) OR (m.item_type = 3 AND m.group_action_type IN (0, 1, 2)))";

/// SQL predicate for received messages Messages counts as unread, over alias `m`.
pub(crate) const UNREAD: &str = "m.is_read = 0 AND m.is_from_me = 0 AND m.item_type = 0 AND m.is_finished = 1 \
  AND m.is_system_message = 0 AND COALESCE(m.associated_message_type, 0) = 0";

/// Columns read into [`MessageRow`], over aliases `m` (message), `h` (sender handle), and `oh` (other handle).
pub(crate) const MESSAGE_COLUMNS: &str = "m.ROWID, m.guid, m.text, m.attributedBody, m.date, m.date_read, \
  m.date_delivered, m.date_edited, m.date_retracted, m.is_from_me, m.is_sent, m.is_delivered, m.error, m.service, \
  h.id, m.item_type, m.group_action_type, oh.id, m.group_title, m.thread_originator_guid";

/// Joins for [`MESSAGE_COLUMNS`].
pub(crate) const MESSAGE_JOINS: &str =
  "LEFT JOIN handle h ON h.ROWID = m.handle_id LEFT JOIN handle oh ON oh.ROWID = m.other_handle";

/// Most part indexes tried when matching `p:<n>/<guid>` targets.
const MAX_PARTS: usize = 10;

#[derive(Debug, Clone)]
pub(crate) struct MessageRow {
  pub rowid: i64,
  pub guid: String,
  pub text: String,
  pub date: i64,
  pub date_read: i64,
  pub date_delivered: i64,
  pub date_edited: i64,
  pub date_retracted: i64,
  pub from_me: bool,
  pub is_sent: bool,
  pub is_delivered: bool,
  pub error: i64,
  pub service: Option<String>,
  pub handle: Option<String>,
  pub item_type: i64,
  pub group_action_type: i64,
  pub other_handle: Option<String>,
  pub group_title: Option<String>,
  pub thread_originator: Option<String>,
}

impl MessageRow {
  pub(crate) fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
    let text: Option<String> = row.get(2)?;
    let body: Option<Vec<u8>> = row.get(3)?;
    Ok(Self {
      rowid: row.get(0)?,
      guid: row.get(1)?,
      text: message_text(text.as_deref(), body.as_deref()),
      date: row.get::<_, Option<i64>>(4)?.unwrap_or(0),
      date_read: row.get::<_, Option<i64>>(5)?.unwrap_or(0),
      date_delivered: row.get::<_, Option<i64>>(6)?.unwrap_or(0),
      date_edited: row.get::<_, Option<i64>>(7)?.unwrap_or(0),
      date_retracted: row.get::<_, Option<i64>>(8)?.unwrap_or(0),
      from_me: row.get::<_, Option<i64>>(9)?.unwrap_or(0) != 0,
      is_sent: row.get::<_, Option<i64>>(10)?.unwrap_or(0) != 0,
      is_delivered: row.get::<_, Option<i64>>(11)?.unwrap_or(0) != 0,
      error: row.get::<_, Option<i64>>(12)?.unwrap_or(0),
      service: non_empty(row.get(13)?),
      handle: non_empty(row.get(14)?),
      item_type: row.get::<_, Option<i64>>(15)?.unwrap_or(0),
      group_action_type: row.get::<_, Option<i64>>(16)?.unwrap_or(0),
      other_handle: non_empty(row.get(17)?),
      group_title: non_empty(row.get(18)?),
      thread_originator: non_empty(row.get(19)?),
    })
  }

  pub(crate) fn unsent(&self) -> bool {
    self.date_retracted != 0
  }
}

/// The visible text: `message.text`, else the string archived in `attributedBody`. Attachment placeholders
/// (U+FFFC) are dropped. A blob that does not decode gives no text.
pub(crate) fn message_text(text: Option<&str>, body: Option<&[u8]>) -> String {
  raw_text(text, body).replace('\u{FFFC}', "").trim().to_owned()
}

/// Send confirmation compares the archived string before any presentation cleanup.
pub(super) fn raw_text<'a>(text: Option<&'a str>, body: Option<&[u8]>) -> Cow<'a, str> {
  match text.filter(|text| !text.trim().is_empty()) {
    Some(text) => Cow::Borrowed(text),
    None => body
      .and_then(|blob| typedstream::attributed_body_text(blob).ok())
      .map(Cow::Owned)
      .unwrap_or_default(),
  }
}

fn non_empty(value: Option<String>) -> Option<String> {
  value.filter(|text| !text.trim().is_empty())
}

/// Messages by ROWID, in the order given; ROWIDs no longer in the store are skipped.
pub(crate) fn messages_by_rowid(conn: &Connection, rowids: &[i64]) -> Result<Vec<MessageRow>, MessagesError> {
  if rowids.is_empty() {
    return Ok(Vec::new());
  }
  let sql = format!(
    "SELECT {MESSAGE_COLUMNS} FROM message m {MESSAGE_JOINS} WHERE m.ROWID IN ({})",
    placeholders(rowids.len())
  );
  let mut stmt = conn.prepare(&sql)?;
  let mut by_rowid: HashMap<i64, MessageRow> = stmt
    .query_map(params_from_iter(rowids.iter()), MessageRow::from_row)?
    .map(|row| row.map(|row| (row.rowid, row)))
    .collect::<rusqlite::Result<_>>()?;
  Ok(rowids.iter().filter_map(|rowid| by_rowid.remove(rowid)).collect())
}

/// [`messages_by_rowid`] for a list or search page. Under a chat selection, a reply whose target the scoped snapshot
/// does not list as a message loses the target's guid, which would name a row the caller cannot read. An unsent
/// target is listed, so it stays.
pub(crate) fn page_messages(
  conn: &Connection,
  rowids: &[i64],
  ctx: &Context<'_>,
) -> Result<Vec<MessageRow>, MessagesError> {
  let mut page = messages_by_rowid(conn, rowids)?;
  if ctx.chat_ids.is_none() {
    return Ok(page);
  }
  let targets: Vec<&str> = page.iter().filter_map(|row| row.thread_originator.as_deref()).collect();
  if targets.is_empty() {
    return Ok(page);
  }
  let mut stmt = conn.prepare(&format!(
    "SELECT m.guid FROM message m WHERE m.guid IN ({}) AND {VISIBLE}",
    placeholders(targets.len())
  ))?;
  let visible: HashSet<String> = stmt
    .query_map(params_from_iter(targets.iter()), |row| row.get(0))?
    .collect::<rusqlite::Result<_>>()?;
  for row in &mut page {
    row.thread_originator = row.thread_originator.take().filter(|guid| visible.contains(guid));
  }
  Ok(page)
}

pub(crate) fn placeholders(count: usize) -> String {
  vec!["?"; count].join(", ")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AttachmentRow {
  pub guid: String,
  pub title: Option<String>,
  pub mime_type: Option<String>,
  pub uti: Option<String>,
  pub size: Option<u64>,
  pub kind: &'static str,
  /// The file is on the server Mac, inside `~/Library/Messages/Attachments`, where `messages_get_attachment` can
  /// read it.
  pub available: bool,
}

/// Keep metadata from chat.db but never probe files without access to the attachments folder.
pub(crate) fn attachments_for(
  conn: &Connection,
  store_path: Option<&Path>,
  rowids: &[i64],
) -> Result<HashMap<i64, Vec<AttachmentRow>>, MessagesError> {
  let mut out: HashMap<i64, Vec<AttachmentRow>> = HashMap::new();
  if rowids.is_empty() {
    return Ok(out);
  }
  let sql = format!(
    "SELECT maj.message_id, a.guid, a.transfer_name, a.filename, a.mime_type, a.uti, a.total_bytes \
     FROM message_attachment_join maj JOIN attachment a ON a.ROWID = maj.attachment_id \
     WHERE maj.message_id IN ({}) AND COALESCE(a.hide_attachment, 0) = 0 ORDER BY maj.message_id, a.ROWID",
    placeholders(rowids.len())
  );
  let mut stmt = conn.prepare(&sql)?;
  let mut rows = stmt.query(params_from_iter(rowids.iter()))?;
  while let Some(row) = rows.next()? {
    let message: i64 = row.get(0)?;
    let transfer_name: Option<String> = non_empty(row.get(2)?);
    let filename: Option<String> = non_empty(row.get(3)?);
    let size: Option<i64> = row.get(6)?;
    let mime_type: Option<String> = non_empty(row.get(4)?);
    let uti: Option<String> = non_empty(row.get(5)?);
    let title = transfer_name.or_else(|| filename.as_deref().and_then(base_name));
    let kind = attachment_kind(mime_type.as_deref(), uti.as_deref(), title.as_deref());
    let available = store_path
      .zip(filename.as_deref())
      .is_some_and(|(path, filename)| super::attachment::resolve_file(path, filename).is_ok());
    out.entry(message).or_default().push(AttachmentRow {
      guid: row.get(1)?,
      title,
      mime_type,
      uti,
      size: size.and_then(|size| u64::try_from(size).ok()).filter(|size| *size > 0),
      kind,
      available,
    });
  }
  Ok(out)
}

/// The attachment kinds of each message ROWID, for every message, or the messages of the given chats.
pub(crate) fn attachment_kinds(
  conn: &Connection,
  chats: Option<&[i64]>,
) -> Result<HashMap<i64, Vec<&'static str>>, MessagesError> {
  const SELECT: &str = "SELECT maj.message_id, a.transfer_name, a.filename, a.mime_type, a.uti \
     FROM message_attachment_join maj JOIN attachment a ON a.ROWID = maj.attachment_id \
     WHERE COALESCE(a.hide_attachment, 0) = 0";
  match chats {
    None => {
      let mut stmt = conn.prepare(SELECT)?;
      let rows = stmt.query([])?;
      collect_kinds(rows)
    }
    Some(chats) => {
      let sql = format!(
        "{SELECT} AND maj.message_id IN (SELECT message_id FROM chat_message_join WHERE chat_id IN ({}))",
        placeholders(chats.len())
      );
      let mut stmt = conn.prepare(&sql)?;
      let rows = stmt.query(params_from_iter(chats.iter()))?;
      collect_kinds(rows)
    }
  }
}

/// Kinds of the attachments whose file is on the server Mac, for every message or the messages of the given chats. The
/// rule is the one behind `file_unavailable` and `messages_get_attachment`: a regular file inside
/// `~/Library/Messages/Attachments`. `transfer_state` is not used, since a file can be on disk whatever it says.
pub(crate) fn available_attachment_kinds(
  conn: &Connection,
  store_path: &Path,
  chats: Option<&[i64]>,
) -> Result<HashMap<i64, Vec<&'static str>>, MessagesError> {
  const SELECT: &str = "SELECT maj.message_id, a.transfer_name, a.filename, a.mime_type, a.uti \
     FROM message_attachment_join maj JOIN attachment a ON a.ROWID = maj.attachment_id \
     WHERE COALESCE(a.hide_attachment, 0) = 0 AND a.filename IS NOT NULL";
  let sql = match chats {
    None => SELECT.to_owned(),
    Some(chats) => format!(
      "{SELECT} AND maj.message_id IN (SELECT message_id FROM chat_message_join WHERE chat_id IN ({}))",
      placeholders(chats.len())
    ),
  };
  let mut stmt = conn.prepare(&sql)?;
  let mut rows = stmt.query(params_from_iter(chats.unwrap_or_default().iter()))?;
  let mut out: HashMap<i64, Vec<&'static str>> = HashMap::new();
  while let Some(row) = rows.next()? {
    let filename: Option<String> = non_empty(row.get(2)?);
    let Some(filename) = filename else { continue };
    if super::attachment::resolve_file(store_path, &filename).is_err() {
      continue;
    }
    let transfer_name: Option<String> = non_empty(row.get(1)?);
    let title = transfer_name.or_else(|| base_name(&filename));
    let mime: Option<String> = non_empty(row.get(3)?);
    let uti: Option<String> = non_empty(row.get(4)?);
    out
      .entry(row.get(0)?)
      .or_default()
      .push(attachment_kind(mime.as_deref(), uti.as_deref(), title.as_deref()));
  }
  Ok(out)
}

/// The attachment kinds of the given message ROWIDs.
pub(crate) fn attachment_kinds_for(
  conn: &Connection,
  rowids: &[i64],
) -> Result<HashMap<i64, Vec<&'static str>>, MessagesError> {
  if rowids.is_empty() {
    return Ok(HashMap::new());
  }
  let sql = format!(
    "SELECT maj.message_id, a.transfer_name, a.filename, a.mime_type, a.uti \
     FROM message_attachment_join maj JOIN attachment a ON a.ROWID = maj.attachment_id \
     WHERE COALESCE(a.hide_attachment, 0) = 0 AND maj.message_id IN ({})",
    placeholders(rowids.len())
  );
  let mut stmt = conn.prepare(&sql)?;
  let rows = stmt.query(params_from_iter(rowids.iter()))?;
  collect_kinds(rows)
}

fn collect_kinds(mut rows: rusqlite::Rows<'_>) -> Result<HashMap<i64, Vec<&'static str>>, MessagesError> {
  let mut out: HashMap<i64, Vec<&'static str>> = HashMap::new();
  while let Some(row) = rows.next()? {
    let transfer_name: Option<String> = non_empty(row.get(1)?);
    let filename: Option<String> = non_empty(row.get(2)?);
    let title = transfer_name.or_else(|| filename.as_deref().and_then(base_name));
    let mime: Option<String> = non_empty(row.get(3)?);
    let uti: Option<String> = non_empty(row.get(4)?);
    out
      .entry(row.get(0)?)
      .or_default()
      .push(attachment_kind(mime.as_deref(), uti.as_deref(), title.as_deref()));
  }
  Ok(out)
}

/// Whether a message's attachment kinds satisfy an `attachment_kind` filter (`any`, or one kind word).
pub(crate) fn kind_matches(kinds: Option<&Vec<&'static str>>, wanted: &str) -> bool {
  kinds.is_some_and(|kinds| !kinds.is_empty() && (wanted == "any" || kinds.contains(&wanted)))
}

pub(crate) fn base_name(path: &str) -> Option<String> {
  path
    .rsplit('/')
    .next()
    .filter(|name| !name.is_empty())
    .map(str::to_owned)
}

/// One tapback, folded: what a person shows on a message now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reaction {
  pub kind: &'static str,
  pub emoji: Option<String>,
  pub handle: Option<String>,
  pub from_me: bool,
}

struct ReactionRow {
  code: i64,
  target: String,
  handle: Option<String>,
  from_me: bool,
  emoji: Option<String>,
}

/// Folded reactions keyed by target message guid, for the given guids.
pub(crate) fn reactions_for(
  conn: &Connection,
  guids: &[&str],
) -> Result<HashMap<String, Vec<Reaction>>, MessagesError> {
  let mut targets: Vec<String> = Vec::with_capacity(guids.len() * (MAX_PARTS + 2));
  for guid in guids {
    targets.push((*guid).to_owned());
    targets.push(format!("bp:{guid}"));
    for part in 0..MAX_PARTS {
      targets.push(format!("p:{part}/{guid}"));
    }
  }
  let mut rows = Vec::new();
  // Chunks stay under SQLite's bound-parameter limit.
  for chunk in targets.chunks(900) {
    let sql = format!(
      "SELECT m.associated_message_type, m.associated_message_guid, h.id, m.is_from_me, m.associated_message_emoji, \
       m.text, m.attributedBody FROM message m LEFT JOIN handle h ON h.ROWID = m.handle_id \
       WHERE m.associated_message_guid IN ({}) \
       AND (m.associated_message_type BETWEEN 2000 AND 2006 OR m.associated_message_type BETWEEN 3000 AND 3006) \
       ORDER BY m.date, m.ROWID",
      placeholders(chunk.len())
    );
    let mut stmt = conn.prepare(&sql)?;
    let mut query = stmt.query(params_from_iter(chunk.iter()))?;
    while let Some(row) = query.next()? {
      let target: String = row.get(1)?;
      let text: Option<String> = row.get(5)?;
      let body: Option<Vec<u8>> = row.get(6)?;
      let emoji = non_empty(row.get(4)?).or_else(|| custom_emoji(&message_text(text.as_deref(), body.as_deref())));
      rows.push(ReactionRow {
        code: row.get::<_, Option<i64>>(0)?.unwrap_or(0),
        target: target_guid(&target).to_owned(),
        handle: non_empty(row.get(2)?),
        from_me: row.get::<_, Option<i64>>(3)?.unwrap_or(0) != 0,
        emoji,
      });
    }
  }
  Ok(fold(rows))
}

/// `p:<part>/<guid>` and `bp:<guid>` name a message (or one part of it) by guid.
pub(crate) fn target_guid(associated: &str) -> &str {
  if let Some(rest) = associated.strip_prefix("bp:") {
    return rest;
  }
  if associated.starts_with("p:")
    && let Some((_, guid)) = associated.split_once('/')
  {
    return guid;
  }
  associated
}

/// Each person shows at most one tapback per message: a later add replaces their earlier one, and a removal of the
/// tapback they show (any emoji reaction, for a removed emoji) takes it away. Rows come oldest first.
fn fold(rows: Vec<ReactionRow>) -> HashMap<String, Vec<Reaction>> {
  let mut out: HashMap<String, Vec<Reaction>> = HashMap::new();
  for row in rows {
    let removal = (3000..=3006).contains(&row.code);
    let Some(kind) = kind_name(if removal { row.code - 1000 } else { row.code }) else {
      continue;
    };
    let list = out.entry(row.target).or_default();
    let same_person =
      |reaction: &Reaction| reaction.from_me == row.from_me && (row.from_me || reaction.handle == row.handle);
    let position = list.iter().position(same_person);
    if removal {
      if let Some(index) = position
        && list[index].kind == kind
      {
        list.remove(index);
      }
      continue;
    }
    let reaction = Reaction {
      kind,
      emoji: if kind == "emoji" { row.emoji } else { None },
      handle: if row.from_me { None } else { row.handle },
      from_me: row.from_me,
    };
    match position {
      Some(index) => list[index] = reaction,
      None => list.push(reaction),
    }
  }
  out.retain(|_, list| !list.is_empty());
  out
}

fn kind_name(code: i64) -> Option<&'static str> {
  Some(match code {
    2000 => "love",
    2001 => "like",
    2002 => "dislike",
    2003 => "laugh",
    2004 => "emphasis",
    2005 => "question",
    2006 => "emoji",
    _ => return None,
  })
}

/// Emoji of an emoji reaction row without `associated_message_emoji`: its text reads `Reacted 🎉 to “…”`.
fn custom_emoji(text: &str) -> Option<String> {
  let rest = text.strip_prefix("Reacted ")?;
  let (emoji, _) = rest.split_once(" to ")?;
  (!emoji.is_empty()).then(|| emoji.to_owned())
}

#[cfg(test)]
mod tests {
  use super::{ReactionRow, fold, message_text, target_guid};

  fn row(code: i64, handle: Option<&str>, from_me: bool) -> ReactionRow {
    ReactionRow {
      code,
      target: "M1".into(),
      handle: handle.map(str::to_owned),
      from_me,
      emoji: (code == 2006).then(|| "🎉".to_owned()),
    }
  }

  #[test]
  fn folds_adds_replacements_and_removals() {
    let folded = fold(vec![
      row(2000, Some("+15555550101"), false),
      row(2001, Some("+15555550102"), false),
      row(2003, Some("+15555550101"), false),
      row(2001, None, true),
      row(3001, Some("+15555550102"), false),
      row(3000, None, true),
    ]);
    let list = &folded["M1"];
    assert_eq!(list.len(), 2);
    assert_eq!(
      (list[0].kind, list[0].handle.as_deref()),
      ("laugh", Some("+15555550101"))
    );
    assert_eq!((list[1].kind, list[1].from_me), ("like", true));
  }

  #[test]
  fn removing_every_tapback_drops_the_target() {
    let folded = fold(vec![
      row(2006, Some("+15555550101"), false),
      row(3006, Some("+15555550101"), false),
    ]);
    assert!(folded.is_empty());
    let kept = fold(vec![row(2006, Some("+15555550101"), false)]);
    assert_eq!(kept["M1"][0].emoji.as_deref(), Some("🎉"));
  }

  #[test]
  fn parses_targets() {
    assert_eq!(target_guid("p:0/ABC"), "ABC");
    assert_eq!(target_guid("p:2/ABC"), "ABC");
    assert_eq!(target_guid("bp:ABC"), "ABC");
    assert_eq!(target_guid("ABC"), "ABC");
  }

  #[test]
  fn prefers_text_and_drops_placeholders() {
    assert_eq!(message_text(Some("\u{FFFC}Look"), None), "Look");
    assert_eq!(message_text(Some(" "), Some(b"garbage")), "");
    let blob = crate::messages::typedstream::encode_for_tests("From the body");
    assert_eq!(message_text(None, Some(&blob)), "From the body");
  }
}
