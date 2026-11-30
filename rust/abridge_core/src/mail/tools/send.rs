//! `mail_send_message` and `mail_send_draft`. Once the SMTP server accepted a message the answer says it was sent,
//! whatever happened to its Sent copy or the draft afterwards.

use abridge_mail_content::{Address, Purpose};
use abridge_mail_store::MailboxRole;
use serde_json::{Map, Value, json};

use super::args;
use super::compose;
use super::ident::{self, IdKind};
use super::write::{content_addresses, error_json, recipients_json, summary_or};
use crate::mail::account::MailAccount;
use crate::mail::error::{MailError, MailResult};
use crate::mail::ops::send::{Filed, SendOutcome};
use crate::mail::runtime::MailRuntime;

/// Composes and sends a message, then files its copy in Sent.
pub(super) fn send_message(runtime: &MailRuntime, arguments: &Value) -> MailResult<Value> {
  let prepared = compose::prepare(runtime, arguments, Purpose::Send)?;
  let account = &prepared.account;
  let composed = &prepared.composed;
  let outcome = account.send_message(&composed.bytes, &composed.recipients)?;
  let recipients = Recipients {
    from: std::slice::from_ref(&prepared.from),
    to: &prepared.to,
    cc: &prepared.cc,
    bcc: &prepared.bcc,
    envelope: &composed.recipients,
  };
  Ok(sent(account, &outcome, &composed.subject, &recipients))
}

/// Sends a saved draft exactly as saved, files it in Sent, and removes it from Drafts.
pub(super) fn send_draft(runtime: &MailRuntime, arguments: &Value) -> MailResult<Value> {
  let text = args::required_string(arguments, "message_identifier")?;
  let (account, row) = ident::resolve(runtime, IdKind::Message, text)?;
  account.require_send()?;
  let detail = account.message_detail(row)?;
  let in_drafts = detail
    .locations
    .iter()
    .any(|location| location.mailbox_role == Some(MailboxRole::Drafts));
  if !in_drafts && !detail.flags.draft {
    return Err(MailError::new(
      "not_a_draft",
      "that message is not a draft; pass a message_identifier from Drafts, or use mail_send_message. Nothing was sent",
    ));
  }
  let envelope = &detail.envelope;
  let (from, to, cc, bcc) = (
    content_addresses(&envelope.from),
    content_addresses(&envelope.to),
    content_addresses(&envelope.cc),
    content_addresses(&envelope.bcc),
  );
  let outcome = account.send_draft(row)?;
  let addresses: Vec<String> = to.iter().chain(&cc).chain(&bcc).map(|a| a.address.clone()).collect();
  let recipients = Recipients {
    from: &from,
    to: &to,
    cc: &cc,
    bcc: &bcc,
    envelope: &addresses,
  };
  Ok(sent(&account, &outcome, &envelope.subject, &recipients))
}

struct Recipients<'a> {
  /// The message's `From`.
  from: &'a [Address],
  to: &'a [Address],
  cc: &'a [Address],
  bcc: &'a [Address],
  /// Every envelope recipient address.
  envelope: &'a [String],
}

/// The sent message's summary (its Sent copy when cached), recipients, and what happened after the send.
fn sent(account: &MailAccount, outcome: &SendOutcome, subject: &str, recipients: &Recipients<'_>) -> Value {
  let (copy, saved) = match &outcome.sent_copy {
    Filed::ByServer(saved) => ("server", Some(saved)),
    Filed::Appended(saved) => ("appended", Some(saved)),
    Filed::Failed(_) => ("failed", None),
  };
  let mut answer = summary_or(
    account,
    saved.and_then(|saved| saved.message_id),
    json!({
      "subject": subject,
      "from": recipients.from.iter().map(ToString::to_string).collect::<Vec<_>>(),
    }),
  );
  answer.insert("status".to_owned(), json!("sent"));
  if recipients.envelope.iter().any(|address| account.is_own(address)) {
    // Sent to the account itself: the same message_identifier shows in Inbox and Sent once synced.
    answer.insert("inbox_copy".to_owned(), json!(true));
  }
  insert_nonempty(
    &mut answer,
    "recipients",
    recipients_json(recipients.to, recipients.cc, recipients.bcc),
  );
  let refused: Vec<&String> = recipients
    .envelope
    .iter()
    .filter(|address| {
      !outcome
        .accepted
        .iter()
        .any(|accepted| accepted.eq_ignore_ascii_case(address))
    })
    .collect();
  if !refused.is_empty() && !outcome.accepted.is_empty() {
    answer.insert("refused".to_owned(), json!(refused));
  }
  answer.insert("sent_copy".to_owned(), json!(copy));
  if let Filed::Failed(error) = &outcome.sent_copy {
    answer.insert("sent_copy_error".to_owned(), error_json(error));
  }
  match &outcome.draft_removed {
    Some(Ok(())) => {
      answer.insert("draft_removed".to_owned(), json!(true));
    }
    Some(Err(error)) => {
      answer.insert("draft_removed".to_owned(), json!(false));
      answer.insert("draft_removal_error".to_owned(), error_json(error));
    }
    None => {}
  }
  if !outcome.response.trim().is_empty() {
    answer.insert("server_response".to_owned(), json!(outcome.response.trim()));
  }
  Value::Object(answer)
}

fn insert_nonempty(map: &mut Map<String, Value>, key: &str, value: Value) {
  if value.as_object().is_some_and(|object| !object.is_empty()) {
    map.insert(key.to_owned(), value);
  }
}
