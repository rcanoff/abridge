//! `message/delivery-status` (RFC 3464) bounce details summarized as Markdown.

use crate::text::clean_header_text;

const MAX_RECIPIENTS: usize = 50;
const MAX_FIELD_CHARS: usize = 500;

fn fields(group: &str) -> Vec<(String, String)> {
  let mut out: Vec<(String, String)> = Vec::new();
  for line in group.lines() {
    if line.starts_with([' ', '\t']) {
      if let Some((_, value)) = out.last_mut() {
        value.push(' ');
        value.push_str(line.trim());
      }
      continue;
    }
    if let Some((name, value)) = line.split_once(':') {
      out.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
    }
  }
  out
}

/// Strips an RFC 3464 type prefix such as `rfc822;` or `smtp;`.
fn strip_type(value: &str) -> &str {
  match value.split_once(';') {
    Some((kind, rest)) if !kind.contains(char::is_whitespace) && kind.len() <= 16 => rest.trim(),
    _ => value.trim(),
  }
}

/// Markdown lines for each recipient in a delivery status report; `None` when no recipient fields were found.
pub(crate) fn summarize(text: &str) -> Option<String> {
  let normalized = text.replace("\r\n", "\n");
  let mut lines = Vec::new();
  for group in normalized.split("\n\n") {
    let fields = fields(group);
    let get = |name: &str| {
      fields
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
    };
    let Some(recipient) = get("final-recipient").or_else(|| get("original-recipient")) else {
      continue;
    };
    if lines.len() >= MAX_RECIPIENTS {
      break;
    }
    let mut line = format!("- {}", clean_header_text(strip_type(recipient), MAX_FIELD_CHARS));
    if let Some(action) = get("action") {
      line.push_str(": ");
      line.push_str(&clean_header_text(action, 40).to_ascii_lowercase());
    }
    if let Some(status) = get("status") {
      line.push_str(&format!(" ({})", clean_header_text(status, 40)));
    }
    if let Some(diagnostic) = get("diagnostic-code") {
      line.push_str(" — ");
      line.push_str(&clean_header_text(strip_type(diagnostic), MAX_FIELD_CHARS));
    }
    lines.push(line);
  }
  (!lines.is_empty()).then(|| format!("**Delivery report**\n{}", lines.join("\n")))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn summarizes_failed_recipient() {
    let report = "Reporting-MTA: dns; mx.example.com\n\nFinal-Recipient: rfc822; rbrooks@example.com\nAction: failed\n\
                  Status: 5.1.1\nDiagnostic-Code: smtp; 550 5.1.1 user unknown\n";
    assert_eq!(
      summarize(report).as_deref(),
      Some("**Delivery report**\n- rbrooks@example.com: failed (5.1.1) — 550 5.1.1 user unknown")
    );
  }
}
