//! Messages tool errors returned inside the MCP `isError` envelope: a stable snake_case code and a message that never
//! quotes message content. `candidates` carries the chats a `chat_name_ambiguous` error could mean.

use serde_json::Value;

#[derive(Debug, PartialEq, thiserror::Error)]
#[error("{message}")]
pub struct MessagesError {
  pub code: &'static str,
  pub message: String,
  pub candidates: Option<Value>,
}

impl MessagesError {
  pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
    Self {
      code,
      message: message.into(),
      candidates: None,
    }
  }

  pub(crate) fn invalid(message: impl Into<String>) -> Self {
    Self::new("invalid_arguments", message)
  }

  pub(crate) fn sql(error: &rusqlite::Error) -> Self {
    Self::new("messages_error", format!("reading the Messages store failed: {error}"))
  }

  pub(crate) fn with_candidates(mut self, candidates: Value) -> Self {
    self.candidates = Some(candidates);
    self
  }

  pub(crate) fn json_text(&self) -> String {
    self.json().to_string()
  }

  pub(crate) fn json(&self) -> Value {
    let mut value = serde_json::json!({ "code": self.code, "message": self.message });
    if let Some(candidates) = &self.candidates {
      value["candidates"] = candidates.clone();
    }
    value
  }
}

impl From<rusqlite::Error> for MessagesError {
  fn from(error: rusqlite::Error) -> Self {
    Self::sql(&error)
  }
}

impl From<crate::attachment::AttachmentError> for MessagesError {
  fn from(error: crate::attachment::AttachmentError) -> Self {
    Self::new(error.code, error.message)
  }
}
