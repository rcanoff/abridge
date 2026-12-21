//! Agent-facing shapes: accounts, mailboxes, thread summaries, message summaries and details, attachment cards.
//! Empty values are omitted; addresses are `Name <address>` strings, ready to pass back as recipients; times are
//! RFC 3339 UTC.

use abridge_mail_store::{
  Address, AttachmentInfo, BodyState, Flags, Location, Mailbox, MailboxRole, MessageDetail, ThreadSummary,
};
use serde_json::{Map, Value, json};

use super::attachment_shape;
use super::ident::{self, IdKind};
use crate::mail::account::MailAccount;
use crate::mail::runtime::MailRuntime;
use crate::mail::status::MailAccountState;

/// RFC 3339 UTC time of Unix seconds.
pub(crate) fn date(seconds: i64) -> String {
  crate::datetime::format_unix_utc(seconds)
}

/// `Name <address>`, or the bare address.
pub(crate) fn address(address: &Address) -> String {
  match address.name.as_deref().map(str::trim).filter(|name| !name.is_empty()) {
    Some(name) if !name.eq_ignore_ascii_case(&address.address) => {
      let needs_quotes = name.contains([',', ';', '<', '>', '"', '@']);
      if needs_quotes {
        format!("\"{}\" <{}>", name.replace('"', "'"), address.address)
      } else {
        format!("{name} <{}>", address.address)
      }
    }
    _ => address.address.clone(),
  }
}

pub(crate) fn addresses(list: &[Address]) -> Value {
  Value::Array(list.iter().map(|entry| Value::String(address(entry))).collect())
}

/// The distinct senders of `messages`, newest first, at most [`abridge_mail_store::THREAD_PARTICIPANT_LIMIT`]. A
/// person is a display name plus an address, so several people posting through one group address under different
/// names are all listed.
pub(crate) fn participants(messages: &[MessageDetail]) -> Value {
  let mut ordered: Vec<&MessageDetail> = messages.iter().collect();
  ordered.sort_by_key(|message| std::cmp::Reverse((message.envelope.date, message.id)));
  let mut seen: Vec<(String, String)> = Vec::new();
  let mut out = Vec::new();
  for from in ordered.iter().flat_map(|message| message.envelope.from.iter()) {
    let key = (
      from.name.as_deref().unwrap_or_default().trim().to_lowercase(),
      from.address.trim().to_lowercase(),
    );
    if seen.contains(&key) {
      continue;
    }
    seen.push(key);
    out.push(Value::String(address(from)));
    if out.len() == abridge_mail_store::THREAD_PARTICIPANT_LIMIT {
      break;
    }
  }
  Value::Array(out)
}

/// Inserts `value` unless it is null, false, an empty string, or an empty container.
pub(crate) fn put(object: &mut Map<String, Value>, key: &str, value: Value) {
  let empty = match &value {
    Value::Null | Value::Bool(false) => true,
    Value::String(text) => text.is_empty(),
    Value::Array(items) => items.is_empty(),
    Value::Object(map) => map.is_empty(),
    Value::Number(_) | Value::Bool(true) => false,
  };
  if !empty {
    object.insert(key.to_owned(), value);
  }
}

fn state_word(state: MailAccountState) -> &'static str {
  match state {
    MailAccountState::Connecting => "connecting",
    MailAccountState::Syncing => "syncing",
    MailAccountState::Idle => "idle",
    MailAccountState::Offline => "offline",
    MailAccountState::AuthFailed => "auth_failed",
    MailAccountState::Error => "error",
  }
}

pub(crate) fn account(runtime: &MailRuntime, account: &MailAccount) -> Value {
  use crate::tools::*;

  let status = account.status();
  let mut object = Map::new();
  put(&mut object, "account_identifier", json!(account.identifier()));
  put(&mut object, "address", json!(account.address()));
  put(&mut object, "aliases", json!(account.aliases()));
  put(&mut object, "display_name", json!(account.display_name()));
  put(&mut object, "sender_name", json!(account.sender_name()));
  put(&mut object, "state", json!(state_word(status.state)));
  object.insert("message_count".into(), json!(status.message_count));
  object.insert("bodies_cached_count".into(), json!(status.indexed_count));
  let note = super::sync_note::note(
    &[(status.clone(), account.headers_loaded())],
    super::sync_note::NoteFor::Accounts,
  );
  put(&mut object, "sync_note", json!(note));
  put(&mut object, "last_sync", json!(status.last_sync_utc));
  put(&mut object, "last_error", json!(status.last_error));
  let allowed = |tool| runtime.allows(account.identifier(), tool);
  let can_write = account.allow_write()
    && [
      TOOL_MAIL_CREATE_DRAFT,
      TOOL_MAIL_DELETE_DRAFT,
      TOOL_MAIL_UPDATE_MESSAGES,
      TOOL_MAIL_MOVE_MESSAGES,
      TOOL_MAIL_DELETE_MESSAGES,
    ]
    .into_iter()
    .any(allowed);
  let can_send = account.allow_send() && [TOOL_MAIL_SEND_DRAFT, TOOL_MAIL_SEND_MESSAGE].into_iter().any(allowed);
  put(&mut object, "can_write", json!(can_write));
  put(&mut object, "can_send", json!(can_send));
  object.insert("archive_style".into(), json!(account.archive_style().as_str()));
  Value::Object(object)
}

pub(crate) fn mailbox(account: &MailAccount, mailbox: &Mailbox) -> Value {
  let mut object = Map::new();
  put(&mut object, "mailbox", json!(mailbox.path));
  put(&mut object, "role", json!(mailbox.role.map(|role| role.as_str())));
  object.insert("total".into(), json!(mailbox.total));
  object.insert("unread".into(), json!(mailbox.unread));
  put(&mut object, "account", json!(account.identifier()));
  Value::Object(object)
}

pub(crate) fn thread_summary(account: &MailAccount, thread: &ThreadSummary) -> Value {
  let id = account.identifier();
  let mut object = Map::new();
  put(
    &mut object,
    "thread_identifier",
    json!(ident::format(IdKind::Thread, id, thread.id)),
  );
  put(&mut object, "subject", json!(thread.subject));
  put(&mut object, "participants", addresses(&thread.participants));
  put(&mut object, "last_date", json!(date(thread.last_date)));
  object.insert("message_count".into(), json!(thread.thread_message_count));
  if thread.message_count != thread.thread_message_count {
    object.insert("mailbox_message_count".into(), json!(thread.message_count));
  }
  if thread.unread_count > 0 {
    object.insert("unread_count".into(), json!(thread.unread_count));
  }
  put(&mut object, "flagged", json!(thread.flagged_count > 0));
  put(&mut object, "has_attachments", json!(thread.has_attachments));
  put(
    &mut object,
    "latest_message_identifier",
    json!(ident::format(IdKind::Message, id, thread.latest_message_id)),
  );
  put(&mut object, "snippet", json!(thread.latest_snippet));
  put(&mut object, "account", json!(id));
  Value::Object(object)
}

/// A message's flags as one scope sees them: in one mailbox (`mailbox_id`), that location's flags; across
/// mailboxes, unread or flagged when any live location outside Sent, Trash, Junk, and Drafts is, falling back to
/// every live location when the message has only those (so a self-sent message reads as its Inbox copy).
pub(crate) fn scoped_flags(detail: &MessageDetail, mailbox_id: Option<i64>) -> Flags {
  if let Some(id) = mailbox_id
    && let Some(location) = flag_locations(&detail.locations, Some(id)).next()
  {
    return location.flags;
  }
  let mut pool = flag_locations(&detail.locations, None);
  let Some(first) = pool.next() else {
    return detail.flags;
  };
  let mut flags = Flags {
    seen: first.flags.seen,
    flagged: first.flags.flagged,
    ..detail.flags
  };
  for location in pool {
    flags.seen &= location.flags.seen;
    flags.flagged |= location.flags.flagged;
  }
  flags
}

/// Shared by the card and the unread filter, which only needs locations, not message bodies.
pub(super) fn flag_locations(locations: &[Location], mailbox_id: Option<i64>) -> impl Iterator<Item = &Location> {
  let live = locations.iter().filter(|location| !location.flags.deleted);
  let everyday = |location: &Location| {
    !matches!(
      location.mailbox_role,
      Some(MailboxRole::Sent | MailboxRole::Trash | MailboxRole::Junk | MailboxRole::Drafts)
    )
  };
  let prefer_everyday = mailbox_id.is_none() && live.clone().any(everyday);
  live
    .filter(move |location| match mailbox_id {
      Some(id) => location.mailbox_id == id,
      None => !prefer_everyday || everyday(location),
    })
    .take(if mailbox_id.is_some() { 1 } else { usize::MAX })
}

fn flags(object: &mut Map<String, Value>, flags: &Flags) {
  put(object, "unread", json!(!flags.seen));
  put(object, "flagged", json!(flags.flagged));
  put(object, "answered", json!(flags.answered));
  put(object, "draft", json!(flags.draft));
}

fn mailboxes(locations: &[Location]) -> Value {
  mailbox_list(
    locations
      .iter()
      .filter(|location| !location.flags.deleted)
      .map(|location| (location.mailbox_path.as_str(), location.mailbox_role)),
  )
}

/// `[{mailbox, role}]`, each mailbox once, in the order given.
pub(crate) fn mailbox_list<'a>(entries: impl Iterator<Item = (&'a str, Option<MailboxRole>)>) -> Value {
  let mut seen: Vec<(&str, Option<MailboxRole>)> = Vec::new();
  for (path, role) in entries {
    if !seen.iter().any(|(known, _)| *known == path) {
      seen.push((path, role));
    }
  }
  // Gmail's All Mail holds every message but spam and trash, so it only says something when it is the one place a
  // message is (archived).
  if seen.iter().any(|(_, role)| *role != Some(MailboxRole::AllMail)) {
    seen.retain(|(_, role)| *role != Some(MailboxRole::AllMail));
  }
  Value::Array(
    seen
      .into_iter()
      .map(|(path, role)| {
        let mut object = Map::new();
        put(&mut object, "mailbox", json!(path));
        put(&mut object, "role", json!(role.map(MailboxRole::as_str)));
        Value::Object(object)
      })
      .collect(),
  )
}

fn header(account: &MailAccount, detail: &MessageDetail) -> Map<String, Value> {
  let id = account.identifier();
  let envelope = &detail.envelope;
  let mut object = Map::new();
  put(
    &mut object,
    "message_identifier",
    json!(ident::format(IdKind::Message, id, detail.id)),
  );
  put(
    &mut object,
    "thread_identifier",
    json!(ident::format(IdKind::Thread, id, detail.thread_id)),
  );
  put(&mut object, "subject", json!(envelope.subject));
  put(&mut object, "from", addresses(&envelope.from));
  put(&mut object, "to", addresses(&envelope.to));
  put(&mut object, "cc", addresses(&envelope.cc));
  put(&mut object, "date", json!(date(envelope.date)));
  flags(&mut object, &scoped_flags(detail, None));
  put(&mut object, "has_attachments", json!(envelope.has_attachments));
  object
}

/// Compact summary for lists, search hits, and write results.
pub(crate) fn message_summary(account: &MailAccount, detail: &MessageDetail) -> Value {
  let mut object = header(account, detail);
  put(&mut object, "mailboxes", mailboxes(&detail.locations));
  put(&mut object, "snippet", json!(detail.snippet));
  put(&mut object, "account", json!(account.identifier()));
  Value::Object(object)
}

/// The detail shape: headers, Markdown body (quoted history and signature only with `include_quoted`), mailboxes,
/// and attachment cards in body order.
pub(crate) fn message_detail(account: &MailAccount, detail: &MessageDetail, include_quoted: bool) -> Value {
  let id = account.identifier();
  let envelope = &detail.envelope;
  let mut object = header(account, detail);
  put(&mut object, "bcc", addresses(&envelope.bcc));
  put(&mut object, "reply_to", addresses(&envelope.reply_to));
  put(&mut object, "mailboxes", mailboxes(&detail.locations));
  put(&mut object, "list_unsubscribe", json!(envelope.list_unsubscribe));
  let attachments = ordered_attachments(detail);
  match &detail.body {
    Some(body) => {
      put(
        &mut object,
        "body",
        json!(link_inline_images(&body.markdown, id, &attachments)),
      );
      let quoted = body.quoted_markdown.as_deref().filter(|text| !text.trim().is_empty());
      let signature = body.signature.as_deref().filter(|text| !text.trim().is_empty());
      // `quoted` is shown exactly as stored: it already carries its own `>` prefixes.
      if include_quoted {
        put(
          &mut object,
          "quoted",
          json!(quoted.map(|text| link_inline_images(text, id, &attachments))),
        );
        put(&mut object, "signature", json!(signature));
      } else {
        put(&mut object, "has_quoted", json!(quoted.is_some()));
        put(&mut object, "has_signature", json!(signature.is_some()));
      }
    }
    None => {
      let reason = if detail.body_state == BodyState::Failed {
        "the message could not be read"
      } else {
        "the body is not downloaded"
      };
      put(&mut object, "body_unavailable", json!(reason));
      put(&mut object, "snippet", json!(detail.snippet));
    }
  }
  put(
    &mut object,
    "attachments",
    Value::Array(attachments.iter().map(|info| attachment_card(id, info)).collect()),
  );
  put(&mut object, "account", json!(id));
  Value::Object(object)
}

/// One attachment card (no bytes, no text).
pub(crate) fn attachment_card(account: &str, info: &AttachmentInfo) -> Value {
  let mut object = Map::new();
  put(
    &mut object,
    "attachment_identifier",
    json!(ident::format(IdKind::Attachment, account, info.id)),
  );
  put(&mut object, "file_name", json!(info.filename));
  put(&mut object, "mime_type", json!(info.mime_type));
  put_file_size(&mut object, info);
  put(
    &mut object,
    "kind",
    json!(attachment_shape::kind(&info.mime_type, info.filename.as_deref())),
  );
  put(&mut object, "inline", json!(info.inline));
  Value::Object(object)
}

/// `file_size` of an attachment row: the one source every card uses (the exact length once its bytes are cached,
/// else the estimate from the message structure).
pub(crate) fn put_file_size(object: &mut Map<String, Value>, info: &AttachmentInfo) {
  if let Some(size) = info.size {
    object.insert("file_size".into(), json!(size));
  }
}

/// Attachments in body order: inline images in the order the body refers to them, then the rest by part.
pub(crate) fn ordered_attachments(detail: &MessageDetail) -> Vec<&AttachmentInfo> {
  let body = detail
    .body
    .as_ref()
    .map(|body| body.markdown.to_ascii_lowercase())
    .unwrap_or_default();
  let position = |info: &AttachmentInfo| {
    info
      .content_id
      .as_deref()
      .and_then(|cid| body.find(&format!("attachment:{}", cid.to_ascii_lowercase())))
  };
  let mut ordered: Vec<&AttachmentInfo> = detail.attachments.iter().collect();
  ordered.sort_by_key(|info| (position(info).is_none(), position(info).unwrap_or(0)));
  ordered
}

/// Rewrites `attachment:<content_id>` links to `attachment:<attachment_identifier>`.
pub(crate) fn link_inline_images(markdown: &str, account: &str, attachments: &[&AttachmentInfo]) -> String {
  const PREFIX: &str = "attachment:";
  let mut out = String::with_capacity(markdown.len());
  let mut rest = markdown;
  while let Some(start) = rest.find(PREFIX) {
    let (before, after) = rest.split_at(start + PREFIX.len());
    out.push_str(before);
    let end = after
      .find(|c: char| c == ')' || c == '>' || c.is_whitespace())
      .unwrap_or(after.len());
    let token = &after[..end];
    let target = attachments.iter().find(|info| {
      info
        .content_id
        .as_deref()
        .is_some_and(|cid| cid.trim_matches(['<', '>']).eq_ignore_ascii_case(token))
    });
    match target {
      Some(info) => out.push_str(&ident::format(IdKind::Attachment, account, info.id)),
      None => out.push_str(token),
    }
    rest = &after[end..];
  }
  out.push_str(rest);
  out
}

#[cfg(test)]
mod tests {
  use super::*;

  fn info(id: i64, cid: Option<&str>) -> AttachmentInfo {
    AttachmentInfo {
      id,
      message_id: 1,
      part_path: format!("{id}"),
      filename: Some(format!("file{id}.png")),
      mime_type: "image/png".into(),
      size: Some(10),
      content_id: cid.map(str::to_owned),
      inline: cid.is_some(),
      has_bytes: false,
      has_text: false,
    }
  }

  #[test]
  fn links_inline_images_to_attachment_identifiers() {
    let logo = info(3, Some("Logo@Example"));
    let text = link_inline_images(
      "![logo](attachment:logo@example) and ![x](attachment:other)",
      "ab12cd34",
      &[&logo],
    );
    assert_eq!(text, "![logo](attachment:ab12cd34.f3) and ![x](attachment:other)");
  }

  #[test]
  fn formats_addresses_for_reuse() {
    let named = Address {
      name: Some("Park, Jordan".into()),
      address: "jpark@example.com".into(),
    };
    assert_eq!(address(&named), "\"Park, Jordan\" <jpark@example.com>");
    let bare = Address {
      name: None,
      address: "rbrooks@example.com".into(),
    };
    assert_eq!(address(&bare), "rbrooks@example.com");
  }
}

#[cfg(test)]
mod mailbox_tests {
  use abridge_mail_store::MailboxRole;
  use serde_json::json;

  #[test]
  fn lists_each_mailbox_once() {
    let two_copies = [
      ("Archive", Some(MailboxRole::Archive)),
      ("Archive", Some(MailboxRole::Archive)),
      ("Sent", Some(MailboxRole::Sent)),
    ];
    assert_eq!(
      super::mailbox_list(two_copies.into_iter()),
      json!([{ "mailbox": "Archive", "role": "archive" }, { "mailbox": "Sent", "role": "sent" }])
    );
  }
}
