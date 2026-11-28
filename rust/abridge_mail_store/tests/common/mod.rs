//! Fixture builders shared by the integration tests. Made-up people only.

#![allow(dead_code, reason = "each test binary uses a different subset")]

use std::path::PathBuf;

use abridge_mail_store::{
  Address, BodyInput, BodySource, BodyState, DatabaseKey, Envelope, Flags, Mailbox, MailboxInput, MailboxRole,
  NewMessage, Store, SyncDelta,
};

pub const DAY: i64 = 24 * 60 * 60;
pub const BASE_DATE: i64 = 1_790_000_000;

pub fn jordan() -> Address {
  Address {
    name: Some("Jordan Park".to_owned()),
    address: "jpark@example.com".to_owned(),
  }
}

pub fn riley() -> Address {
  Address {
    name: Some("Riley Brooks".to_owned()),
    address: "rbrooks@example.com".to_owned(),
  }
}

pub fn key() -> DatabaseKey {
  DatabaseKey::from_bytes([0x42; 32])
}

pub struct Fixture {
  pub dir: tempfile::TempDir,
  pub path: PathBuf,
  pub store: Store,
}

pub fn open() -> Fixture {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("mail").join("account.db");
  let store = Store::open(&path, &key()).unwrap();
  Fixture { dir, path, store }
}

pub fn mailbox(path: &str, role: Option<MailboxRole>) -> MailboxInput {
  MailboxInput {
    path: path.to_owned(),
    delimiter: Some("/".to_owned()),
    role,
    attributes: vec![],
  }
}

/// INBOX, Archive, Sent.
pub fn standard_mailboxes(store: &mut Store) -> (Mailbox, Mailbox, Mailbox) {
  let stored = store
    .sync_mailboxes(&[
      mailbox("INBOX", Some(MailboxRole::Inbox)),
      mailbox("Archive", Some(MailboxRole::Archive)),
      mailbox("Sent Messages", Some(MailboxRole::Sent)),
    ])
    .unwrap();
  let find = |path: &str| stored.iter().find(|mailbox| mailbox.path == path).unwrap().clone();
  (find("INBOX"), find("Archive"), find("Sent Messages"))
}

pub fn envelope(message_id: &str, subject: &str, date: i64, from: Address, to: Address) -> Envelope {
  Envelope {
    message_id: Some(format!("<{message_id}>")),
    subject: subject.to_owned(),
    date,
    from: vec![from],
    to: vec![to],
    ..Envelope::default()
  }
}

pub fn reply(message_id: &str, parent: &str, subject: &str, date: i64, from: Address, to: Address) -> Envelope {
  Envelope {
    in_reply_to: Some(format!("<{parent}>")),
    references: vec![format!("<{parent}>")],
    ..envelope(message_id, subject, date, from, to)
  }
}

pub fn new_message(uid: u32, envelope: Envelope) -> NewMessage {
  NewMessage {
    uid,
    modseq: None,
    flags: Flags::default(),
    internal_date: Some(envelope.date),
    size: Some(2048),
    envelope,
    gm_msgid: None,
    gm_thrid: None,
  }
}

pub fn delta(uidvalidity: u32, messages: Vec<NewMessage>) -> SyncDelta {
  SyncDelta {
    uidvalidity,
    new_messages: messages,
    ..SyncDelta::default()
  }
}

pub fn body(markdown: &str) -> BodyInput {
  BodyInput {
    state: BodyState::Full,
    markdown: markdown.to_owned(),
    quoted_markdown: None,
    signature: None,
    source: BodySource::Plain,
    snippet: Some(markdown.chars().take(40).collect()),
    attachments: vec![],
  }
}
