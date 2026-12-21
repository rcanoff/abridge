//! `chat.db` fixtures in temporary homes, built from the real Messages schema (tables and indexes; the triggers
//! call functions only Messages registers). Made-up people only. Never opens the real store or runs osascript.

use rusqlite::{Connection, params};
use std::path::{Path, PathBuf};

use super::typedstream::encode_for_tests;

const SCHEMA: &str = include_str!("fixture_schema.sql");

/// Apple nanoseconds of 2026-11-01T00:00:00Z.
pub(crate) const BASE: i64 = 815_184_000 * 1_000_000_000;

pub(crate) const JORDAN: &str = "+15555550101";
pub(crate) const RILEY: &str = "rbrooks@example.com";
pub(crate) const CASEY: &str = "+15555550103";
pub(crate) const AVERY: &str = "+15555550104";

pub(crate) const DIRECT: &str = "iMessage;-;+15555550101";
pub(crate) const GROUP: &str = "iMessage;+;chat100200300";
pub(crate) const SMS: &str = "SMS;-;+15555550103";

/// A JPEG header: enough for MIME sniffing, too small to need a rendition.
pub(crate) const JPEG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00];
pub(crate) const PACKING_LIST: &str = "Packing list\n- boots\n- headlamp\n";

pub(crate) fn at(minutes: i64) -> i64 {
  BASE + minutes * 60 * 1_000_000_000
}

pub(crate) struct Fixture {
  _home: tempfile::TempDir,
  pub path: PathBuf,
}

impl Fixture {
  pub(crate) fn connection(&self) -> Connection {
    Connection::open(&self.path).expect("open fixture")
  }
}

#[derive(Default)]
pub(crate) struct Msg<'a> {
  pub guid: &'a str,
  pub chat: i64,
  pub handle: i64,
  pub text: Option<&'a str>,
  pub body: Option<Vec<u8>>,
  pub minute: i64,
  pub from_me: bool,
  pub read: bool,
  pub service: &'a str,
  pub associated_type: i64,
  pub associated_guid: Option<&'a str>,
  pub associated_emoji: Option<&'a str>,
  pub thread_originator: Option<&'a str>,
  pub edited: bool,
  pub retracted: bool,
  pub error: i64,
  pub delivered: bool,
  pub read_by_them: bool,
  /// An outgoing row Messages has not marked sent yet.
  pub pending: bool,
  pub item_type: i64,
  pub group_action: i64,
  pub other_handle: i64,
  pub group_title: Option<&'a str>,
}

pub(crate) fn insert_message(conn: &Connection, msg: &Msg<'_>) -> i64 {
  let date = at(msg.minute);
  conn
    .execute(
      "INSERT INTO message (guid, text, attributedBody, handle_id, service, date, date_read, date_delivered, \
       is_from_me, is_read, is_sent, is_delivered, is_finished, error, associated_message_type, \
       associated_message_guid, associated_message_emoji, thread_originator_guid, date_edited, date_retracted, \
       item_type, group_action_type, other_handle, group_title) \
       VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 1, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23)",
      params![
        msg.guid,
        msg.text,
        msg.body,
        if msg.from_me { 0 } else { msg.handle },
        if msg.service.is_empty() { "iMessage" } else { msg.service },
        date,
        if msg.read_by_them { date + 1 } else { 0 },
        if msg.delivered { date + 1 } else { 0 },
        msg.from_me,
        msg.read || msg.from_me,
        msg.from_me && msg.error == 0 && !msg.pending,
        msg.delivered,
        msg.error,
        msg.associated_type,
        msg.associated_guid,
        msg.associated_emoji,
        msg.thread_originator,
        if msg.edited { date + 2 } else { 0 },
        if msg.retracted { date + 3 } else { 0 },
        msg.item_type,
        msg.group_action,
        msg.other_handle,
        msg.group_title,
      ],
    )
    .expect("insert message");
  let rowid = conn.last_insert_rowid();
  conn
    .execute(
      "INSERT INTO chat_message_join (chat_id, message_id, message_date) VALUES (?1, ?2, ?3)",
      params![msg.chat, rowid, date],
    )
    .expect("join message");
  rowid
}

pub(super) fn insert_attachment(
  conn: &Connection,
  message: i64,
  guid: &str,
  filename: &str,
  name: &str,
  mime: Option<&str>,
) {
  conn
    .execute(
      "INSERT INTO attachment (guid, original_guid, filename, transfer_name, mime_type, total_bytes, transfer_state) \
       VALUES (?1, ?1, ?2, ?3, ?4, 42, 5)",
      params![guid, filename, name, mime],
    )
    .expect("insert attachment");
  let attachment = conn.last_insert_rowid();
  conn
    .execute(
      "INSERT INTO message_attachment_join (message_id, attachment_id) VALUES (?1, ?2)",
      params![message, attachment],
    )
    .expect("join attachment");
}

fn write_file(home: &Path, relative: &str, bytes: &[u8]) {
  let path = home.join(relative);
  std::fs::create_dir_all(path.parent().expect("parent")).expect("attachment dir");
  std::fs::write(path, bytes).expect("attachment file");
}

/// A Messages store with a direct iMessage chat, a named group, and an SMS chat.
pub(crate) fn sample_store() -> Fixture {
  let home = tempfile::tempdir().expect("temp home");
  let dir = home.path().join("Library/Messages");
  std::fs::create_dir_all(&dir).expect("messages dir");
  let path = dir.join("chat.db");
  let conn = Connection::open(&path).expect("create fixture");
  conn.execute_batch(SCHEMA).expect("schema");
  for (handle, service) in [
    (JORDAN, "iMessage"),
    (RILEY, "iMessage"),
    (CASEY, "SMS"),
    (AVERY, "iMessage"),
  ] {
    conn
      .execute(
        "INSERT INTO handle (id, service) VALUES (?1, ?2)",
        params![handle, service],
      )
      .expect("handle");
  }
  for (guid, style, service, name, handles) in [
    (DIRECT, 45, "iMessage", None, vec![1]),
    (GROUP, 43, "iMessage", Some("Trip Crew"), vec![1, 2, 4]),
    (SMS, 45, "SMS", None, vec![3]),
  ] {
    conn
      .execute(
        "INSERT INTO chat (guid, style, service_name, display_name, chat_identifier) VALUES (?1, ?2, ?3, ?4, ?1)",
        params![guid, style, service, name],
      )
      .expect("chat");
    let chat = conn.last_insert_rowid();
    for handle in handles {
      conn
        .execute(
          "INSERT INTO chat_handle_join (chat_id, handle_id) VALUES (?1, ?2)",
          params![chat, handle],
        )
        .expect("chat handle");
    }
  }
  let direct = |guid, minute| Msg {
    guid,
    chat: 1,
    handle: 1,
    minute,
    ..Msg::default()
  };
  insert_message(
    &conn,
    &Msg {
      text: Some("Are we still on for dinner on Friday?"),
      read: true,
      ..direct("M-001", 0)
    },
  );
  insert_message(
    &conn,
    &Msg {
      body: Some(encode_for_tests("Yes! The ramen place at 7")),
      from_me: true,
      delivered: true,
      read_by_them: true,
      ..direct("M-002", 1)
    },
  );
  insert_message(
    &conn,
    &Msg {
      text: Some("Loved “Yes! The ramen place at 7”"),
      associated_type: 2000,
      associated_guid: Some("p:0/M-002"),
      read: true,
      ..direct("M-003", 2)
    },
  );
  insert_message(
    &conn,
    &Msg {
      text: Some("Liked “Are we still on for dinner on Friday?”"),
      associated_type: 2001,
      associated_guid: Some("p:0/M-001"),
      from_me: true,
      ..direct("M-004", 3)
    },
  );
  insert_message(
    &conn,
    &Msg {
      text: Some("Removed a like from “Are we still on for dinner on Friday?”"),
      associated_type: 3001,
      associated_guid: Some("p:0/M-001"),
      from_me: true,
      ..direct("M-004R", 4)
    },
  );
  insert_message(
    &conn,
    &Msg {
      text: Some("Perfect, I'll book it"),
      thread_originator: Some("M-002"),
      ..direct("M-005", 5)
    },
  );
  insert_message(
    &conn,
    &Msg {
      text: Some("See you there"),
      from_me: true,
      edited: true,
      delivered: true,
      ..direct("M-006", 6)
    },
  );
  insert_message(
    &conn,
    &Msg {
      from_me: true,
      retracted: true,
      ..direct("M-007", 7)
    },
  );
  let photo = insert_message(
    &conn,
    &Msg {
      text: Some("\u{FFFC}"),
      ..direct("M-008", 8)
    },
  );
  insert_attachment(
    &conn,
    photo,
    "A-PHOTO",
    "~/Library/Messages/Attachments/ab/01/A-PHOTO/IMG_0001.jpeg",
    "IMG_0001.jpeg",
    Some("image/jpeg"),
  );
  write_file(
    home.path(),
    "Library/Messages/Attachments/ab/01/A-PHOTO/IMG_0001.jpeg",
    JPEG,
  );
  insert_message(
    &conn,
    &Msg {
      text: Some("Running late"),
      from_me: true,
      error: 22,
      ..direct("M-009", 9)
    },
  );

  let group = |guid, handle, minute| Msg {
    guid,
    chat: 2,
    handle,
    minute,
    read: true,
    ..Msg::default()
  };
  insert_message(
    &conn,
    &Msg {
      from_me: true,
      item_type: 2,
      group_title: Some("Trip Crew"),
      ..group("G-001", 0, 20)
    },
  );
  insert_message(
    &conn,
    &Msg {
      from_me: true,
      item_type: 1,
      group_action: 0,
      other_handle: 4,
      ..group("G-002", 0, 21)
    },
  );
  insert_message(
    &conn,
    &Msg {
      text: Some("Booked the cabin for the weekend"),
      ..group("G-003", 2, 22)
    },
  );
  let files = insert_message(
    &conn,
    &Msg {
      text: Some("Here is the packing list \u{FFFC}"),
      ..group("G-004", 4, 23)
    },
  );
  insert_attachment(
    &conn,
    files,
    "A-LIST",
    "~/Library/Messages/Attachments/cd/02/A-LIST/packing-list.txt",
    "packing-list.txt",
    Some("text/plain"),
  );
  write_file(
    home.path(),
    "Library/Messages/Attachments/cd/02/A-LIST/packing-list.txt",
    PACKING_LIST.as_bytes(),
  );
  insert_attachment(
    &conn,
    files,
    "A-MISSING",
    "~/Library/Messages/Attachments/ef/03/A-MISSING/map.png",
    "map.png",
    Some("image/png"),
  );
  insert_attachment(&conn, files, "A-OUTSIDE", "/etc/hosts", "hosts", Some("text/plain"));
  insert_message(
    &conn,
    &Msg {
      text: Some("Reacted 🎉 to “Booked the cabin for the weekend”"),
      associated_type: 2006,
      associated_guid: Some("p:0/G-003"),
      associated_emoji: Some("🎉"),
      ..group("G-005", 1, 24)
    },
  );
  insert_message(
    &conn,
    &Msg {
      item_type: 3,
      group_action: 0,
      ..group("G-006", 1, 25)
    },
  );

  let sms = |guid, minute| Msg {
    guid,
    chat: 3,
    handle: 3,
    minute,
    service: "SMS",
    ..Msg::default()
  };
  insert_message(
    &conn,
    &Msg {
      text: Some("Your table for 2 is confirmed"),
      ..sms("S-001", 30)
    },
  );
  insert_message(
    &conn,
    &Msg {
      text: Some("Thanks"),
      from_me: true,
      delivered: true,
      ..sms("S-002", 31)
    },
  );
  insert_message(
    &conn,
    &Msg {
      body: Some(b"\x04\x0bstreamtyped\x81\xe8\x03NSString\x01\x2B\x81\xff".to_vec()),
      ..sms("S-003", 32)
    },
  );
  drop(conn);
  Fixture { _home: home, path }
}

/// `list_contacts` payload naming Jordan, Riley, and Avery (Casey is not a contact).
pub(crate) fn contacts_payload() -> String {
  serde_json::json!([
    {
      "identifier": "C-JORDAN", "given_name": "Jordan", "family_name": "Park",
      "phone_numbers": [{ "label": "mobile", "value": { "string_value": "(555) 555-0101" } }],
      "email_addresses": [{ "label": "home", "value": "jpark@example.com" }]
    },
    {
      "identifier": "C-RILEY", "given_name": "Riley", "family_name": "Brooks",
      "email_addresses": [{ "label": "home", "value": "rbrooks@example.com" }]
    },
    {
      "identifier": "C-AVERY", "given_name": "Avery", "family_name": "Chen",
      "phone_numbers": [{ "value": { "string_value": "+1 555-555-0104" } }]
    }
  ])
  .to_string()
}
