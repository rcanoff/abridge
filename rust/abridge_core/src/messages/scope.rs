//! Per-agent chat scope: which chats can be selected, and the projection of one snapshot down to the selected ones.
//!
//! The snapshot identifies a chat by GUID, style, service, participants and recorded membership events (including
//! Recently Deleted). Group selections also expire when that identity disappears, even if it later returns.
//! A chat whose identity is incomplete or ambiguous has no ID. No message text is read here.

use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Write;
use std::path::Path;
use std::time::Instant;

use super::error::MessagesError;
use super::rows::VISIBLE;
use super::send::selected_service;
use super::store;
use crate::AgentResourceChoice;

mod revisions;
#[cfg(test)]
pub(super) use revisions::hold_markers;
pub(super) use revisions::{group_before_dispatch, observe, retire_live};

const GROUP_STYLE: i64 = 43;
const DIRECT_STYLE: i64 = 45;

/// ID characters added to labels that would otherwise be equal.
const LABEL_DIGEST_CHARS: usize = 8;

/// Fills the scope tables from `abridge_scope_chat`, then shadows each Messages table the provider reads. Unqualified
/// names resolve to the temporary schema first, so existing SQL sees only these rows. A message or attachment needs
/// exactly one owner: a second one, even a dangling row, could be a hidden chat. A message in Recently Deleted is out
/// whichever chat it was deleted from, and a file is in only when its message is listed with its files.
fn projection() -> String {
  format!(
    "
CREATE TEMP TABLE abridge_scope_message (id INTEGER PRIMARY KEY);
INSERT INTO temp.abridge_scope_message (id)
  SELECT m.ROWID FROM main.chat_message_join j JOIN main.message m ON m.ROWID = j.message_id
  WHERE j.chat_id IN (SELECT id FROM temp.abridge_scope_chat)
    AND (SELECT COUNT(*) FROM main.chat_message_join o WHERE o.message_id = j.message_id) = 1
    AND NOT EXISTS (SELECT 1 FROM main.chat_recoverable_message_join r WHERE r.message_id = j.message_id);
CREATE TEMP TABLE abridge_scope_attachment (id INTEGER PRIMARY KEY);
INSERT INTO temp.abridge_scope_attachment (id)
  SELECT a.ROWID FROM main.message_attachment_join j
    JOIN main.message m ON m.ROWID = j.message_id JOIN main.attachment a ON a.ROWID = j.attachment_id
  WHERE j.message_id IN (SELECT id FROM temp.abridge_scope_message)
    AND (SELECT COUNT(*) FROM main.message_attachment_join o WHERE o.attachment_id = j.attachment_id) = 1
    AND COALESCE(a.hide_attachment, 0) = 0 AND COALESCE(m.date_retracted, 0) = 0 AND {VISIBLE};
CREATE TEMP TABLE abridge_scope_handle (id INTEGER PRIMARY KEY);
INSERT INTO temp.abridge_scope_handle (id)
  SELECT h.ROWID FROM main.handle h WHERE h.ROWID IN (
    SELECT handle_id FROM main.chat_handle_join WHERE chat_id IN (SELECT id FROM temp.abridge_scope_chat)
    UNION SELECT m.handle_id FROM main.message m WHERE m.ROWID IN (SELECT id FROM temp.abridge_scope_message)
    UNION SELECT m.other_handle FROM main.message m
      WHERE m.ROWID IN (SELECT id FROM temp.abridge_scope_message) AND m.item_type = 1);
CREATE TEMP VIEW chat AS
  SELECT c.ROWID AS ROWID, c.* FROM main.chat c WHERE c.ROWID IN (SELECT id FROM temp.abridge_scope_chat);
CREATE TEMP VIEW chat_handle_join AS
  SELECT j.* FROM main.chat_handle_join j WHERE j.chat_id IN (SELECT id FROM temp.abridge_scope_chat);
CREATE TEMP VIEW handle AS
  SELECT h.ROWID AS ROWID, h.* FROM main.handle h WHERE h.ROWID IN (SELECT id FROM temp.abridge_scope_handle);
CREATE TEMP VIEW chat_message_join AS
  SELECT j.* FROM main.chat_message_join j WHERE j.message_id IN (SELECT id FROM temp.abridge_scope_message);
CREATE TEMP VIEW message AS
  SELECT m.ROWID AS ROWID, m.* FROM main.message m WHERE m.ROWID IN (SELECT id FROM temp.abridge_scope_message);
CREATE TEMP VIEW message_attachment_join AS
  SELECT j.* FROM main.message_attachment_join j
  WHERE j.attachment_id IN (SELECT id FROM temp.abridge_scope_attachment);
CREATE TEMP VIEW attachment AS
  SELECT a.ROWID AS ROWID, a.* FROM main.attachment a
  WHERE a.ROWID IN (SELECT id FROM temp.abridge_scope_attachment);
PRAGMA query_only=ON;
"
  )
}

/// A chat that can be selected: its whole identity is present and unique.
struct Conversation {
  rowid: i64,
  guid: String,
  id: String,
  name: Option<String>,
  style: i64,
  service: String,
  handles: BTreeSet<String>,
}

impl Conversation {
  fn title(&self) -> String {
    let handles = self.handles.iter().map(String::as_str).collect::<Vec<_>>().join(", ");
    let who = match &self.name {
      Some(name) => format!("{name} ({handles})"),
      None if self.style == GROUP_STYLE => format!("Group with {handles}"),
      None => handles,
    };
    format!("{who} · {}", self.service)
  }
}

/// A recorded membership change: event GUID, `item_type`, and `group_action_type`.
type Event = (String, i64, i64);

/// Values per chat ROWID. `None` marks a chat with a missing or blank value, which can never be selected.
type PerChat<T> = HashMap<i64, Option<BTreeSet<T>>>;

/// The chats Settings offers, by label. Local only: labels hold handles and group names.
pub(crate) fn settings_chats(path: &Path) -> Result<Vec<AgentResourceChoice>, MessagesError> {
  let mut choices: Vec<AgentResourceChoice> =
    store::with_read_transaction(path, false, |conn| revisions::current(path, conn, true, None))?
      .into_iter()
      .map(|chat| AgentResourceChoice {
        title: chat.title(),
        supports_selected_send: !chat.handles.is_empty() && selected_service(&chat.service).is_some(),
        id: chat.id,
      })
      .collect();
  let mut uses: HashMap<String, usize> = HashMap::new();
  for choice in &choices {
    *uses.entry(choice.title.clone()).or_default() += 1;
  }
  for choice in &mut choices {
    if uses.get(&choice.title).is_some_and(|count| *count > 1) {
      let digest = &choice.id[choice.id.len() - LABEL_DIGEST_CHARS..];
      choice.title = format!("{} · {digest}", choice.title);
    }
  }
  choices.sort_unstable_by(|left, right| left.title.cmp(&right.title));
  Ok(choices)
}

/// Limits every later read on this snapshot to the selected chats. Only the connection's in-memory temporary schema
/// changes; the store itself is open read-only.
pub(super) fn apply(
  path: &Path,
  conn: &Connection,
  chat_ids: &[String],
  deadline: Option<Instant>,
) -> Result<(), MessagesError> {
  let choices = if chat_ids.is_empty() {
    observe(path, conn, deadline)?;
    Vec::new()
  } else {
    revisions::current(path, conn, false, deadline)?
  };
  conn.execute_batch("PRAGMA query_only=OFF; CREATE TEMP TABLE abridge_scope_chat (id INTEGER PRIMARY KEY);")?;
  if !chat_ids.is_empty() {
    let selected: HashSet<&str> = chat_ids.iter().map(String::as_str).collect();
    let mut seed = conn.prepare("INSERT INTO temp.abridge_scope_chat (id) VALUES (?1)")?;
    for chat in choices {
      if selected.contains(chat.id.as_str()) {
        seed.execute([chat.rowid])?;
      }
    }
  }
  conn.execute_batch(&projection())?;
  Ok(())
}

fn conversations(conn: &Connection) -> Result<Vec<Conversation>, MessagesError> {
  let mut members = members(conn)?;
  let mut events = membership_events(conn)?;
  let mut stmt = conn.prepare("SELECT ROWID, guid, style, service_name, display_name FROM main.chat")?;
  let mut rows = stmt.query([])?;
  let mut guids: HashMap<String, usize> = HashMap::new();
  let mut found = Vec::new();
  while let Some(row) = rows.next()? {
    let Some(guid) = present(row.get(1)?) else { continue };
    // Counted before any other check: a twin that cannot be selected still makes the GUID ambiguous.
    *guids.entry(guid.clone()).or_default() += 1;
    let rowid: i64 = row.get(0)?;
    let style: Option<i64> = row.get(2)?;
    let (Some(style), Some(service), Some(Some(handles))) = (style, present(row.get(3)?), members.remove(&rowid))
    else {
      continue;
    };
    let Some(events) = events.remove(&rowid).unwrap_or_else(|| Some(BTreeSet::new())) else {
      continue;
    };
    // A direct chat has one other person; more is a contradiction, not a group.
    if style != GROUP_STYLE && (style != DIRECT_STYLE || handles.len() != 1) {
      continue;
    }
    let chat = Conversation {
      rowid,
      id: identifier(&guid, style, &service, &handles, &events),
      guid,
      name: present(row.get(4)?),
      style,
      service,
      handles,
    };
    found.push(chat);
  }
  Ok(
    found
      .into_iter()
      .filter(|chat| guids.get(&chat.guid) == Some(&1))
      .collect(),
  )
}

fn members(conn: &Connection) -> Result<PerChat<String>, MessagesError> {
  let mut stmt = conn.prepare(
    "SELECT j.chat_id, h.id FROM main.chat_handle_join j LEFT JOIN main.handle h ON h.ROWID = j.handle_id \
     WHERE j.chat_id IS NOT NULL",
  )?;
  let mut rows = stmt.query([])?;
  let mut out = PerChat::new();
  while let Some(row) = rows.next()? {
    record(&mut out, row.get(0)?, present(row.get(1)?));
  }
  Ok(out)
}

/// People added, removed, or gone; a rename or a photo change is not membership. Events in Recently Deleted count, so
/// deleting one keeps the chat's ID.
fn membership_events(conn: &Connection) -> Result<PerChat<Event>, MessagesError> {
  // CROSS JOIN keeps `message` outermost, and the first two terms let SQLite use Messages' partial index on events.
  let events = |join: &str| {
    format!(
      "SELECT j.chat_id, m.guid, m.item_type, COALESCE(m.group_action_type, 0) \
       FROM main.message m CROSS JOIN main.{join} j ON j.message_id = m.ROWID \
       WHERE m.item_type != 0 AND m.item_type != 5 \
         AND (m.item_type = 1 OR (m.item_type = 3 AND COALESCE(m.group_action_type, 0) = 0)) \
         AND j.chat_id IS NOT NULL"
    )
  };
  let mut stmt = conn.prepare(&format!(
    "{} UNION ALL {}",
    events("chat_message_join"),
    events("chat_recoverable_message_join")
  ))?;
  let mut rows = stmt.query([])?;
  let mut out = PerChat::new();
  while let Some(row) = rows.next()? {
    let (item_type, action) = (row.get(2)?, row.get(3)?);
    let event = present(row.get(1)?).map(|guid| (guid, item_type, action));
    record(&mut out, row.get(0)?, event);
  }
  Ok(out)
}

fn record<T: Ord>(chats: &mut PerChat<T>, chat: i64, value: Option<T>) {
  let entry = chats.entry(chat).or_insert_with(|| Some(BTreeSet::new()));
  match value {
    Some(value) => {
      if let Some(values) = entry {
        values.insert(value);
      }
    }
    None => *entry = None,
  }
}

fn present(value: Option<String>) -> Option<String> {
  value.filter(|text| !text.trim().is_empty())
}

/// Every part is length-framed and every list counted, so two different identities never hash the same bytes.
fn identifier(guid: &str, style: i64, service: &str, handles: &BTreeSet<String>, events: &BTreeSet<Event>) -> String {
  let mut hash = Sha256::new();
  let mut frame = |bytes: &[u8]| {
    hash.update((bytes.len() as u64).to_be_bytes());
    hash.update(bytes);
  };
  frame(guid.as_bytes());
  frame(&style.to_be_bytes());
  frame(service.as_bytes());
  frame(&(handles.len() as u64).to_be_bytes());
  for handle in handles {
    frame(handle.as_bytes());
  }
  frame(&(events.len() as u64).to_be_bytes());
  for (event, item_type, action) in events {
    frame(event.as_bytes());
    frame(&item_type.to_be_bytes());
    frame(&action.to_be_bytes());
  }
  selection_id(hash)
}

fn selection_id(hash: Sha256) -> String {
  let mut id = String::from("chat-v1-");
  for byte in hash.finalize() {
    // Writing to a String cannot fail.
    let _ = write!(id, "{byte:02x}");
  }
  id
}

#[cfg(test)]
mod tests {
  use rusqlite::{Connection, params};
  use serde_json::{Value, json};

  use super::settings_chats;
  use crate::config::{ProviderRequest, ProviderResponse};
  use crate::messages::fixture::{
    AVERY, CASEY, DIRECT, Fixture, GROUP, JORDAN, Msg, RILEY, SMS, insert_attachment, insert_message, sample_store,
  };
  use crate::messages::store::with_scoped_snapshot;
  use crate::messages::{Context, call_with_store};
  use crate::providers::ProviderBridge;

  const CHATS: &str = "SELECT guid FROM chat ORDER BY ROWID";
  const MESSAGES: &str = "SELECT guid FROM message ORDER BY ROWID";
  const HANDLES: &str = "SELECT id FROM handle ORDER BY id";
  const ATTACHMENTS: &str = "SELECT guid FROM attachment ORDER BY guid";

  /// The ID of the one choice whose title starts with `prefix`.
  fn grant(store: &Fixture, prefix: &str) -> Vec<String> {
    let ids: Vec<String> = settings_chats(&store.path)
      .expect("choices")
      .into_iter()
      .filter(|choice| choice.title.starts_with(prefix))
      .map(|choice| choice.id)
      .collect();
    assert_eq!(ids.len(), 1, "choices starting with {prefix}");
    ids
  }

  fn read(store: &Fixture, ids: Option<&[String]>, sql: &str) -> Vec<String> {
    with_scoped_snapshot(&store.path, ids, |conn| {
      let mut stmt = conn.prepare(sql)?;
      let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
      Ok(rows.collect::<rusqlite::Result<_>>()?)
    })
    .expect("scoped read")
  }

  /// A connection that may leave the dangling rows these tests need.
  fn unchecked(store: &Fixture) -> Connection {
    let conn = store.connection();
    conn.execute_batch("PRAGMA foreign_keys=OFF").expect("foreign keys off");
    conn
  }

  fn change(store: &Fixture, sql: &str) {
    unchecked(store).execute_batch(sql).expect("change fixture");
  }

  fn group_event(store: &Fixture, guid: &str, item_type: i64, group_action: i64) {
    insert_message(
      &store.connection(),
      &Msg {
        guid,
        chat: 2,
        handle: 1,
        minute: 40,
        item_type,
        group_action,
        other_handle: if item_type == 1 { 3 } else { 0 },
        ..Msg::default()
      },
    );
  }

  #[test]
  fn choices_carry_labels_and_opaque_ids() {
    let store = sample_store();
    let choices = settings_chats(&store.path).expect("choices");
    let titles: Vec<&str> = choices.iter().map(|choice| choice.title.as_str()).collect();
    assert_eq!(
      titles,
      vec![
        "+15555550101 · iMessage",
        "+15555550103 · SMS",
        "Trip Crew (+15555550101, +15555550104, rbrooks@example.com) · iMessage",
      ]
    );
    for choice in &choices {
      let digest = choice.id.strip_prefix("chat-v1-").expect("versioned id");
      assert_eq!(digest.len(), 64);
      assert!(digest.bytes().all(|byte| byte.is_ascii_hexdigit()));
    }
  }

  #[test]
  fn equal_labels_are_told_apart() {
    let store = sample_store();
    change(
      &store,
      "INSERT INTO chat (guid, style, service_name, display_name) VALUES ('iMessage;+;chat2', 43, 'iMessage', 'Trip Crew'); \
       INSERT INTO chat_handle_join (chat_id, handle_id) SELECT 4, handle_id FROM chat_handle_join WHERE chat_id = 2;",
    );
    let mut titles: Vec<String> = settings_chats(&store.path)
      .expect("choices")
      .into_iter()
      .map(|choice| choice.title)
      .filter(|title| title.starts_with("Trip Crew"))
      .collect();
    titles.dedup();
    assert_eq!(titles.len(), 2);
  }

  #[test]
  fn every_table_shows_only_the_selected_chat() {
    let store = sample_store();
    let direct = grant(&store, JORDAN);
    let ids = Some(direct.as_slice());
    assert_eq!(read(&store, ids, CHATS), [DIRECT]);
    let messages = read(&store, ids, MESSAGES);
    assert_eq!(messages.len(), 10);
    assert!(messages.iter().all(|guid| guid.starts_with("M-")));
    assert_eq!(read(&store, ids, HANDLES), [JORDAN]);
    assert_eq!(read(&store, ids, ATTACHMENTS), ["A-PHOTO"]);
    for (table, column) in [
      ("chat_message_join", "chat_id"),
      ("chat_handle_join", "chat_id"),
      (
        "message_attachment_join",
        "(SELECT guid FROM main.message WHERE ROWID = message_id)",
      ),
    ] {
      let owners = read(
        &store,
        ids,
        &format!("SELECT DISTINCT CAST({column} AS TEXT) FROM {table}"),
      );
      let expected = if table == "message_attachment_join" {
        "M-008"
      } else {
        "1"
      };
      assert_eq!(owners, [expected], "{table}");
    }

    let mut both = grant(&store, "Trip Crew");
    assert_eq!(read(&store, Some(&both), HANDLES), [JORDAN, AVERY, RILEY]);
    both.extend(direct);
    assert_eq!(read(&store, Some(&both), CHATS), [DIRECT, GROUP]);
  }

  #[test]
  fn a_visible_message_keeps_its_sender_handle() {
    let store = sample_store();
    let ids = grant(&store, JORDAN);
    insert_message(
      &store.connection(),
      &Msg {
        guid: "M-FORMER",
        chat: 1,
        handle: 4,
        text: Some("Sent before leaving"),
        minute: 50,
        ..Msg::default()
      },
    );
    assert_eq!(read(&store, Some(&ids), HANDLES), [JORDAN, AVERY]);
  }

  #[test]
  fn a_message_without_a_handle_exposes_no_other_handle() {
    let store = sample_store();
    let ids = grant(&store, JORDAN);
    change(
      &store,
      "UPDATE message SET handle_id = NULL, other_handle = 3 WHERE guid = 'M-001'",
    );
    assert_eq!(read(&store, Some(&ids), HANDLES), [JORDAN]);
  }

  #[test]
  fn no_selection_reads_the_store_itself() {
    let store = sample_store();
    assert_eq!(read(&store, None, CHATS), [DIRECT, GROUP, SMS]);
    assert!(read(&store, None, "SELECT name FROM sqlite_temp_master").is_empty());
  }

  #[test]
  fn empty_and_unknown_selections_show_nothing() {
    let store = sample_store();
    for ids in [vec![], vec!["chat-v1-gone".to_owned()], vec![DIRECT.to_owned()]] {
      for sql in [CHATS, MESSAGES, HANDLES, ATTACHMENTS] {
        assert!(read(&store, Some(&ids), sql).is_empty(), "{ids:?} {sql}");
      }
    }
  }

  #[test]
  fn a_duplicated_guid_matches_nothing() {
    let store = sample_store();
    let ids = grant(&store, JORDAN);
    // The twin has no members, so it could never be selected itself.
    change(
      &store,
      &format!(
        "CREATE TABLE copy AS SELECT * FROM chat; DROP TABLE chat; ALTER TABLE copy RENAME TO chat; \
         INSERT INTO chat (ROWID, guid, style, service_name) VALUES (9, '{DIRECT}', 45, 'iMessage');"
      ),
    );
    assert!(read(&store, Some(&ids), CHATS).is_empty());
    assert_eq!(settings_chats(&store.path).expect("choices").len(), 2);
  }

  #[test]
  fn incomplete_or_changed_identity_matches_nothing() {
    for sql in [
      "INSERT INTO chat_handle_join (chat_id, handle_id) VALUES (1, 999)",
      "UPDATE handle SET id = ' ' WHERE ROWID = 1",
      "DELETE FROM chat_handle_join WHERE chat_id = 1",
      "INSERT INTO chat_handle_join (chat_id, handle_id) VALUES (1, 2)",
      "UPDATE chat SET service_name = NULL WHERE ROWID = 1",
      "UPDATE chat SET style = NULL WHERE ROWID = 1",
      "UPDATE chat SET guid = ' ' WHERE ROWID = 1",
    ] {
      let store = sample_store();
      let ids = grant(&store, JORDAN);
      change(&store, sql);
      assert!(read(&store, Some(&ids), CHATS).is_empty(), "{sql}");
      let choices = settings_chats(&store.path).expect("choices");
      assert!(
        choices.iter().all(|choice| !choice.title.ends_with("0101 · iMessage")),
        "{sql}"
      );
    }
    for sql in [
      "UPDATE handle SET id = '+15555550199' WHERE ROWID = 1",
      "UPDATE chat SET service_name = 'SMS' WHERE ROWID = 1",
      "UPDATE chat SET style = 43 WHERE ROWID = 1",
      "UPDATE chat SET guid = 'iMessage;-;other' WHERE ROWID = 1",
    ] {
      let store = sample_store();
      let ids = grant(&store, JORDAN);
      change(&store, sql);
      assert!(read(&store, Some(&ids), CHATS).is_empty(), "{sql}");
      assert_eq!(settings_chats(&store.path).expect("choices").len(), 3, "{sql}");
    }
  }

  #[test]
  fn restored_membership_needs_a_new_selection() {
    let store = sample_store();
    let ids = grant(&store, "Trip Crew");
    change(
      &store,
      "INSERT INTO chat_handle_join (chat_id, handle_id) VALUES (2, 3)",
    );
    group_event(&store, "G-ADD", 1, 0);
    assert!(read(&store, Some(&ids), CHATS).is_empty());
    change(
      &store,
      "DELETE FROM chat_handle_join WHERE chat_id = 2 AND handle_id = 3",
    );
    group_event(&store, "G-REMOVE", 1, 1);
    assert!(read(&store, Some(&ids), CHATS).is_empty());

    let renewed = grant(&store, "Trip Crew");
    assert_eq!(read(&store, Some(&renewed), CHATS), [GROUP]);
    // The person the events name stays readable with them.
    assert!(read(&store, Some(&renewed), HANDLES).contains(&CASEY.to_owned()));
    group_event(&store, "G-LEFT", 3, 0);
    assert!(read(&store, Some(&renewed), CHATS).is_empty());
  }

  #[test]
  fn renames_and_photos_keep_a_selection() {
    let store = sample_store();
    let ids = grant(&store, "Trip Crew");
    change(&store, "UPDATE chat SET display_name = 'Cabin' WHERE ROWID = 2");
    group_event(&store, "G-RENAME", 2, 0);
    group_event(&store, "G-PHOTO", 3, 1);
    group_event(&store, "G-NO-PHOTO", 3, 2);
    assert_eq!(read(&store, Some(&ids), CHATS), [GROUP]);
    assert_eq!(grant(&store, "Cabin"), ids);
  }

  #[test]
  fn ambiguous_and_dangling_joins_are_hidden() {
    let store = sample_store();
    let ids = grant(&store, JORDAN);
    let conn = unchecked(&store);
    let rowid = |guid: &str| -> i64 {
      conn
        .query_row("SELECT ROWID FROM message WHERE guid = ?1", params![guid], |row| {
          row.get(0)
        })
        .expect("message")
    };
    insert_attachment(&conn, rowid("M-001"), "A-SHARED", "/tmp/a", "a", None);
    insert_attachment(&conn, 9999, "A-ORPHAN", "/tmp/b", "b", None);
    conn
      .execute(
        "INSERT INTO message_attachment_join (message_id, attachment_id) \
         SELECT ?1, ROWID FROM attachment WHERE guid = 'A-SHARED'",
        params![rowid("S-001")],
      )
      .expect("share attachment");
    for (chat, message) in [(3, rowid("M-002")), (77, rowid("M-005")), (1, 9999)] {
      conn
        .execute(
          "INSERT INTO chat_message_join (chat_id, message_id) VALUES (?1, ?2)",
          params![chat, message],
        )
        .expect("join");
    }
    let messages = read(&store, Some(&ids), MESSAGES);
    assert_eq!(messages.len(), 8);
    assert!(!messages.iter().any(|guid| guid == "M-002" || guid == "M-005"));
    let joins = read(
      &store,
      Some(&ids),
      "SELECT CAST(message_id AS TEXT) FROM chat_message_join",
    );
    assert_eq!(joins.len(), 8);
    assert_eq!(read(&store, Some(&ids), ATTACHMENTS), ["A-PHOTO"]);
    let files = read(
      &store,
      Some(&ids),
      "SELECT CAST(message_id AS TEXT) FROM message_attachment_join",
    );
    assert_eq!(files, [rowid("M-008").to_string()]);
  }

  /// Records `guid` as deleted from `chat`, as Messages does for Recently Deleted; its live rows stay.
  fn recover_from(store: &Fixture, guid: &str, chat: i64) {
    unchecked(store)
      .execute(
        "INSERT INTO chat_recoverable_message_join (chat_id, message_id, delete_date) \
         SELECT ?2, ROWID, 1 FROM message WHERE guid = ?1",
        params![guid, chat],
      )
      .expect("recoverable row");
  }

  fn drop_live_rows(store: &Fixture, guid: &str) {
    unchecked(store)
      .execute(
        "DELETE FROM chat_message_join WHERE message_id = (SELECT ROWID FROM message WHERE guid = ?1)",
        params![guid],
      )
      .expect("drop live rows");
  }

  #[test]
  fn recoverable_messages_are_hidden() {
    let store = sample_store();
    let mut ids = grant(&store, JORDAN);
    recover_from(&store, "M-001", 3);
    recover_from(&store, "M-002", 1);
    recover_from(&store, "M-005", 77);
    recover_from(&store, "M-008", 1);
    drop_live_rows(&store, "M-008");
    let joined =
      "SELECT m.guid FROM chat_message_join j JOIN main.message m ON m.ROWID = j.message_id ORDER BY m.ROWID";
    let kept = ["M-003", "M-004", "M-004R", "M-006", "M-007", "M-009"];
    assert_eq!(read(&store, Some(&ids), MESSAGES), kept);
    assert_eq!(read(&store, Some(&ids), joined), kept);
    assert!(read(&store, Some(&ids), ATTACHMENTS).is_empty());

    // Selecting the other owner too does not bring the message back.
    ids.extend(grant(&store, CASEY));
    assert!(!read(&store, Some(&ids), MESSAGES).contains(&"M-001".to_owned()));
  }

  #[test]
  fn deleting_a_membership_event_keeps_a_selection() {
    let store = sample_store();
    let ids = grant(&store, "Trip Crew");
    recover_from(&store, "G-002", 2);
    assert_eq!(grant(&store, "Trip Crew"), ids, "in both lists");
    drop_live_rows(&store, "G-002");
    assert_eq!(grant(&store, "Trip Crew"), ids, "only recoverable");
    assert_eq!(read(&store, Some(&ids), CHATS), [GROUP]);
    assert!(!read(&store, Some(&ids), MESSAGES).contains(&"G-002".to_owned()));
  }

  #[test]
  fn choices_say_whether_a_selected_send_works() {
    for (service, can_send) in [("iMessage", true), ("SMS", true), ("RCS", true), ("Jabber", false)] {
      let store = sample_store();
      store
        .connection()
        .execute("UPDATE chat SET service_name = ?1 WHERE ROWID = 1", params![service])
        .expect("set service");
      let choice = settings_chats(&store.path)
        .expect("choices")
        .into_iter()
        .find(|choice| choice.title == format!("{JORDAN} · {service}"))
        .expect("selectable chat");
      assert_eq!(choice.supports_selected_send, can_send, "{service}");
      assert_eq!(read(&store, Some(&[choice.id]), CHATS), [DIRECT], "{service}");
    }
  }

  #[test]
  fn a_deleted_membership_change_needs_a_new_selection() {
    let store = sample_store();
    let ids = grant(&store, "Trip Crew");
    group_event(&store, "G-REMOVE", 1, 1);
    recover_from(&store, "G-REMOVE", 2);
    drop_live_rows(&store, "G-REMOVE");
    assert!(read(&store, Some(&ids), CHATS).is_empty());
  }

  #[test]
  fn purging_a_membership_event_cannot_restore_an_old_selection() {
    for observer in ["settings", "selected", "all"] {
      let store = sample_store();
      let group = grant(&store, "Trip Crew");
      let direct = grant(&store, JORDAN);
      group_event(&store, "G-EXPIRED", 1, 0);
      recover_from(&store, "G-EXPIRED", 2);
      drop_live_rows(&store, "G-EXPIRED");
      match observer {
        "settings" => assert_ne!(grant(&store, "Trip Crew"), group),
        "all" => assert!(read(&store, None, CHATS).contains(&GROUP.to_owned())),
        _ => assert!(read(&store, Some(&group), CHATS).is_empty()),
      }
      change(
        &store,
        "DELETE FROM chat_recoverable_message_join WHERE message_id IN \
         (SELECT ROWID FROM message WHERE guid = 'G-EXPIRED'); DELETE FROM message WHERE guid = 'G-EXPIRED'",
      );
      assert!(read(&store, Some(&group), CHATS).is_empty());
      assert_eq!(read(&store, Some(&direct), CHATS), [DIRECT]);
      let renewed = grant(&store, "Trip Crew");
      assert_ne!(group, renewed);
      assert_eq!(read(&store, Some(&renewed), CHATS), [GROUP]);
      assert!(read(&store, Some(&group), CHATS).is_empty());
    }
  }

  #[test]
  fn a_changed_participant_set_stays_revoked_without_any_retained_event() {
    let store = sample_store();
    let old = grant(&store, "Trip Crew");
    change(
      &store,
      "INSERT INTO chat_handle_join (chat_id, handle_id) VALUES (2, 3)",
    );
    let interim = grant(&store, "Trip Crew");
    change(
      &store,
      "DELETE FROM chat_handle_join WHERE chat_id = 2 AND handle_id = 3",
    );
    assert!(read(&store, Some(&old), CHATS).is_empty());
    assert!(read(&store, Some(&interim), CHATS).is_empty());
    let fresh = grant(&store, "Trip Crew");
    assert_eq!(read(&store, Some(&fresh), CHATS), [GROUP]);
  }

  #[test]
  fn an_unrestricted_reader_retires_another_agents_changed_membership() {
    let store = sample_store();
    let group = grant(&store, "Trip Crew");
    let direct = grant(&store, JORDAN);
    change(
      &store,
      "INSERT INTO chat_handle_join (chat_id, handle_id) VALUES (2, 3)",
    );
    let participants = read(
      &store,
      None,
      "SELECT id FROM handle JOIN chat_handle_join ON handle.ROWID=handle_id WHERE chat_id=2",
    );
    assert!(participants.iter().any(|id| id == CASEY));
    change(&store, "DELETE FROM chat_handle_join WHERE chat_id=2 AND handle_id=3");
    assert!(read(&store, Some(&group), CHATS).is_empty());
    assert_eq!(read(&store, Some(&direct), CHATS), [DIRECT]);
    assert_ne!(grant(&store, "Trip Crew"), group);
  }

  struct NoVision;

  impl ProviderBridge for NoVision {
    fn call_provider(&self, _request: ProviderRequest) -> ProviderResponse {
      panic!("a hidden attachment reached Vision");
    }
  }

  #[test]
  fn files_without_a_visible_message_are_missing() {
    for sql in [
      "UPDATE attachment SET hide_attachment = 1 WHERE guid = 'A-PHOTO'",
      "UPDATE message SET associated_message_type = 2000 WHERE guid = 'M-008'",
      "UPDATE message SET item_type = 4 WHERE guid = 'M-008'",
      "UPDATE message SET date_retracted = 1 WHERE guid = 'M-008'",
      "INSERT INTO chat_recoverable_message_join (chat_id, message_id, delete_date) \
       SELECT 1, ROWID, 1 FROM message WHERE guid = 'M-008'",
    ] {
      let store = sample_store();
      let ids = grant(&store, JORDAN);
      change(&store, sql);
      assert!(read(&store, Some(&ids), ATTACHMENTS).is_empty(), "{sql}");
      let joins = "SELECT CAST(message_id AS TEXT) FROM message_attachment_join";
      assert!(read(&store, Some(&ids), joins).is_empty(), "{sql}");
      let ctx = Context {
        provider: Some(&NoVision),
        vision: true,
        chat_ids: Some(&ids),
        ..Context::store_only()
      };
      for (option, value) in [("format", "original"), ("format", "image"), ("text_source", "vision")] {
        let get = |identifier: &str| {
          let mut arguments = json!({ "attachment_identifier": identifier });
          arguments[option] = value.into();
          call_with_store(&store.path, "get_attachment", &arguments, &ctx).map(|output| output.payload)
        };
        let hidden = get("A-PHOTO");
        assert_eq!(hidden, get("A-NONE"), "{sql} {value}");
        assert_eq!(
          hidden.map_err(|error| error.code),
          Err("attachment_not_found"),
          "{sql} {value}"
        );
      }
    }
  }

  #[test]
  fn an_unset_hide_flag_keeps_a_file() {
    let store = sample_store();
    let ids = grant(&store, JORDAN);
    change(&store, "UPDATE attachment SET hide_attachment = NULL");
    assert_eq!(read(&store, Some(&ids), ATTACHMENTS), ["A-PHOTO"]);
  }

  #[test]
  fn a_reply_names_only_a_listed_message() {
    let store = sample_store();
    let ids = grant(&store, JORDAN);
    let conn = store.connection();
    insert_message(
      &conn,
      &Msg {
        guid: "M-BOOKKEEPING",
        chat: 1,
        handle: 1,
        minute: 40,
        item_type: 4,
        ..Msg::default()
      },
    );
    recover_from(&store, "M-001", 1);
    // An unsent message is still listed, marked unsent, so a reply may name it.
    let cases = [
      ("R-REACTION", "M-003", None),
      ("R-BOOKKEEPING", "M-BOOKKEEPING", None),
      ("R-RECOVERABLE", "M-001", None),
      ("R-UNSENT", "M-007", Some("M-007")),
      ("R-MESSAGE", "M-002", Some("M-002")),
    ];
    for (guid, target, _) in cases {
      insert_message(
        &conn,
        &Msg {
          guid,
          chat: 1,
          handle: 1,
          text: Some("Replying"),
          thread_originator: Some(target),
          minute: 41,
          ..Msg::default()
        },
      );
    }
    let ctx = Context {
      chat_ids: Some(&ids),
      ..Context::store_only()
    };
    let listed = call_with_store(
      &store.path,
      "list_messages",
      &json!({ "chat_identifier": DIRECT }),
      &ctx,
    )
    .expect("list messages")
    .payload;
    let messages = listed["messages"].as_array().expect("messages");
    let find = |guid: &str| {
      messages
        .iter()
        .find(|message| message["message_identifier"] == guid)
        .unwrap_or_else(|| panic!("{guid} missing"))
    };
    for (guid, _, expected) in cases {
      assert_eq!(find(guid).get("reply_to").and_then(Value::as_str), expected, "{guid}");
    }
    assert_eq!(find("M-007")["unsent"], true);
  }

  #[test]
  fn a_scoped_read_cannot_write_or_widen_itself() {
    let store = sample_store();
    let ids = grant(&store, JORDAN);
    with_scoped_snapshot(&store.path, Some(&ids), |conn| {
      for sql in [
        "DELETE FROM main.message",
        "INSERT INTO temp.abridge_scope_chat (id) VALUES (2)",
        "DROP VIEW temp.chat",
      ] {
        assert!(conn.execute_batch(sql).is_err(), "{sql}");
      }
      let temp_store: i64 = conn.query_row("PRAGMA temp_store", [], |row| row.get(0))?;
      assert_eq!(temp_store, 2);
      Ok(())
    })
    .expect("scoped read");
  }
}
