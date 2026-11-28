//! Argument readers for the mail tools. Arguments arrive already validated against the tool's schema and coerced
//! (integers, booleans, and lists are real JSON types), so these readers only pick values and choose accounts.

use std::sync::Arc;

use serde_json::Value;

use crate::mail::account::MailAccount;
use crate::mail::error::{MailError, MailResult};
use crate::mail::runtime::MailRuntime;

/// An `invalid_arguments` error; `message` says what to pass instead.
pub(crate) fn invalid(message: impl Into<String>) -> MailError {
  MailError::new("invalid_arguments", message)
}

/// A string argument with surrounding whitespace removed; `None` when absent or blank.
pub(crate) fn string<'a>(arguments: &'a Value, key: &str) -> Option<&'a str> {
  arguments
    .get(key)
    .and_then(Value::as_str)
    .map(str::trim)
    .filter(|text| !text.is_empty())
}

/// A required string argument.
pub(crate) fn required_string<'a>(arguments: &'a Value, key: &str) -> MailResult<&'a str> {
  string(arguments, key).ok_or_else(|| invalid(format!("pass {key}; nothing was changed or sent")))
}

pub(crate) fn boolean(arguments: &Value, key: &str) -> Option<bool> {
  arguments.get(key).and_then(Value::as_bool)
}

/// A non-negative integer argument, `default` when absent, capped at `max`.
pub(crate) fn count(arguments: &Value, key: &str, default: usize, max: usize) -> usize {
  arguments
    .get(key)
    .and_then(Value::as_u64)
    .map_or(default, |value| usize::try_from(value).unwrap_or(usize::MAX))
    .min(max)
}

/// A list-of-strings argument, blank entries dropped.
pub(crate) fn strings(arguments: &Value, key: &str) -> Vec<String> {
  arguments
    .get(key)
    .and_then(Value::as_array)
    .map(|items| {
      items
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
        .collect()
    })
    .unwrap_or_default()
}

/// The accounts a read covers: the one `account` names, else every account.
pub(crate) fn accounts(runtime: &MailRuntime, arguments: &Value) -> MailResult<Vec<Arc<MailAccount>>> {
  match string(arguments, "account") {
    Some(reference) => runtime.account(reference).map(|account| vec![account]),
    None => Ok(runtime.accounts().to_vec()),
  }
}

/// The one account a write uses: `account`, else the only configured account.
pub(crate) fn single_account(runtime: &MailRuntime, arguments: &Value) -> MailResult<Arc<MailAccount>> {
  if let Some(reference) = string(arguments, "account") {
    return runtime.account(reference);
  }
  match runtime.accounts() {
    [only] => Ok(only.clone()),
    accounts => {
      let choices = accounts
        .iter()
        .map(|account| format!("{} ({})", account.identifier(), account.address()))
        .collect::<Vec<_>>()
        .join(", ");
      Err(invalid(format!(
        "more than one mail account is configured; pass account as one of: {choices}. Nothing was changed or sent"
      )))
    }
  }
}
