//! `mail_update_messages`, `mail_move_messages`, `mail_delete_messages`: per-account writes over a selection
//! (identifiers, or every message a `search` matches, at most 1,000 per call), with `dry_run`. Identifier selections
//! answer per message; `search` selections answer counts, top senders, the date range, and a sample (`batch_report`).
//! The call fails only when no message was changed or already as asked. Every answer says how to undo it.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use crate::approval::{Refusal, Review};
use crate::mail::ops::approval::{BatchScope, CheckedBatch, Destination};
use abridge_mail_store::MailboxRole;
use serde_json::{Map, Value, json};

use super::args::{self, invalid};
use super::batch_report;
use super::selection::{SELECTION_CAP, SelectionOrder, resolve_selection};
use super::sync_note::{NoteFor, sync_note};
use super::write::{error_json, message_identifier};
use crate::mail::account::MailAccount;
use crate::mail::error::{MailError, MailResult};
use crate::mail::ops::write::{FlagWrite, ItemOutcome, Source};
use crate::mail::runtime::MailRuntime;

/// What a bulk tool does.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action<'a> {
  Update(FlagWrite),
  Move { mailbox: &'a str, create: bool },
  Delete,
}

impl Action<'_> {
  pub(super) const fn done_key(self) -> &'static str {
    match self {
      Self::Update(_) => "updated",
      Self::Move { .. } => "moved",
      Self::Delete => "deleted",
    }
  }
}

/// Sets `read` and/or `flagged`.
pub(super) fn update_messages(
  runtime: &MailRuntime,
  arguments: &Value,
  review: Option<Review<'_>>,
) -> MailResult<Value> {
  let write = FlagWrite {
    seen: args::boolean(arguments, "read"),
    flagged: args::boolean(arguments, "flagged"),
  };
  if write.seen.is_none() && write.flagged.is_none() {
    return Err(invalid("pass read and/or flagged; nothing was changed"));
  }
  run(runtime, arguments, Action::Update(write), review)
}

/// Moves to a mailbox path or role word, creating the path with `create_mailbox`.
pub(super) fn move_messages(runtime: &MailRuntime, arguments: &Value, review: Option<Review<'_>>) -> MailResult<Value> {
  let mailbox = arguments
    .get("mailbox")
    .and_then(Value::as_str)
    .filter(|path| !path.trim().is_empty())
    .ok_or_else(|| {
      invalid("pass mailbox: a path from mail_list_mailboxes or a role word such as archive; nothing was changed")
    })?;
  let create = args::boolean(arguments, "create_mailbox").unwrap_or(false);
  run(runtime, arguments, Action::Move { mailbox, create }, review)
}

/// Moves to Trash; nothing is deleted permanently.
pub(super) fn delete_messages(
  runtime: &MailRuntime,
  arguments: &Value,
  review: Option<Review<'_>>,
) -> MailResult<Value> {
  let mut answer = run(runtime, arguments, Action::Delete, review)?;
  if let Some(map) = answer.as_object_mut() {
    map.insert("deletion".to_owned(), json!("trash"));
  }
  Ok(answer)
}

fn run(runtime: &MailRuntime, arguments: &Value, action: Action<'_>, review: Option<Review<'_>>) -> MailResult<Value> {
  let selection = resolve_selection(runtime, arguments, SELECTION_CAP, SelectionOrder::Newest)?;
  let search = arguments.get("search").filter(|search| !search.is_null());
  let by_search = search.is_some();
  if let Some(search) = search
    && selection.matched == 0
  {
    let mut error = MailError::new("nothing_matched", "no message matched the search; nothing was changed");
    if let Some(senders) = super::selection::senders_in_scope(runtime, search) {
      error.message.push_str(
        ". senders_in_scope lists who sent the newest mail in that scope without the from/to filter (not \
         matches; counts are among the newest 2000 messages in scope, not totals), to correct from or to (an \
         address or @domain matches exactly)",
      );
      error = error.with_detail("senders_in_scope", senders);
    }
    return Err(error);
  }
  let note = search.and_then(|search| {
    let accounts = args::accounts(runtime, search).ok()?;
    sync_note(&accounts, NoteFor::Search)
  });
  let dry_run = args::boolean(arguments, "dry_run").unwrap_or(false);
  let copies = arguments
    .get("source_copies")
    .map(|values| {
      let tokens = values
        .as_array()
        .ok_or_else(|| invalid("pass the list of source_copies from undo; nothing was changed"))?;
      let copies = tokens
        .iter()
        .filter_map(Value::as_str)
        .filter(|token| !token.is_empty())
        .collect::<HashSet<_>>();
      if copies.len() != tokens.len() {
        return Err(invalid("pass source_copies unchanged from undo; nothing was changed"));
      }
      Ok(copies)
    })
    .transpose()?;
  let source = arguments
    .get("source_mailbox")
    .and_then(Value::as_str)
    .map(|path| Source {
      path,
      copies: copies.as_ref(),
    });
  if action == Action::Delete && (source.is_some() || copies.is_some()) {
    return Err(invalid(
      "source_mailbox and source_copies are for updates and moves only; nothing was changed",
    ));
  }
  if let Some(copies) = &copies
    && (source.is_none() || copies.is_empty() || by_search || arguments.get("thread_identifiers").is_some())
  {
    return Err(invalid(
      "pass source_copies unchanged with the undo message_identifiers and source_mailbox; nothing was changed",
    ));
  }
  let review = review.filter(|review| {
    !dry_run
      && selection
        .groups
        .iter()
        .any(|(account, rows)| !rows.is_empty() && review.for_account(account.identifier()))
  });
  let scopes = review
    .map(|review| review_selection(review, &selection, action, source))
    .transpose()?;
  let before = (by_search || dry_run).then(|| batch_report::before(&selection));
  let archive = if copies.is_some() {
    None
  } else {
    batch_report::gmail_archive(action, &selection)
  };
  let mut undo = BTreeMap::new();
  let mut done = Vec::new();
  let mut unchanged = Vec::new();
  let mut failed: Vec<(String, MailError)> = Vec::new();
  for (index, (account, rows)) in selection.groups.iter().enumerate() {
    let scope = scopes.as_ref().map(|(scopes, execution)| CheckedBatch {
      scope: &scopes[index],
      execution,
    });
    match write(account, rows, action, source, dry_run, scope) {
      Ok(outcomes) => {
        for outcome in outcomes {
          let identifier = message_identifier(account, outcome.message_id);
          let changed = outcome.would_change || !outcome.changes.is_empty();
          if let Some(error) = outcome.error {
            if !changed {
              failed.push((identifier, error));
              continue;
            }
            let message = if dry_run {
              "only some copies could be previewed; nothing was changed"
            } else {
              "only some changes were confirmed; undo covers those changes. Check the message before retrying"
            };
            failed.push((identifier.clone(), MailError::new(error.code, message)));
          }
          if !changed {
            unchanged.push(identifier);
          } else {
            if !dry_run {
              for (change, copy) in outcome.changes {
                undo
                  .entry(change)
                  .or_insert_with(Vec::new)
                  .push((identifier.clone(), copy));
              }
            }
            done.push(identifier);
          }
        }
      }
      Err(error) => failed.extend(
        rows
          .iter()
          .map(|row| (message_identifier(account, *row), error.clone())),
      ),
    }
  }
  if done.is_empty() && unchanged.is_empty() {
    return Err(nothing_succeeded(&failed));
  }
  let mut answer = if let Some(before) = before {
    if dry_run {
      batch_report::dry_run(action, &selection, &before, done, unchanged.len())
    } else {
      batch_report::search_summary(action, &selection, &before, &done, unchanged.len())
    }
  } else {
    let mut answer = Map::new();
    // An archive on Gmail always says what moved and what was already out of INBOX, even when one side is empty.
    for (key, list) in [(action.done_key(), done), ("unchanged", unchanged)] {
      if archive.is_some() || !list.is_empty() {
        answer.insert(key.to_owned(), Value::from(list));
      }
    }
    answer
  };
  if !failed.is_empty() {
    let items: Vec<Value> = failed
      .iter()
      .map(|(identifier, error)| {
        let mut item = error_json(error);
        if let Some(map) = item.as_object_mut() {
          map.insert("identifier".to_owned(), json!(identifier));
        }
        item
      })
      .collect();
    answer.insert("failed".to_owned(), Value::Array(items));
  }
  batch_report::put_selection_limits(&mut answer, &selection);
  if let Some(note) = note {
    answer.insert("sync_note".into(), json!(note));
  }
  if let Some(meaning) = archive {
    answer.insert("archive_meaning".into(), json!(meaning));
  }
  if let Some(junk) = batch_report::junk_note(action, &selection) {
    answer.insert("junk_note".into(), json!(junk));
  }
  if !undo.is_empty() {
    answer.insert("undo".to_owned(), batch_report::undo(undo));
  }
  Ok(Value::Object(answer))
}

fn review_selection(
  review: Review<'_>,
  selection: &super::selection::Selection,
  action: Action<'_>,
  source: Option<Source<'_>>,
) -> MailResult<(Vec<BatchScope>, crate::approval::Execution)> {
  let mut scopes = Vec::with_capacity(selection.groups.len());
  let mut accounts = Vec::with_capacity(selection.groups.len());
  for (account, rows) in &selection.groups {
    let destination = match action {
      Action::Update(_) => None,
      Action::Delete => Some(Destination::existing(
        &account
          .read(|store| store.mailbox_by_role(MailboxRole::Trash))?
          .ok_or(Refusal::Changed)?,
      )),
      Action::Move { mailbox, create } => {
        let target = account.move_destination(mailbox, source)?;
        Some(match target {
          Some(target) => Destination::existing(&target),
          None if create && source.is_none_or(|s| s.copies.is_none()) => Destination::new(mailbox.trim(), None),
          None => return Err(Refusal::Changed.into()),
        })
      }
    };
    let (scope, display) = BatchScope::capture(account, rows, destination, source)?;
    scopes.push(scope);
    accounts.push(display);
  }
  let mut display = json!({"accounts":accounts});
  if let Some(source) = source {
    display["source_mailbox"] = json!(source.path);
  }
  if let Action::Update(flags) = action {
    if let Some(seen) = flags.seen {
      display["read"] = json!(seen);
    }
    if let Some(flagged) = flags.flagged {
      display["flagged"] = json!(flagged);
    }
  }
  review.present(display)?;
  // Never rerun the selector. Check every group before the first change, then again under its guards.
  for (scope, (account, _)) in scopes.iter().zip(&selection.groups) {
    scope.recheck(account)?;
  }
  Ok((scopes, review.execution()?))
}

fn write(
  account: &Arc<MailAccount>,
  rows: &[i64],
  action: Action<'_>,
  source: Option<Source<'_>>,
  dry_run: bool,
  scope: Option<CheckedBatch<'_>>,
) -> MailResult<Vec<ItemOutcome>> {
  match action {
    Action::Update(flags) => account.set_flags(rows, flags, source, dry_run, scope),
    Action::Move { mailbox, create } => account.move_messages(rows, mailbox, source, create, dry_run, scope),
    Action::Delete => account.trash_messages(rows, dry_run, scope),
  }
}

/// The error of a batch where every message failed: that error when they all share it, else one listing each.
fn nothing_succeeded(failed: &[(String, MailError)]) -> MailError {
  match failed {
    [] => MailError::new(
      "nothing_matched",
      "no message matched the selection; nothing was changed",
    ),
    [(_, first), rest @ ..] if rest.iter().all(|(_, error)| error == first) => first.clone(),
    _ => {
      let details: Vec<String> = failed
        .iter()
        .take(20)
        .map(|(identifier, error)| format!("{identifier}: {} ({})", error.message, error.code))
        .collect();
      MailError::new(
        "batch_failed",
        format!(
          "no changes were confirmed; check before retrying: {}",
          details.join("; ")
        ),
      )
    }
  }
}
