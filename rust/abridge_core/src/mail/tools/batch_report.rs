//! What bulk writes answer beyond per-message lists: for `search` selections and dry runs, counts, top senders,
//! the date range, and a sample of cards; for every write, how to undo it.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use abridge_mail_store::MailboxRole;
use serde_json::{Map, Value, json};

use super::batch::Action;
use super::selection::Selection;
use super::shape;
use super::write::message_identifier;
use crate::mail::account::{ArchiveStyle, MailAccount};
use crate::mail::ops::locate::primary_location;

/// Cards a summary samples.
const SAMPLE: usize = 10;
/// Senders a summary ranks.
const TOP_SENDERS: usize = 10;

/// What each selected message was before the write.
struct Info {
  sender: String,
  date: i64,
  mailbox: Option<String>,
  card: Value,
}

/// The selected messages as they were before the write, by (account identifier, row).
pub(super) struct Before(HashMap<(String, i64), Info>);

pub(super) fn before(selection: &Selection) -> Before {
  let mut infos = HashMap::new();
  for (account, rows) in &selection.groups {
    for row in rows {
      let Ok(detail) = account.message_detail(*row) else {
        continue;
      };
      let sender = detail
        .envelope
        .from
        .first()
        .map(shape::address)
        .unwrap_or_else(|| "(no sender)".to_owned());
      infos.insert(
        (account.identifier().to_owned(), *row),
        Info {
          sender,
          date: detail.envelope.date,
          mailbox: primary_location(&detail)
            .ok()
            .map(|location| location.mailbox_path.clone()),
          card: shape::message_summary(account, &detail),
        },
      );
    }
  }
  Before(infos)
}

fn infos<'a>(before: &'a Before, rows: &'a [(Arc<MailAccount>, i64)]) -> impl Iterator<Item = &'a Info> {
  rows
    .iter()
    .filter_map(|(account, row)| before.0.get(&(account.identifier().to_owned(), *row)))
}

/// `by_sender`, `date_range`, and `sample` of `rows`.
fn describe(object: &mut Map<String, Value>, before: &Before, rows: &[(Arc<MailAccount>, i64)]) {
  let mut senders: BTreeMap<&str, usize> = BTreeMap::new();
  let mut oldest: Option<i64> = None;
  let mut newest: Option<i64> = None;
  for info in infos(before, rows) {
    *senders.entry(info.sender.as_str()).or_default() += 1;
    oldest = Some(oldest.map_or(info.date, |date| date.min(info.date)));
    newest = Some(newest.map_or(info.date, |date| date.max(info.date)));
  }
  let mut ranked: Vec<(&str, usize)> = senders.into_iter().collect();
  ranked.sort_by(|left, right| right.1.cmp(&left.1).then(left.0.cmp(right.0)));
  let by_sender: Vec<Value> = ranked
    .iter()
    .take(TOP_SENDERS)
    .map(|(sender, count)| json!({ "sender": sender, "count": count }))
    .collect();
  shape::put(object, "by_sender", Value::Array(by_sender));
  let other: usize = ranked.iter().skip(TOP_SENDERS).map(|(_, count)| count).sum();
  if !ranked.is_empty() {
    object.insert("other_senders".into(), json!(other));
  }
  if let (Some(oldest), Some(newest)) = (oldest, newest) {
    object.insert(
      "date_range".into(),
      json!({ "oldest": shape::date(oldest), "newest": shape::date(newest) }),
    );
  }
  let sample: Vec<Value> = infos(before, rows).take(SAMPLE).map(|info| info.card.clone()).collect();
  shape::put(object, "sample", Value::Array(sample));
}

pub(super) fn rows_of(selection: &Selection) -> Vec<(Arc<MailAccount>, i64)> {
  selection
    .groups
    .iter()
    .flat_map(|(account, rows)| rows.iter().map(move |row| (account.clone(), *row)))
    .collect()
}

/// `selection_capped`, `remaining`, and how to continue when the selection stopped at the cap.
pub(super) fn put_selection_limits(object: &mut Map<String, Value>, selection: &Selection) {
  if selection.capped {
    object.insert("selection_capped".into(), json!(true));
    object.insert("remaining".into(), json!(selection.remaining));
    object.insert(
      "selection_hint".into(),
      json!(format!(
        "{} more messages match; repeat the same call to take the next ones (moved or deleted mail leaves the \
         search), or narrow search with after/before",
        selection.remaining
      )),
    );
  }
}

/// A dry run: what the call would affect; nothing is changed.
pub(super) fn dry_run(
  arguments: &Value,
  action: Action<'_>,
  selection: &Selection,
  before: &Before,
  by_search: bool,
) -> Value {
  let rows = rows_of(selection);
  let mut object = Map::new();
  object.insert("dry_run".into(), json!(true));
  object.insert("matched".into(), json!(selection.matched));
  let archive = gmail_archive(action, &rows);
  let unchanged = archive.as_ref().map_or(0, |(unchanged, _)| *unchanged);
  object.insert(format!("would_be_{}", action.done_key()), json!(rows.len() - unchanged));
  if by_search || archive.is_some() {
    // An outcome count: 0 is kept.
    object.insert("would_be_unchanged".into(), json!(unchanged));
  }
  if let Some((_, meaning)) = archive {
    object.insert("archive_meaning".into(), json!(meaning));
  }
  if !by_search {
    let identifiers: Vec<String> = rows
      .iter()
      .map(|(account, row)| message_identifier(account, *row))
      .collect();
    object.insert("message_identifiers".into(), json!(identifiers));
  }
  describe(&mut object, before, &rows);
  put_selection_limits(&mut object, selection);
  let target = match action {
    Action::Move { mailbox, .. } => format!(" to {mailbox}"),
    Action::Delete => " to Trash".to_owned(),
    Action::Update(_) => String::new(),
  };
  object.insert(
    "note".into(),
    json!(format!(
      "nothing was changed; call the tool again with the same arguments and without dry_run to apply it{target}{}",
      if arguments.get("search").is_some() {
        " (the same search selects the same mail unless new mail arrives)"
      } else {
        ""
      }
    )),
  );
  Value::Object(object)
}

/// What moving to or from junk tells the provider, said in the description and in `junk_note`.
pub(crate) const JUNK_NOTE: &str = "moving a message to junk tells the mail provider it is spam (it can train the \
  provider's filter against that sender), and moving it out of junk tells it the opposite; move to junk only mail \
  the user would report as spam, never mail from the user's own addresses or contacts unless the user asks";

/// [`JUNK_NOTE`] when `action` moves into an account's junk mailbox (the role word, or a path with that role).
pub(super) fn junk_note(action: Action<'_>, selection: &Selection) -> Option<&'static str> {
  let Action::Move { mailbox, .. } = action else {
    return None;
  };
  let junk = mailbox.trim().eq_ignore_ascii_case("junk")
    || selection.groups.iter().any(|(account, _)| {
      account
        .resolve_mailbox(mailbox)
        .ok()
        .flatten()
        .is_some_and(|target| target.role == Some(MailboxRole::Junk))
    });
  junk.then_some(JUNK_NOTE)
}

/// For `archive` on a Gmail account: how many of `rows` are already archived (no INBOX location), and what
/// archiving means there.
pub(super) fn gmail_archive(action: Action<'_>, rows: &[(Arc<MailAccount>, i64)]) -> Option<(usize, String)> {
  let Action::Move { mailbox, .. } = action else {
    return None;
  };
  if !mailbox.trim().eq_ignore_ascii_case("archive") {
    return None;
  }
  let gmail: Vec<&(Arc<MailAccount>, i64)> = rows
    .iter()
    .filter(|(account, _)| account.archive_style() == ArchiveStyle::GmailAllMail)
    .collect();
  let first = gmail.first()?;
  let all_mail = first
    .0
    .read(|store| store.mailbox_by_role(MailboxRole::AllMail))
    .ok()
    .flatten()
    .map_or_else(|| "All Mail".to_owned(), |mailbox| mailbox.path);
  let unchanged = gmail
    .iter()
    .filter(|(account, row)| {
      account.message_detail(*row).is_ok_and(|detail| {
        !detail
          .locations
          .iter()
          .any(|location| !location.flags.deleted && location.mailbox_role == Some(MailboxRole::Inbox))
      })
    })
    .count();
  Some((
    unchanged,
    format!(
      "on this Gmail account, archive removes a message from INBOX; it stays in {all_mail} with its other labels. \
       Mail already out of INBOX is unchanged"
    ),
  ))
}

/// A `search` selection's result: counts instead of every identifier.
pub(super) fn search_summary(
  action: Action<'_>,
  selection: &Selection,
  before: &Before,
  done: &[(Arc<MailAccount>, i64)],
  unchanged: usize,
) -> Map<String, Value> {
  let mut object = Map::new();
  object.insert("matched".into(), json!(selection.matched));
  object.insert(action.done_key().into(), json!(done.len()));
  object.insert("unchanged".into(), json!(unchanged));
  describe(&mut object, before, done);
  object
}

/// How to reverse the write: the move back (identifiers stay valid after a move), or the flags set back.
pub(super) fn undo(arguments: &Value, action: Action<'_>, before: &Before, done: &[(Arc<MailAccount>, i64)]) -> Value {
  let identifiers = |rows: &[&(Arc<MailAccount>, i64)]| -> Vec<String> {
    rows
      .iter()
      .map(|(account, row)| message_identifier(account, *row))
      .collect()
  };
  match action {
    Action::Update(flags) => {
      let mut call = Map::new();
      call.insert(
        "message_identifiers".into(),
        json!(identifiers(&done.iter().collect::<Vec<_>>())),
      );
      if let Some(seen) = flags.seen {
        call.insert("read".into(), json!(!seen));
      }
      if let Some(flagged) = flags.flagged {
        call.insert("flagged".into(), json!(!flagged));
      }
      json!({
        "tool": "mail_update_messages",
        "arguments": call,
        "note": "messages that were already so are not included"
      })
    }
    Action::Move { mailbox, .. } => move_back(arguments, mailbox, before, done, identifiers),
    Action::Delete => move_back(arguments, "trash", before, done, identifiers),
  }
}

fn move_back(
  arguments: &Value,
  now_in: &str,
  before: &Before,
  done: &[(Arc<MailAccount>, i64)],
  identifiers: impl Fn(&[&(Arc<MailAccount>, i64)]) -> Vec<String>,
) -> Value {
  let mut by_source: BTreeMap<String, Vec<&(Arc<MailAccount>, i64)>> = BTreeMap::new();
  for entry in done {
    let source = before
      .0
      .get(&(entry.0.identifier().to_owned(), entry.1))
      .and_then(|info| info.mailbox.clone())
      .unwrap_or_else(|| "inbox".to_owned());
    by_source.entry(source).or_default().push(entry);
  }
  let gmail_trash = now_in == "trash" && done.iter().any(|(account, _)| account.is_gmail());
  let note = if gmail_trash {
    "message identifiers stay valid after a move, so these calls put the messages back. On Gmail, moving out of \
     Trash restores only the destination mailbox (Gmail puts it back in All Mail and re-applies its own \
     labels); other labels the message had before the delete are not restored by this undo"
  } else {
    "message identifiers stay valid after a move, so these calls put the messages back"
  };
  if let (Some(search), [(source, _)]) = (
    arguments.get("search").and_then(Value::as_object),
    by_source.iter().collect::<Vec<_>>().as_slice(),
  ) {
    let mut search = search.clone();
    search.insert("mailbox".into(), json!(now_in));
    return json!({
      "tool": "mail_move_messages",
      "arguments": { "search": search, "mailbox": source },
      "note": note
    });
  }
  let calls: Vec<Value> = by_source
    .iter()
    .map(|(source, rows)| {
      json!({ "tool": "mail_move_messages", "arguments": { "message_identifiers": identifiers(rows), "mailbox": source } })
    })
    .collect();
  json!({ "calls": calls, "note": note })
}
