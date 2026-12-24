//! The mail MCP tools: argument handling, agent-facing shapes, and one module per tool group. Every call blocks (tool
//! calls run in `spawn_blocking`).
//!
//! - `ident`: identifiers and batch message resolution; `args`: argument readers and account selection.
//! - `shape`: account, mailbox, thread, message, and attachment shapes; `cards`: attachment cards, snippets, and
//!   bodies on list cards and search hits; `scope`: one mailbox or `all`; `kinds`: the `attachment_kind` filter.
//! - `list`: `list_accounts`, `list_mailboxes`; `threads`: `list_threads`; `thread`: `get_thread`; `message`:
//!   `get_message` (Markdown); `export`: its `eml`/`html`/`pdf` files; `search` (with `search_rank`):
//!   `search_messages`.
//! - `export_messages` (with `export_run`, `export_attach`, `export_parts`, `export_finish`, `export_dest`,
//!   `export_fetch`, `export_index`, `export_names`, `export_pdf`, `export_zip`):
//!   `export_messages`, many messages to files in a new folder.
//! - `attachment`: `get_attachment`; `write` (with `compose`, `draft`, `send`, `batch`): drafts, sending, and batch
//!   flag/move/delete writes.

pub(crate) mod args;
mod attachment;
mod attachment_image;
mod attachment_shape;
#[cfg(test)]
mod attachment_tests;
mod attachment_text;
mod batch;
mod batch_report;
mod cards;
mod compose;
mod draft;
mod export;
mod export_attach;
pub(crate) mod export_dest;
mod export_fetch;
mod export_finish;
pub(crate) mod export_index;
pub(crate) mod export_messages;
pub(crate) mod export_names;
mod export_parts;
mod export_pdf;
pub(crate) mod export_run;
pub(crate) mod export_zip;
mod headers;
pub(crate) mod ident;
mod kinds;
mod list;
mod message;
mod scope;
pub(crate) mod search;
mod search_rank;
pub(crate) mod selection;
mod send;
pub(crate) mod shape;
pub(crate) mod sync_note;
mod thread;
mod threads;
mod write;

use serde_json::Value;

use super::error::{MailError, MailResult};
use super::runtime::MailRuntime;
use crate::providers::ProviderBridge;
use crate::tool_output::ToolOutput;

/// Runs the mail tool `operation` (the tool name without `mail_`).
pub(crate) fn call(
  runtime: &MailRuntime,
  operation: &str,
  arguments: &Value,
  provider: &dyn ProviderBridge,
  vision_enabled: bool,
  review: Option<crate::approval::Review<'_>>,
) -> MailResult<ToolOutput> {
  // Narrow the whole bulk call before resolving identifiers, defaults, sender suggestions or sync notes.
  let search = arguments.get("search").is_some();
  let files = operation == "export_messages" && args::boolean(arguments, "include_attachments") == Some(true);
  let narrowed;
  let runtime = if search || files {
    narrowed = runtime
      .scoped(|id| {
        (!search || runtime.allows(id, crate::tools::TOOL_MAIL_SEARCH_MESSAGES))
          && (!files || runtime.allows(id, crate::tools::TOOL_MAIL_GET_ATTACHMENT))
      })
      .ok_or_else(MailError::access_denied)?;
    &narrowed
  } else {
    runtime
  };
  match operation {
    "list_accounts" => Ok(ToolOutput::json(list::list_accounts(runtime))),
    "list_mailboxes" => list::list_mailboxes(runtime, arguments).map(ToolOutput::json),
    "list_threads" => threads::list_threads(runtime, arguments).map(ToolOutput::json),
    "get_thread" => thread::get_thread(runtime, arguments).map(ToolOutput::json),
    "get_message" => message::get_message(runtime, arguments, provider),
    "export_messages" => export_messages::export_messages(runtime, arguments, provider, review).map(ToolOutput::json),
    "search_messages" => search::search_messages(runtime, arguments).map(ToolOutput::json),
    "get_attachment" => attachment::get_attachment(runtime, arguments, provider, vision_enabled),
    "create_draft" | "delete_draft" | "send_draft" | "send_message" | "update_messages" | "move_messages"
    | "delete_messages" => write::call(runtime, operation, arguments, review),
    other => Err(MailError::new(
      "unknown_operation",
      format!("mail has no operation {other:?}; call tools/list for the mail tools"),
    )),
  }
}
