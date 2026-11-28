//! Row mapping shared by reads and writes.

use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::error::StoreResult;
use crate::model::{
  Address, AttachmentInfo, BodySource, BodyState, Envelope, Flags, Location, Mailbox, MailboxRole, MessageDetail,
  StoredBody,
};

/// `message_addresses.kind` values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AddressKind {
  From = 0,
  To = 1,
  Cc = 2,
  Bcc = 3,
  ReplyTo = 4,
}

impl AddressKind {
  const fn from_db(value: i64) -> Option<Self> {
    match value {
      0 => Some(Self::From),
      1 => Some(Self::To),
      2 => Some(Self::Cc),
      3 => Some(Self::Bcc),
      4 => Some(Self::ReplyTo),
      _ => None,
    }
  }

  pub(crate) const fn to_db(self) -> i64 {
    self as i64
  }
}

/// Address lists of one message, by kind.
#[derive(Debug, Default)]
pub(crate) struct AddressLists {
  pub(crate) from: Vec<Address>,
  pub(crate) to: Vec<Address>,
  pub(crate) cc: Vec<Address>,
  pub(crate) bcc: Vec<Address>,
  pub(crate) reply_to: Vec<Address>,
}

pub(crate) fn load_addresses(conn: &Connection, message_id: i64) -> StoreResult<AddressLists> {
  let mut statement = conn.prepare_cached(
    "SELECT kind, name, address FROM message_addresses WHERE message_id = ?1 ORDER BY kind, position",
  )?;
  let mut rows = statement.query(params![message_id])?;
  let mut lists = AddressLists::default();
  while let Some(row) = rows.next()? {
    let address = Address {
      name: row.get(1)?,
      address: row.get(2)?,
    };
    match AddressKind::from_db(row.get(0)?) {
      Some(AddressKind::From) => lists.from.push(address),
      Some(AddressKind::To) => lists.to.push(address),
      Some(AddressKind::Cc) => lists.cc.push(address),
      Some(AddressKind::Bcc) => lists.bcc.push(address),
      Some(AddressKind::ReplyTo) => lists.reply_to.push(address),
      None => {}
    }
  }
  Ok(lists)
}

pub(crate) fn save_addresses(conn: &Connection, message_id: i64, envelope: &Envelope) -> StoreResult<()> {
  let mut statement = conn.prepare_cached(
    "INSERT OR REPLACE INTO message_addresses (message_id, kind, position, name, address) VALUES (?1, ?2, ?3, ?4, ?5)",
  )?;
  let lists = [
    (AddressKind::From, &envelope.from),
    (AddressKind::To, &envelope.to),
    (AddressKind::Cc, &envelope.cc),
    (AddressKind::Bcc, &envelope.bcc),
    (AddressKind::ReplyTo, &envelope.reply_to),
  ];
  for (kind, addresses) in lists {
    for (position, address) in addresses.iter().enumerate() {
      let name = address.name.as_deref().filter(|name| !name.trim().is_empty());
      statement.execute(params![
        message_id,
        kind.to_db(),
        i64::try_from(position).unwrap_or(i64::MAX),
        name,
        address.address
      ])?;
    }
  }
  Ok(())
}

pub(crate) fn flags_at(row: &Row<'_>, start: usize) -> rusqlite::Result<Flags> {
  Ok(Flags {
    seen: row.get(start)?,
    flagged: row.get(start + 1)?,
    answered: row.get(start + 2)?,
    draft: row.get(start + 3)?,
    deleted: row.get(start + 4)?,
  })
}

pub(crate) fn role_from_db(value: Option<String>) -> Option<MailboxRole> {
  value.as_deref().and_then(MailboxRole::parse)
}

pub(crate) fn u32_from_db(value: Option<i64>) -> Option<u32> {
  value.and_then(|value| u32::try_from(value).ok())
}

pub(crate) fn u64_from_db(value: Option<i64>) -> Option<u64> {
  value.and_then(|value| u64::try_from(value).ok())
}

pub(crate) fn to_db_u64(value: Option<u64>) -> Option<i64> {
  value.and_then(|value| i64::try_from(value).ok())
}

pub(crate) fn count(value: i64) -> u64 {
  u64::try_from(value).unwrap_or(0)
}

pub(crate) const MAILBOX_COLUMNS: &str = "mb.id, mb.path, mb.delimiter, mb.role, mb.attributes, mb.uidvalidity, \
  mb.uidnext, mb.highestmodseq, mb.server_exists, mb.last_sync_utc, \
  (SELECT COUNT(*) FROM locations l WHERE l.mailbox_id = mb.id AND l.deleted = 0), \
  (SELECT COUNT(*) FROM locations l WHERE l.mailbox_id = mb.id AND l.deleted = 0 AND l.seen = 0)";

pub(crate) fn mailbox_row(row: &Row<'_>) -> rusqlite::Result<Mailbox> {
  let attributes: String = row.get(4)?;
  Ok(Mailbox {
    id: row.get(0)?,
    path: row.get(1)?,
    delimiter: row.get(2)?,
    role: role_from_db(row.get(3)?),
    attributes: attributes
      .split(' ')
      .filter(|attribute| !attribute.is_empty())
      .map(str::to_owned)
      .collect(),
    uidvalidity: u32_from_db(row.get(5)?),
    uidnext: u32_from_db(row.get(6)?),
    highestmodseq: u64_from_db(row.get(7)?),
    server_exists: u32_from_db(row.get(8)?),
    last_sync_utc: row.get(9)?,
    total: count(row.get(10)?),
    unread: count(row.get(11)?),
  })
}

pub(crate) fn load_mailbox(conn: &Connection, id: i64) -> StoreResult<Option<Mailbox>> {
  let sql = format!("SELECT {MAILBOX_COLUMNS} FROM mailboxes mb WHERE mb.id = ?1");
  Ok(
    conn
      .prepare_cached(&sql)?
      .query_row(params![id], mailbox_row)
      .optional()?,
  )
}

pub(crate) fn load_locations(conn: &Connection, message_id: i64) -> StoreResult<Vec<Location>> {
  let mut statement = conn.prepare_cached(
    "SELECT l.mailbox_id, mb.path, mb.role, mb.uidvalidity, l.uid, l.modseq, \
       l.seen, l.flagged, l.answered, l.draft, l.deleted \
     FROM locations l JOIN mailboxes mb ON mb.id = l.mailbox_id \
     WHERE l.message_id = ?1 ORDER BY mb.path, l.uid",
  )?;
  let locations = statement
    .query_map(params![message_id], |row| {
      Ok(Location {
        mailbox_id: row.get(0)?,
        mailbox_path: row.get(1)?,
        mailbox_role: role_from_db(row.get(2)?),
        uidvalidity: u32_from_db(row.get(3)?),
        uid: u32_from_db(row.get(4)?).unwrap_or(0),
        modseq: u64_from_db(row.get(5)?),
        flags: flags_at(row, 6)?,
      })
    })?
    .collect::<rusqlite::Result<Vec<_>>>()?;
  Ok(locations)
}

/// Merged flags: `seen` when every location is seen, the rest when any location has them.
pub(crate) fn merge_flags(locations: impl IntoIterator<Item = Flags>) -> Flags {
  let mut any = false;
  let mut merged = Flags {
    seen: true,
    ..Flags::default()
  };
  for flags in locations {
    any = true;
    merged.seen &= flags.seen;
    merged.flagged |= flags.flagged;
    merged.answered |= flags.answered;
    merged.draft |= flags.draft;
    merged.deleted |= flags.deleted;
  }
  if any { merged } else { Flags::default() }
}

pub(crate) const ATTACHMENT_INFO_COLUMNS: &str = "id, message_id, part_path, filename, mime_type, size, content_id, \
  inline, bytes IS NOT NULL, extracted_text IS NOT NULL";

pub(crate) fn attachment_info_row(row: &Row<'_>) -> rusqlite::Result<AttachmentInfo> {
  Ok(AttachmentInfo {
    id: row.get(0)?,
    message_id: row.get(1)?,
    part_path: row.get(2)?,
    filename: row.get(3)?,
    mime_type: row.get(4)?,
    size: u64_from_db(row.get(5)?),
    content_id: row.get(6)?,
    inline: row.get(7)?,
    has_bytes: row.get(8)?,
    has_text: row.get(9)?,
  })
}

/// A message's attachments in MIME part order (`2` before `10`, `2.1` before `2.10`).
pub(crate) fn load_attachment_infos(conn: &Connection, message_id: i64) -> StoreResult<Vec<AttachmentInfo>> {
  let sql = format!("SELECT {ATTACHMENT_INFO_COLUMNS} FROM attachments WHERE message_id = ?1");
  let mut infos: Vec<AttachmentInfo> = conn
    .prepare_cached(&sql)?
    .query_map(params![message_id], attachment_info_row)?
    .collect::<rusqlite::Result<_>>()?;
  infos.sort_by(|left, right| {
    part_order(&left.part_path)
      .cmp(&part_order(&right.part_path))
      .then(left.id.cmp(&right.id))
  });
  Ok(infos)
}

/// Sort key of a part path: its numbers, compared numerically (anything else sorts last).
pub(crate) fn part_order(path: &str) -> Vec<u32> {
  path
    .split('.')
    .map(|segment| segment.parse::<u32>().unwrap_or(u32::MAX))
    .collect()
}

pub(crate) fn load_message(conn: &Connection, id: i64) -> StoreResult<Option<MessageDetail>> {
  let mut statement = conn.prepare_cached(
    "SELECT id, thread_id, message_id, in_reply_to, references_list, subject, date, internal_date, size, snippet, \
       has_attachments, list_id, list_unsubscribe, body_state, body_markdown, quoted_markdown, signature, body_source \
     FROM messages WHERE id = ?1",
  )?;
  let Some(mut detail) = statement
    .query_row(params![id], |row| {
      let references: String = row.get(4)?;
      let body_state = BodyState::from_db(row.get(13)?);
      let markdown: Option<String> = row.get(14)?;
      let quoted_markdown: Option<String> = row.get(15)?;
      let signature: Option<String> = row.get(16)?;
      let source: Option<String> = row.get(17)?;
      Ok(MessageDetail {
        id: row.get(0)?,
        thread_id: row.get(1)?,
        envelope: Envelope {
          message_id: row.get(2)?,
          in_reply_to: row.get(3)?,
          references: references.lines().map(str::to_owned).collect(),
          subject: row.get(5)?,
          date: row.get(6)?,
          list_id: row.get(11)?,
          list_unsubscribe: row.get(12)?,
          has_attachments: row.get(10)?,
          ..Envelope::default()
        },
        internal_date: row.get(7)?,
        size: u64_from_db(row.get(8)?),
        snippet: row.get(9)?,
        body_state,
        body: markdown.map(|markdown| StoredBody {
          markdown,
          quoted_markdown,
          signature,
          source: source.as_deref().and_then(BodySource::parse),
        }),
        flags: Flags::default(),
        locations: Vec::new(),
        attachments: Vec::new(),
      })
    })
    .optional()?
  else {
    return Ok(None);
  };
  let lists = load_addresses(conn, id)?;
  detail.envelope.from = lists.from;
  detail.envelope.to = lists.to;
  detail.envelope.cc = lists.cc;
  detail.envelope.bcc = lists.bcc;
  detail.envelope.reply_to = lists.reply_to;
  detail.locations = load_locations(conn, id)?;
  detail.flags = merge_flags(detail.locations.iter().map(|location| location.flags));
  detail.attachments = load_attachment_infos(conn, id)?;
  Ok(Some(detail))
}
