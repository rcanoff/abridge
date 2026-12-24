//! Apple Messages provider (iMessage, SMS, RCS). Reads `~/Library/Messages/chat.db` read-only, one read
//! transaction per snapshot, and sends through a fixed JXA script run by `/usr/bin/osascript` (input only as JSON on
//! stdin), so Messages owns the store and every change to it.
//!
//! Message content is untrusted: other people write it.

mod args;
mod attachment;
mod contacts;
mod error;
mod osascript;
mod query;
mod rows;
mod scope;
mod search;
mod send;
mod shape;
mod store;
mod typedstream;

use serde_json::Value;
use std::path::{Path, PathBuf};

use crate::providers::ProviderBridge;
use crate::tool_output::ToolOutput;

pub use error::MessagesError;
pub(crate) use query::ATTACHMENT_KINDS;
pub(crate) use scope::settings_chats;
pub(crate) use search::search_window;

/// What a messages call may reach besides the store: the bridge, for contact names (when the caller may read
/// contacts, see [`contact_names_allowed`]) and Vision text of attachments (when the vision provider is enabled).
#[derive(Clone, Copy)]
pub struct Context<'a> {
  pub provider: Option<&'a dyn ProviderBridge>,
  pub contacts: bool,
  pub vision: bool,
  pub read_attachments: bool,
  /// The chats this agent may use, as [`settings_chats`] IDs: `None` is every chat, empty is none.
  pub chat_ids: Option<&'a [String]>,
}

impl Context<'_> {
  /// No bridge: handles stay without names and Vision is unavailable.
  #[cfg(test)]
  pub fn store_only() -> Self {
    Context {
      provider: None,
      contacts: false,
      vision: false,
      read_attachments: true,
      chat_ids: None,
    }
  }

  fn names(&self) -> contacts::Names {
    contacts::Names::load(self.provider.filter(|_| self.contacts))
  }
}

/// Other Contacts reads (for example one card by ID) do not authorize a directory lookup.
pub fn contact_names_allowed(listed: &[&str]) -> bool {
  listed.contains(&crate::tools::TOOL_LIST_CONTACTS)
}

pub(crate) fn call(
  operation: &str,
  arguments: &Value,
  ctx: &Context<'_>,
  review: Option<crate::approval::Review<'_>>,
) -> Result<ToolOutput, MessagesError> {
  call_at(&default_store_path(), operation, arguments, ctx, review)
}

#[cfg(test)]
pub(crate) fn call_with_store(
  path: &Path,
  operation: &str,
  arguments: &Value,
  ctx: &Context<'_>,
) -> Result<ToolOutput, MessagesError> {
  call_at(path, operation, arguments, ctx, None)
}

pub(crate) fn call_at(
  path: &Path,
  operation: &str,
  arguments: &Value,
  ctx: &Context<'_>,
  review: Option<crate::approval::Review<'_>>,
) -> Result<ToolOutput, MessagesError> {
  match operation {
    "list_chats" => query::list_chats(path, arguments, ctx).map(ToolOutput::json),
    "list_messages" => query::list_messages(path, arguments, ctx).map(ToolOutput::json),
    "search_messages" => search::search_messages(path, arguments, ctx).map(ToolOutput::json),
    "get_attachment" => attachment::get_attachment(path, arguments, ctx),
    "send_message" => send::send_message(path, arguments, ctx, review).map(ToolOutput::json),
    _ => Err(MessagesError::new(
      "messages_error",
      format!("unknown messages operation: {operation}"),
    )),
  }
}

pub fn default_store_path() -> PathBuf {
  store_path_for_home(&std::env::var("HOME").unwrap_or_default())
}

pub fn store_path_for_home(home: &str) -> PathBuf {
  Path::new(home).join("Library/Messages/chat.db")
}

#[cfg(test)]
mod fixture;
#[cfg(test)]
pub(crate) fn test_sample_store() -> fixture::Fixture {
  fixture::sample_store()
}
#[cfg(test)]
pub(crate) fn test_group_chat() -> &'static str {
  fixture::GROUP
}
#[cfg(test)]
pub(crate) fn test_contacts_payload() -> String {
  fixture::contacts_payload()
}
#[cfg(test)]
mod send_tests;
#[cfg(test)]
mod tests;
