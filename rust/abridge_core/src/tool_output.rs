//! A Rust-native tool result: the JSON payload, plus at most one file the tool read (an attachment, a rendition).
//! `mcp::tool_content` turns it into MCP content items, the file as a separate item and never base64 in the JSON.

use serde_json::Value;

#[derive(Debug)]
pub struct ToolOutput {
  pub payload: Value,
  pub file: Option<OutputFile>,
}

#[derive(Debug)]
pub struct OutputFile {
  pub bytes: Vec<u8>,
  pub mime_type: &'static str,
  pub uri: String,
}

impl ToolOutput {
  /// A result with no file.
  pub fn json(payload: Value) -> Self {
    Self { payload, file: None }
  }
}
