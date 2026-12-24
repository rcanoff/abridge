//! Provider-local mail errors: a stable snake_case code and a message that says what to do next and whether anything
//! was changed or sent. Messages never carry credentials, keys, or message content.

use abridge_mail_content::{ComposeError, ContentError};
use abridge_mail_net::MailNetError;
use abridge_mail_store::StoreError;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub(crate) struct MailError {
  pub(crate) code: &'static str,
  pub(crate) message: String,
  /// Extra fields of the error item that help the agent retry (for example `top_senders`).
  pub(crate) details: Option<serde_json::Map<String, serde_json::Value>>,
}

impl MailError {
  pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
    Self {
      code,
      message: message.into(),
      details: None,
    }
  }

  /// Adds `key` to the error item.
  pub(crate) fn with_detail(mut self, key: &str, value: serde_json::Value) -> Self {
    self
      .details
      .get_or_insert_with(serde_json::Map::new)
      .insert(key.to_owned(), value);
    self
  }

  /// `{"code","message", …details}` as JSON text, the error item of a tool result.
  pub(crate) fn json_text(&self) -> String {
    let mut object = self.details.clone().unwrap_or_default();
    object.insert("code".into(), serde_json::json!(self.code));
    object.insert("message".into(), serde_json::json!(self.message));
    serde_json::Value::Object(object).to_string()
  }

  pub(crate) fn no_accounts() -> Self {
    Self::new(
      "mail_not_configured",
      "no mail account is configured; add one in ABridge's Mail settings, then call tools/list again",
    )
  }

  pub(crate) fn access_denied() -> Self {
    Self::new(
      "capability_disabled",
      "these operations require additional agent access on the same mail account; nothing was changed or sent",
    )
  }

  /// A network error from a read: nothing on the server changed.
  pub(crate) fn net(error: &MailNetError) -> Self {
    Self::new(error.code(), error.to_string())
  }

  /// A network error from a write; `MailNetError` messages already say whether anything was changed or sent.
  pub(crate) fn net_write(error: &MailNetError) -> Self {
    Self::net(error)
  }

  pub(crate) fn store(error: &StoreError) -> Self {
    Self::new(error.code(), error.to_string())
  }

  pub(crate) fn content(error: &ContentError) -> Self {
    Self::new(error.code(), error.to_string())
  }

  pub(crate) fn compose(error: &ComposeError) -> Self {
    Self::new(error.code(), error.to_string())
  }

  pub(crate) fn account_not_found(reference: &str) -> Self {
    Self::new(
      "account_not_found",
      format!(
        "no available mail account matches {reference:?}; check this agent's access. Nothing was changed or sent"
      ),
    )
  }

  pub(crate) fn write_disabled(address: &str) -> Self {
    Self::new(
      "account_write_disabled",
      format!(
        "drafts and changes are turned off for {address}; check this agent's Mail access in ABridge. \
         Nothing was changed"
      ),
    )
  }

  pub(crate) fn send_disabled(address: &str) -> Self {
    Self::new(
      "account_send_disabled",
      format!("sending is turned off for {address}; check this agent's Mail access in ABridge. Nothing was sent"),
    )
  }

  pub(crate) fn store_unavailable() -> Self {
    Self::new(
      "mail_cache_unavailable",
      "the account's local cache is still opening; try again in a moment. Nothing was changed",
    )
  }

  /// `account` and `id` rebuild the identifier the caller passed (`<account>.m<n>`).
  pub(crate) fn message_not_found(account: &str, id: i64) -> Self {
    Self::new(
      "message_not_found",
      format!(
        "no cached message {account}.m{id}; search or list threads again for current identifiers. Nothing was \
         changed or sent"
      ),
    )
  }

  /// A cached message with no location left on the server (deleted, a removed draft, or moved away and expunged).
  pub(crate) fn message_gone(account: &str, id: i64) -> Self {
    Self::new(
      "message_not_found",
      format!(
        "{account}.m{id} was deleted or is no longer in any mailbox on the server; search or list threads again \
         for current identifiers. Nothing was changed or sent"
      ),
    )
  }

  /// `account` and `id` rebuild the identifier the caller passed (`<account>.f<n>`).
  pub(crate) fn attachment_not_found(account: &str, id: i64) -> Self {
    Self::new(
      "attachment_not_found",
      format!(
        "no cached attachment {account}.f{id}; read the message again for current attachment identifiers. Nothing \
         was changed"
      ),
    )
  }

  pub(crate) fn not_on_server() -> Self {
    Self::new(
      "message_not_on_server",
      "the message is no longer in any mailbox on the server; list threads again. Nothing was changed",
    )
  }

  pub(crate) fn mailbox_changed(path: &str) -> Self {
    Self::new(
      "mailbox_changed",
      format!(
        "{path} was reset on the server (new UIDVALIDITY); it is resyncing, so try again shortly. Nothing was changed"
      ),
    )
  }

  pub(crate) fn auth_failed() -> Self {
    Self::new(
      "auth_failed",
      "the mail server rejected the saved password; update it in ABridge's Mail settings. Nothing was changed or sent",
    )
  }

  pub(crate) fn shutting_down() -> Self {
    Self::new("server_stopping", "the server is stopping; nothing was changed or sent")
  }
}

pub(crate) type MailResult<T> = Result<T, MailError>;
