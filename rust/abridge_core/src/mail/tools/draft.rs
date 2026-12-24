//! `mail_create_draft` and `mail_delete_draft`: drafts live in the server's Drafts mailbox.

use abridge_mail_content::Purpose;
use serde_json::{Value, json};

use super::args;
use super::compose;
use super::ident::{self, IdKind};
use super::write::{message_identifier, recipients_json, summary_or};
use crate::mail::error::MailResult;
use crate::mail::runtime::MailRuntime;

/// Composes a draft and appends it to Drafts; answers its summary and recipients.
pub(super) fn create_draft(
  runtime: &MailRuntime,
  arguments: &Value,
  review: Option<crate::approval::Review<'_>>,
) -> MailResult<Value> {
  let prepared = compose::prepare(runtime, arguments, Purpose::Draft)?;
  let account = &prepared.account;
  let destination = prepared.review(review, abridge_mail_store::MailboxRole::Drafts)?;
  let saved = account.save_draft(&prepared.composed.bytes, destination.as_ref())?;
  let fallback = json!({
    "subject": prepared.composed.subject,
    "from": [prepared.from.to_string()],
    "mailbox": saved.mailbox_path,
    "note": "the draft is saved; its message_identifier appears after the next sync",
  });
  let mut draft = summary_or(account, saved.message_id, fallback);
  let recipients = recipients_json(&prepared.to, &prepared.cc, &prepared.bcc);
  if recipients.as_object().is_some_and(|map| !map.is_empty()) {
    draft.insert("recipients".to_owned(), recipients);
  }
  draft.insert(
    "review_hint".to_owned(),
    json!(
      "show the user the recipients, subject, and body (and attachment names) of this draft, and call \
       mail_send_draft with its message_identifier only after they approve"
    ),
  );
  Ok(Value::Object(draft))
}

/// Removes a draft from Drafts.
pub(super) fn delete_draft(
  runtime: &MailRuntime,
  arguments: &Value,
  review: Option<crate::approval::Review<'_>>,
) -> MailResult<Value> {
  let text = args::required_string(arguments, "message_identifier")?;
  let (account, row) = ident::resolve(runtime, IdKind::Message, text)?;
  account.delete_draft(row, review)?;
  Ok(json!({ "deleted": message_identifier(&account, row) }))
}
