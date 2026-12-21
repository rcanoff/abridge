//! Agent-facing identifiers (`<account>.m<n>`, `.t<n>`, `.f<n>`) and resolving the message lists batch tools take.

use std::sync::Arc;

use abridge_mail_store::{Identifier, IdentifierKind};
use serde_json::Value;

use crate::mail::account::MailAccount;
use crate::mail::error::{MailError, MailResult};
use crate::mail::runtime::MailRuntime;

/// What an identifier names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IdKind {
  Message,
  Thread,
  Attachment,
}

impl IdKind {
  const fn store(self) -> IdentifierKind {
    match self {
      Self::Message => IdentifierKind::Message,
      Self::Thread => IdentifierKind::Thread,
      Self::Attachment => IdentifierKind::Attachment,
    }
  }

  const fn noun(self) -> &'static str {
    match self {
      Self::Message => "message_identifier",
      Self::Thread => "thread_identifier",
      Self::Attachment => "attachment_identifier",
    }
  }

  const fn example(self) -> &'static str {
    match self {
      Self::Message => "<account>.m<n>, such as ab12cd34.m42",
      Self::Thread => "<account>.t<n>, such as ab12cd34.t7",
      Self::Attachment => "<account>.f<n>, such as ab12cd34.f3",
    }
  }
}

/// Parses an identifier of `kind` into (account identifier, row id).
pub(crate) fn parse(kind: IdKind, text: &str) -> MailResult<(String, i64)> {
  match Identifier::parse(text.trim()) {
    Some(id) if id.kind == kind.store() => Ok((id.account, id.row_id)),
    _ => Err(MailError::new(
      "invalid_identifier",
      format!(
        "{text:?} is not a {}; pass one in the form {} as mail tools return it. Nothing was changed or sent",
        kind.noun(),
        kind.example()
      ),
    )),
  }
}

/// Formats an identifier of `kind`.
pub(crate) fn format(kind: IdKind, account: &str, row: i64) -> String {
  let letter = match kind {
    IdKind::Message => 'm',
    IdKind::Thread => 't',
    IdKind::Attachment => 'f',
  };
  format!("{account}.{letter}{row}")
}

/// Parses an identifier and finds its account.
pub(crate) fn resolve(runtime: &MailRuntime, kind: IdKind, text: &str) -> MailResult<(Arc<MailAccount>, i64)> {
  let (account, row) = parse(kind, text)?;
  let account = runtime
    .accounts()
    .iter()
    .find(|candidate| candidate.identifier() == account)
    .cloned()
    .ok_or_else(|| {
      MailError::new(
        "account_not_found",
        format!("{text:?} belongs to no configured mail account; list threads or search again for current identifiers. Nothing was changed or sent"),
      )
    })?;
  Ok((account, row))
}

/// Compose can reference several originals. Check the read on each source, not on the sending address.
pub(super) fn resolve_source(runtime: &MailRuntime, kind: IdKind, text: &str) -> MailResult<(Arc<MailAccount>, i64)> {
  let (account, row) = resolve(runtime, kind, text)?;
  let tool = match kind {
    IdKind::Message => crate::tools::TOOL_MAIL_GET_MESSAGE,
    IdKind::Thread => crate::tools::TOOL_MAIL_GET_THREAD,
    IdKind::Attachment => crate::tools::TOOL_MAIL_GET_ATTACHMENT,
  };
  if !runtime.allows(account.identifier(), tool) {
    return Err(MailError::access_denied());
  }
  Ok((account, row))
}

/// Reads `message_identifiers` and/or `thread_identifiers` (a thread stands for all its messages), grouped by
/// account in configuration order, without duplicates.
pub(crate) fn resolve_messages(
  runtime: &MailRuntime,
  arguments: &Value,
) -> MailResult<Vec<(Arc<MailAccount>, Vec<i64>)>> {
  let messages = strings(arguments, "message_identifiers");
  let threads = strings(arguments, "thread_identifiers");
  if messages.is_empty() && threads.is_empty() {
    return Err(MailError::new(
      "invalid_arguments",
      "pass message_identifiers or thread_identifiers (or both); nothing was changed",
    ));
  }
  let mut groups: Vec<(Arc<MailAccount>, Vec<i64>)> = Vec::new();
  let mut push = |account: Arc<MailAccount>, row: i64| {
    let position = match groups.iter().position(|(known, _)| Arc::ptr_eq(known, &account)) {
      Some(position) => position,
      None => {
        groups.push((account, Vec::new()));
        groups.len() - 1
      }
    };
    let rows = &mut groups[position].1;
    if !rows.contains(&row) {
      rows.push(row);
    }
  };
  for text in messages {
    let (account, row) = resolve(runtime, IdKind::Message, text)?;
    push(account, row);
  }
  for text in threads {
    let (account, thread) = resolve(runtime, IdKind::Thread, text)?;
    let detail = account.read(|store| store.thread(thread))?.ok_or_else(|| {
      MailError::new(
        "thread_not_found",
        format!("no cached thread {text:?}; list threads or search again for current identifiers. Nothing was changed"),
      )
    })?;
    for message in detail.messages {
      push(account.clone(), message.id);
    }
  }
  groups.sort_by_key(|(account, _)| {
    runtime
      .accounts()
      .iter()
      .position(|known| Arc::ptr_eq(known, account))
      .unwrap_or(usize::MAX)
  });
  Ok(groups)
}

fn strings<'a>(arguments: &'a Value, key: &str) -> Vec<&'a str> {
  arguments
    .get(key)
    .and_then(Value::as_array)
    .map(|items| items.iter().filter_map(Value::as_str).collect())
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn round_trips_each_kind() {
    for kind in [IdKind::Message, IdKind::Thread, IdKind::Attachment] {
      let text = format(kind, "ab12cd34", 42);
      assert_eq!(parse(kind, &text).unwrap(), ("ab12cd34".to_owned(), 42));
    }
  }

  #[test]
  fn rejects_the_wrong_kind_and_names_the_form() {
    let error = parse(IdKind::Message, "ab12cd34.t4").unwrap_err();
    assert_eq!(error.code, "invalid_identifier");
    assert!(error.message.contains("<account>.m<n>"));
    assert!(parse(IdKind::Thread, "nope").is_err());
  }
}
