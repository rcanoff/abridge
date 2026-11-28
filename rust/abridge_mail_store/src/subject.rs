//! Subject normalization for thread fallback and message-id key cleanup.

/// Reply/forward prefixes in common languages (English, Portuguese, Spanish, German, Nordic, French, Dutch, Polish,
/// Italian), compared case-insensitively before a `:`.
const PREFIXES: [&str; 16] = [
  "re", "fw", "fwd", "aw", "wg", "sv", "vs", "res", "enc", "rv", "tr", "antw", "odp", "r", "rif", "fs",
];

/// A normalized subject and whether reply/forward prefixes were removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalizedSubject {
  /// Lowercased subject without reply prefixes and list tags, whitespace collapsed.
  pub text: String,
  /// A reply/forward prefix was present.
  pub had_prefix: bool,
}

/// Strips `Re:`/`Fwd:`-style prefixes (with `[2]`/`(2)`/`^2` counters), leading `[list]` tags, collapses
/// whitespace, and lowercases.
#[must_use]
pub fn normalize_subject(subject: &str) -> NormalizedSubject {
  let mut rest = subject.trim();
  let mut had_prefix = false;
  loop {
    if let Some(after) = strip_list_tag(rest) {
      rest = after;
      continue;
    }
    if let Some(after) = strip_reply_prefix(rest) {
      rest = after;
      had_prefix = true;
      continue;
    }
    break;
  }
  let text = rest.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
  NormalizedSubject { text, had_prefix }
}

fn strip_list_tag(text: &str) -> Option<&str> {
  let inner = text.strip_prefix('[')?;
  let end = inner.find(']')?;
  let after = inner.get(end + 1..)?.trim_start();
  // A bracket tag that is the whole subject is the subject.
  (!after.is_empty()).then_some(after)
}

fn strip_reply_prefix(text: &str) -> Option<&str> {
  let word_len = text.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(text.len());
  let word = text.get(..word_len)?;
  if !PREFIXES.iter().any(|prefix| prefix.eq_ignore_ascii_case(word)) {
    return None;
  }
  let mut rest = text.get(word_len..)?.trim_start();
  rest = strip_counter(rest);
  let after = rest.strip_prefix(':').or_else(|| rest.strip_prefix('：'))?;
  Some(after.trim_start())
}

fn strip_counter(text: &str) -> &str {
  let (open, close) = match text.chars().next() {
    Some('[') => ('[', ']'),
    Some('(') => ('(', ')'),
    Some('^') => {
      let digits = text.get(1..).unwrap_or("");
      let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());
      return if end > 0 {
        digits.get(end..).unwrap_or(digits).trim_start()
      } else {
        text
      };
    }
    _ => return text,
  };
  let inner = text.get(open.len_utf8()..).unwrap_or("");
  match inner.find(close) {
    Some(end) if end > 0 && inner.get(..end).is_some_and(|n| n.chars().all(|c| c.is_ascii_digit())) => {
      inner.get(end + close.len_utf8()..).unwrap_or("").trim_start()
    }
    _ => text,
  }
}

/// A `Message-ID`/`References` token without angle brackets or whitespace; `None` when empty.
pub(crate) fn message_id_key(raw: &str) -> Option<String> {
  let trimmed = raw.trim().trim_start_matches('<').trim_end_matches('>').trim();
  (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn strips_prefixes_and_tags() {
    let cases = [
      ("Re: Quarterly plan", "quarterly plan", true),
      ("RE: Fwd: Quarterly   plan", "quarterly plan", true),
      ("[team] Re[2]: Quarterly plan", "quarterly plan", true),
      ("Res: Reunião amanhã", "reunião amanhã", true),
      ("AW:   Angebot", "angebot", true),
      ("Quarterly plan", "quarterly plan", false),
      ("Reunion recap", "reunion recap", false),
      ("[urgent]", "[urgent]", false),
      ("Re^3: Status", "status", true),
    ];
    for (subject, text, had_prefix) in cases {
      assert_eq!(
        normalize_subject(subject),
        NormalizedSubject {
          text: text.to_owned(),
          had_prefix
        },
        "{subject}"
      );
    }
  }

  #[test]
  fn cleans_message_ids() {
    assert_eq!(message_id_key(" <a@b.example> "), Some("a@b.example".to_owned()));
    assert_eq!(message_id_key("<>"), None);
  }
}
