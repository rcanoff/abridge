//! Argument readers for the messages tools. The MCP layer validates the schema first; these checks keep direct
//! calls (and tests) to the same rules.

use serde_json::Value;

use super::error::MessagesError;
use super::store::unix_nanos_to_apple;

pub(crate) fn optional_string<'a>(arguments: &'a Value, key: &str) -> Result<Option<&'a str>, MessagesError> {
  match arguments.get(key) {
    None | Some(Value::Null) => Ok(None),
    Some(Value::String(text)) if !text.trim().is_empty() => Ok(Some(text.as_str())),
    _ => Err(MessagesError::invalid(format!("{key} must be a non-empty string"))),
  }
}

pub(crate) fn required_string<'a>(arguments: &'a Value, key: &str) -> Result<&'a str, MessagesError> {
  optional_string(arguments, key)?.ok_or_else(|| MessagesError::invalid(format!("{key} is required")))
}

pub(crate) fn optional_bool(arguments: &Value, key: &str) -> Result<bool, MessagesError> {
  match arguments.get(key) {
    None | Some(Value::Null) => Ok(false),
    Some(Value::Bool(value)) => Ok(*value),
    _ => Err(MessagesError::invalid(format!("{key} must be true or false"))),
  }
}

/// `limit` (default `default`, at most `max`) and `offset`.
pub(crate) fn page(arguments: &Value, default: u64, max: u64) -> Result<(usize, usize), MessagesError> {
  let limit = match arguments.get("limit") {
    None | Some(Value::Null) => default,
    Some(value) => value
      .as_u64()
      .filter(|limit| (1..=max).contains(limit))
      .ok_or_else(|| MessagesError::invalid(format!("limit must be a whole number from 1 to {max}")))?,
  };
  let offset = match arguments.get("offset") {
    None | Some(Value::Null) => 0,
    Some(value) => value
      .as_u64()
      .ok_or_else(|| MessagesError::invalid("offset must be a whole number of 0 or more"))?,
  };
  Ok((
    usize::try_from(limit).unwrap_or(usize::MAX),
    usize::try_from(offset).unwrap_or(usize::MAX),
  ))
}

/// A date bound as an Apple nanosecond timestamp, compared exclusively: an RFC 3339 instant, or a `YYYY-MM-DD` date
/// meaning that day's start in the server Mac's time zone. A date `after` includes its whole day (it is moved one
/// nanosecond earlier), so `after` today counts today's messages.
pub(crate) fn date_bound(arguments: &Value, key: &str) -> Result<Option<i64>, MessagesError> {
  let Some(text) = optional_string(arguments, key)? else {
    return Ok(None);
  };
  let text = text.trim();
  let date_only = text.len() == 10;
  let instant = if date_only {
    crate::datetime::all_day_instant(text, None).ok()
  } else {
    Some(text.to_owned())
  };
  let nanos = instant
    .as_deref()
    .and_then(crate::datetime::parse_rfc3339)
    .map(|timestamp| timestamp.as_nanosecond())
    .ok_or_else(|| {
      MessagesError::invalid(format!(
        "{key} must be an RFC 3339 instant such as 2026-11-20T09:00:00-05:00, or a date YYYY-MM-DD (the server \
         Mac's local midnight)"
      ))
    })?;
  let apple = unix_nanos_to_apple(nanos);
  Ok(Some(if date_only && key == "after" {
    apple.saturating_sub(1)
  } else {
    apple
  }))
}

#[cfg(test)]
mod tests {
  use super::{date_bound, page};
  use serde_json::json;

  #[test]
  fn reads_pages_and_rejects_out_of_range() {
    assert_eq!(page(&json!({}), 25, 100).ok(), Some((25, 0)));
    assert_eq!(
      page(&json!({ "limit": 100, "offset": 5 }), 25, 100).ok(),
      Some((100, 5))
    );
    assert!(page(&json!({ "limit": 101 }), 25, 100).is_err());
    assert!(page(&json!({ "limit": 0 }), 25, 100).is_err());
  }

  #[test]
  fn reads_instants_and_local_dates() {
    assert_eq!(
      date_bound(&json!({ "after": "2001-01-01T00:00:01Z" }), "after").ok(),
      Some(Some(1_000_000_000))
    );
    assert_eq!(
      date_bound(&json!({ "after": "2001-01-02" }), "after").ok(),
      Some(Some(86_399_999_999_999))
    );
    assert_eq!(
      date_bound(&json!({ "before": "2001-01-02" }), "before").ok(),
      Some(Some(86_400_000_000_000))
    );
    assert!(date_bound(&json!({ "after": "yesterday" }), "after").is_err());
  }
}
