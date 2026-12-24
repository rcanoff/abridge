//! The mail write tools: drafts (`draft`), sending (`send`), and batch flag/move/delete writes (`batch`), with the
//! message composition they share (`compose`). Every error says whether anything was saved, sent, or changed.

use abridge_mail_content::Address;
use serde_json::{Map, Value, json};

use super::ident::{self, IdKind};
use super::{batch, draft, send, shape};
use crate::mail::account::MailAccount;
use crate::mail::error::{MailError, MailResult};
use crate::mail::runtime::MailRuntime;
use crate::tool_output::ToolOutput;

/// Runs a write operation (`create_draft`, `delete_draft`, `send_draft`, `send_message`, `update_messages`,
/// `move_messages`, `delete_messages`).
pub(crate) fn call(
  runtime: &MailRuntime,
  operation: &str,
  arguments: &Value,
  review: Option<crate::approval::Review<'_>>,
) -> MailResult<ToolOutput> {
  let payload = match operation {
    "create_draft" => draft::create_draft(runtime, arguments, review)?,
    "delete_draft" => draft::delete_draft(runtime, arguments, review)?,
    "send_message" => send::send_message(runtime, arguments, review)?,
    "send_draft" => send::send_draft(runtime, arguments, review)?,
    "update_messages" => batch::update_messages(runtime, arguments, review)?,
    "move_messages" => batch::move_messages(runtime, arguments, review)?,
    "delete_messages" => batch::delete_messages(runtime, arguments, review)?,
    other => {
      return Err(MailError::new(
        "unknown_operation",
        format!("mail has no write operation {other:?}; call tools/list for the mail tools. Nothing was changed"),
      ));
    }
  };
  Ok(ToolOutput::json(payload))
}

/// `{to, cc, bcc}` as `Name <address>` strings, empty lists omitted.
pub(super) fn recipients_json(to: &[Address], cc: &[Address], bcc: &[Address]) -> Value {
  let mut recipients = Map::new();
  for (key, list) in [("to", to), ("cc", cc), ("bcc", bcc)] {
    if !list.is_empty() {
      let shown: Vec<String> = list.iter().map(ToString::to_string).collect();
      recipients.insert(key.to_owned(), json!(shown));
    }
  }
  Value::Object(recipients)
}

/// Store addresses as content addresses, for display.
pub(super) fn content_addresses(list: &[abridge_mail_store::Address]) -> Vec<Address> {
  list
    .iter()
    .map(|address| Address::new(address.name.as_deref(), &address.address))
    .collect()
}

/// The message summary of a cached row, or `fallback` when the row cannot be read (a written message is reported
/// even when the cache cannot show it yet).
pub(super) fn summary_or(account: &MailAccount, row: Option<i64>, fallback: Value) -> Map<String, Value> {
  let summary = row
    .and_then(|row| account.message_detail(row).ok())
    .map(|detail| shape::message_summary(account, &detail));
  match summary.unwrap_or(fallback) {
    Value::Object(map) => map,
    _ => Map::new(),
  }
}

/// The message identifier text of a row.
pub(super) fn message_identifier(account: &MailAccount, row: i64) -> String {
  ident::format(IdKind::Message, account.identifier(), row)
}

/// `{code, message}` of an error, for per-item and partial outcomes.
pub(super) fn error_json(error: &MailError) -> Value {
  json!({ "code": error.code, "message": error.message })
}
