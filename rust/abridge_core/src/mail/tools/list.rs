//! `mail_list_accounts` and `mail_list_mailboxes`, plus the mailbox lookup errors other tools share.

use std::sync::Arc;

use serde_json::{Value, json};

use super::args;
use super::shape;
use crate::mail::account::MailAccount;
use crate::mail::error::{MailError, MailResult};
use crate::mail::runtime::MailRuntime;

pub(super) fn list_accounts(runtime: &MailRuntime) -> Value {
  // Counts come from the cache; ask for a background probe so the next read sees fresh ones.
  runtime.accounts().iter().for_each(|account| account.request_probe());
  json!({ "accounts": runtime.accounts().iter().map(|account| shape::account(runtime, account)).collect::<Vec<_>>() })
}

pub(super) fn list_mailboxes(runtime: &MailRuntime, arguments: &Value) -> MailResult<Value> {
  let accounts = args::accounts(runtime, arguments)?;
  let single = accounts.len() == 1;
  let mut mailboxes = Vec::new();
  let mut errors = Vec::new();
  for account in &accounts {
    account.request_probe();
    match account.read(|store| store.mailboxes()) {
      Ok(list) => mailboxes.extend(list.iter().map(|mailbox| shape::mailbox(account, mailbox))),
      Err(error) if single => return Err(error),
      Err(error) => errors.push(account_error(account, &error)),
    }
  }
  let mut object = serde_json::Map::new();
  object.insert("mailboxes".into(), Value::Array(mailboxes));
  shape::put(&mut object, "account_errors", Value::Array(errors));
  Ok(Value::Object(object))
}

/// `mailbox_not_found`, listing the role words and the accounts' closest paths.
pub(crate) fn mailbox_not_found(accounts: &[Arc<MailAccount>], reference: &str) -> MailError {
  let paths: Vec<String> = accounts
    .iter()
    .filter_map(|account| account.read(|store| store.mailboxes()).ok())
    .flatten()
    .map(|mailbox| mailbox.path)
    .collect();
  crate::mail::mailbox_ref::mailbox_not_found(&paths, reference)
}

pub(crate) fn account_error(account: &MailAccount, error: &MailError) -> Value {
  json!({ "account": account.identifier(), "code": error.code, "message": error.message })
}
