//! Size, count, and depth bounds applied to every input and output.

/// Bounds applied to every input and output of this crate.
///
/// Mail is attacker-controlled, so every parser and converter here stops at these limits instead of growing
/// without bound. Exceeding a soft limit (HTML size, Markdown size, part count, nesting) truncates the work and
/// records a [`crate::Warning`]; exceeding a hard limit (whole message size, outgoing size) is an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
  /// Largest raw message (or single decoded part) accepted by `parse`, `parse_headers` and `decode_part`.
  pub max_message_bytes: usize,
  /// Most MIME parts walked in one message; later parts are ignored.
  pub max_parts: usize,
  /// Deepest multipart nesting walked; deeper parts are ignored.
  pub max_mime_depth: usize,
  /// Largest HTML body converted; longer HTML is cut before conversion.
  pub max_html_bytes: usize,
  /// Largest plain text body converted; longer text is cut before conversion.
  pub max_text_bytes: usize,
  /// Deepest HTML element nesting rendered structurally; deeper content is kept as flat text.
  pub max_html_depth: usize,
  /// Largest Markdown produced for each of body, quoted text and signature.
  pub max_markdown_bytes: usize,
  /// Length of the snippet, in characters.
  pub max_snippet_chars: usize,
  /// Most addresses kept per address header.
  pub max_addresses: usize,
  /// Most message ids kept in `References` (parsed and composed).
  pub max_references: usize,
  /// Largest `text/calendar` part summarized.
  pub max_calendar_bytes: usize,
  /// Most envelope recipients in one outgoing message.
  pub max_recipients: usize,
  /// Largest outgoing message produced by `compose`.
  pub max_outgoing_bytes: usize,
  /// Longest subject or display name accepted or kept, in characters.
  pub max_header_chars: usize,
}

impl Default for Limits {
  fn default() -> Self {
    Self {
      max_message_bytes: 64 * 1024 * 1024,
      max_parts: 1000,
      max_mime_depth: 32,
      max_html_bytes: 8 * 1024 * 1024,
      max_text_bytes: 4 * 1024 * 1024,
      max_html_depth: 128,
      max_markdown_bytes: 1024 * 1024,
      max_snippet_chars: 200,
      max_addresses: 1000,
      max_references: 50,
      max_calendar_bytes: 1024 * 1024,
      max_recipients: 500,
      max_outgoing_bytes: 25 * 1024 * 1024,
      max_header_chars: 2000,
    }
  }
}
