//! What bulk writes answer beyond per-message lists: for `search` selections and dry runs, counts, top senders,
//! the date range, and a sample of cards; for every write, how to undo it.

use std::collections::{BTreeMap, HashMap};

use abridge_mail_store::MailboxRole;
use serde_json::{Map, Value, json};

use super::batch::Action;
use super::selection::Selection;
use super::shape;
use super::write::message_identifier;
use crate::mail::account::ArchiveStyle;
use crate::mail::ops::write::Undo;

/// Cards a summary samples.
const SAMPLE: usize = 10;
/// Senders a summary ranks.
const TOP_SENDERS: usize = 10;

/// What each selected message was before the write.
struct Info {
  sender: String,
  date: i64,
  card: Value,
}

/// Capture cards before the write so a move does not change the sample's mailbox.
pub(super) struct Before(HashMap<String, Info>);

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
        message_identifier(account, *row),
        Info {
          sender,
          date: detail.envelope.date,
          card: shape::message_summary(account, &detail),
        },
      );
    }
  }
  Before(infos)
}

fn infos<'a>(before: &'a Before, rows: &'a [String]) -> impl Iterator<Item = &'a Info> {
  rows.iter().filter_map(|id| before.0.get(id))
}

/// `by_sender`, `date_range`, and `sample` of `rows`.
fn describe(object: &mut Map<String, Value>, before: &Before, rows: &[String]) {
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

/// `selection_capped`, `remaining`, and how to continue when the selection stopped at the cap.
pub(super) fn put_selection_limits(object: &mut Map<String, Value>, selection: &Selection) {
  if selection.capped {
    object.insert("selection_capped".into(), json!(true));
    object.insert("remaining".into(), json!(selection.remaining));
    object.insert(
      "selection_hint".into(),
      json!(format!(
        "{} more messages match; narrow the search with after/before or pass the remaining message identifiers",
        selection.remaining
      )),
    );
  }
}

/// The same classified rows as a real write, not a sample or a replay of a possibly changing search.
pub(super) fn dry_run(
  action: Action<'_>,
  selection: &Selection,
  before: &Before,
  targets: Vec<String>,
  unchanged: usize,
) -> Map<String, Value> {
  let mut object = Map::new();
  object.insert("dry_run".into(), json!(true));
  object.insert("matched".into(), json!(selection.matched));
  object.insert(format!("would_be_{}", action.done_key()), json!(targets.len()));
  object.insert("would_be_unchanged".into(), json!(unchanged));
  describe(&mut object, before, &targets);
  let note = if targets.is_empty() {
    "nothing was changed; no messages to apply"
  } else {
    "nothing was changed; to apply only these messages, pass the returned message_identifiers instead of search or thread_identifiers, with the same change and without dry_run"
  };
  object.insert("message_identifiers".into(), Value::from(targets));
  object.insert("note".into(), json!(note));
  object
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

/// Gmail's archive removes a label rather than filing the message in a separate folder.
pub(super) fn gmail_archive(action: Action<'_>, selection: &Selection) -> Option<String> {
  let Action::Move { mailbox, .. } = action else {
    return None;
  };
  let (account, _) = selection.groups.iter().find(|(account, _)| {
    account.archive_style() == ArchiveStyle::GmailAllMail
      && (mailbox.trim().eq_ignore_ascii_case("archive")
        || account
          .resolve_mailbox(mailbox)
          .ok()
          .flatten()
          .is_some_and(|target| target.role == Some(MailboxRole::AllMail)))
  })?;
  let all_mail = account
    .read(|store| store.mailbox_by_role(MailboxRole::AllMail))
    .ok()
    .flatten()
    .map_or_else(|| "All Mail".to_owned(), |mailbox| mailbox.path);
  Some(format!(
    "on this Gmail account, archive removes a message from INBOX; it stays in {all_mail} with its other labels. \
       Mail already out of INBOX is unchanged"
  ))
}

/// A `search` selection's result: counts instead of every identifier.
pub(super) fn search_summary(
  action: Action<'_>,
  selection: &Selection,
  before: &Before,
  done: &[String],
  unchanged: usize,
) -> Map<String, Value> {
  let mut object = Map::new();
  object.insert("matched".into(), json!(selection.matched));
  object.insert(action.done_key().into(), json!(done.len()));
  object.insert("unchanged".into(), json!(unchanged));
  describe(&mut object, before, done);
  object
}

/// Group only identical reversals. In particular, do not flip a flag that was already set as requested.
pub(super) fn undo(groups: BTreeMap<Undo, Vec<(String, String)>>) -> Value {
  let mut gmail_trash = false;
  let mut calls: Vec<Value> = groups
    .into_iter()
    .map(|(change, targets)| {
      let (mut ids, copies): (Vec<_>, Vec<_>) = targets.into_iter().unzip();
      // Multiple copies of a message can need the same reversal.
      ids.dedup();
      let mut args = Map::new();
      args.insert("message_identifiers".into(), Value::from(ids));
      args.insert("source_copies".into(), Value::from(copies));
      let tool = match change {
        Undo::Move {
          source,
          destination,
          drops_labels,
        } => {
          gmail_trash |= drops_labels;
          args.insert("source_mailbox".into(), Value::String(source));
          args.insert("mailbox".into(), Value::String(destination));
          "mail_move_messages"
        }
        Undo::Flags { source, write } => {
          args.insert("source_mailbox".into(), Value::String(source));
          if let Some(read) = write.seen {
            args.insert("read".into(), Value::Bool(read));
          }
          if let Some(flagged) = write.flagged {
            args.insert("flagged".into(), Value::Bool(flagged));
          }
          "mail_update_messages"
        }
      };
      let mut call = Map::new();
      call.insert("tool".into(), json!(tool));
      call.insert("arguments".into(), Value::Object(args));
      Value::Object(call)
    })
    .collect();
  let mut undo = if calls.len() == 1 {
    calls.remove(0)
  } else {
    let mut object = Map::new();
    object.insert("calls".into(), Value::Array(calls));
    Value::Object(object)
  };
  if gmail_trash {
    undo["note"] = json!(
      "On Gmail, moving out of Trash or Spam restores only the destination mailbox (Gmail puts it back in All Mail and re-applies its own labels); other labels are not restored by this undo"
    );
  }
  undo
}
