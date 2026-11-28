//! `mail_get_message` with `format: headers`: the full header block fetched from the server on demand (works
//! before the body is cached, never marks the message read), unfolded and decoded, with the facts
//! `abridge_mail_content::analyze_headers` reads from it. Header content is untrusted sender data.

use std::sync::Arc;

use abridge_mail_content::{AuthResult, HeaderReport, analyze_headers};
use serde_json::{Map, Value, json};

use super::shape;
use crate::mail::account::MailAccount;
use crate::mail::error::MailResult;

/// Largest header block fetched; longer blocks come back cut with `headers_truncated`.
pub(crate) const MAX_HEADER_BYTES: usize = 256 * 1024;

pub(super) fn get_headers(account: &Arc<MailAccount>, message_id: i64) -> MailResult<Value> {
  let detail = account.readable_message(message_id)?;
  let (raw, truncated) = account.fetch_header(message_id, MAX_HEADER_BYTES)?;
  let report = analyze_headers(&raw);
  let mut object = match shape::message_summary(account, &detail) {
    Value::Object(object) => object,
    _ => Map::new(),
  };
  object.remove("snippet");
  shape::put(&mut object, "headers", json!(report.text));
  shape::put(&mut object, "headers_truncated", json!(truncated));
  put_report(&mut object, &report);
  Ok(Value::Object(object))
}

fn outcome(result: Option<&AuthResult>) -> Value {
  result.map_or(Value::Null, |result| {
    let mut object = Map::new();
    object.insert("result".into(), json!(result.result));
    shape::put(&mut object, "detail", json!(result.detail));
    Value::Object(object)
  })
}

fn put_report(object: &mut Map<String, Value>, report: &HeaderReport) {
  if let Some(auth) = &report.authentication {
    let mut summary = Map::new();
    summary.insert("authserv_domain".into(), json!(auth.authserv_domain));
    summary.insert("authserv_ids".into(), json!(auth.authserv_ids));
    shape::put(&mut summary, "spf", outcome(auth.spf.as_ref()));
    shape::put(&mut summary, "dkim", outcome(auth.dkim.as_ref()));
    shape::put(&mut summary, "dmarc", outcome(auth.dmarc.as_ref()));
    object.insert("authentication".into(), Value::Object(summary));
  }
  let signatures: Vec<Value> = report
    .dkim_signatures
    .iter()
    .map(|signature| {
      let mut item = Map::new();
      item.insert("domain".into(), json!(signature.domain));
      shape::put(&mut item, "selector", json!(signature.selector));
      Value::Object(item)
    })
    .collect();
  shape::put(object, "dkim_signatures", Value::Array(signatures));
  shape::put(object, "return_path", json!(report.return_path));
  shape::put(object, "message_id", json!(report.message_id));
  shape::put(object, "reply_to", json!(report.reply_to));
  let hops: Vec<Value> = report
    .received
    .iter()
    .map(|hop| {
      let mut item = Map::new();
      shape::put(&mut item, "from", json!(hop.from));
      shape::put(&mut item, "by", json!(hop.by));
      shape::put(&mut item, "with", json!(hop.with));
      shape::put(&mut item, "date", json!(hop.date.map(shape::date)));
      Value::Object(item)
    })
    .collect();
  shape::put(object, "received", Value::Array(hops));
  shape::put(object, "mismatches", json!(report.mismatches));
}
