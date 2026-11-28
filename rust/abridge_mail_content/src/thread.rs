//! Threading helpers: subject normalization, reply/forward prefixes, and reference chains.

use crate::message::Headers;
use crate::text::collapse_spaces;

const REPLY_PREFIXES: &[&str] = &[
  "re", "aw", "sv", "vs", "res", "antw", "odp", "ynt", "atb", "r", "rif", "回复", "回覆", "答复", "返信",
];
const FORWARD_PREFIXES: &[&str] = &[
  "fw", "fwd", "wg", "tr", "rv", "enc", "i", "vb", "doorst", "fs", "转发", "轉寄", "転送",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Prefix {
  Reply,
  Forward,
}

/// Strips one leading reply/forward prefix (with an optional `[2]`/`(2)` counter); returns its kind and the rest.
fn strip_prefix(subject: &str) -> Option<(Prefix, &str)> {
  let trimmed = subject.trim_start();
  let colon = trimmed
    .char_indices()
    .find(|(_, c)| *c == ':' || *c == '：')
    .map(|(index, c)| (index, c.len_utf8()))?;
  let (index, width) = colon;
  let head = trimmed.get(..index)?.trim_end();
  if head.chars().count() > 10 {
    return None;
  }
  let word = head
    .trim_end_matches(|c: char| c.is_ascii_digit() || matches!(c, '[' | ']' | '(' | ')'))
    .trim();
  let lower = word.to_lowercase();
  let kind = if REPLY_PREFIXES.contains(&lower.as_str()) {
    Prefix::Reply
  } else if FORWARD_PREFIXES.contains(&lower.as_str()) {
    Prefix::Forward
  } else {
    return None;
  };
  Some((kind, trimmed.get(index + width..)?))
}

/// Strips a leading `[list-name]` tag.
fn strip_list_tag(subject: &str) -> Option<&str> {
  let trimmed = subject.trim_start();
  let rest = trimmed.strip_prefix('[')?;
  let close = rest.find(']')?;
  (close <= 64).then(|| rest.get(close + 1..)).flatten()
}

/// The subject with every reply/forward prefix and list tag removed, whitespace collapsed, lowercased: the key
/// for grouping messages into threads by subject.
pub fn normalized_subject(subject: &str) -> String {
  let mut rest = subject;
  for _ in 0..32 {
    if let Some((_, stripped)) = strip_prefix(rest) {
      rest = stripped;
    } else if let Some(stripped) = strip_list_tag(rest) {
      rest = stripped;
    } else {
      break;
    }
  }
  let rest = rest.trim();
  let rest = rest
    .strip_suffix("(fwd)")
    .or_else(|| rest.strip_suffix("(FWD)"))
    .unwrap_or(rest);
  collapse_spaces(rest).to_lowercase()
}

fn first_prefix(subject: &str) -> Option<Prefix> {
  let mut rest = subject;
  for _ in 0..4 {
    if let Some((kind, _)) = strip_prefix(rest) {
      return Some(kind);
    }
    rest = strip_list_tag(rest)?;
  }
  None
}

/// Whether the subject starts with a reply prefix (`Re:`, `Aw:`, `Res:`, ...).
pub fn is_reply_subject(subject: &str) -> bool {
  first_prefix(subject) == Some(Prefix::Reply)
}

/// Whether the subject starts with a forward prefix (`Fwd:`, `Fw:`, `Enc:`, `WG:`, ...).
pub fn is_forward_subject(subject: &str) -> bool {
  first_prefix(subject) == Some(Prefix::Forward)
}

/// The subject for a reply: `Re: ` added once.
pub fn reply_subject(subject: &str) -> String {
  let subject = collapse_spaces(subject);
  if is_reply_subject(&subject) {
    subject
  } else {
    format!("Re: {subject}").trim_end().to_string()
  }
}

/// The subject for a forward: `Fwd: ` added once.
pub fn forward_subject(subject: &str) -> String {
  let subject = collapse_spaces(subject);
  if is_forward_subject(&subject) {
    subject
  } else {
    format!("Fwd: {subject}").trim_end().to_string()
  }
}

/// Ancestor message ids, oldest first: `References`, then any `In-Reply-To` id not already listed.
pub fn reference_chain(headers: &Headers) -> Vec<String> {
  let mut chain: Vec<String> = Vec::with_capacity(headers.references.len() + 1);
  for id in headers.references.iter().chain(headers.in_reply_to.iter()) {
    if !chain.iter().any(|known| known == id) {
      chain.push(id.clone());
    }
  }
  chain
}

/// Keeps the first id and the newest `max - 1`, as RFC 5322 suggests for long `References`.
pub(crate) fn bound_references(mut ids: Vec<String>, max: usize) -> Vec<String> {
  if ids.len() <= max || max == 0 {
    if max == 0 {
      ids.clear();
    }
    return ids;
  }
  let tail = ids.split_off(ids.len() - (max - 1));
  ids.truncate(1);
  ids.extend(tail);
  ids
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn normalizes_prefixes_and_tags() {
    assert_eq!(normalized_subject("Re: RE: Fwd: Quarterly  plan"), "quarterly plan");
    assert_eq!(normalized_subject("[team] Re[2]: Quarterly plan"), "quarterly plan");
    assert_eq!(normalized_subject("RES: ENC: Proposta de ação"), "proposta de ação");
    assert_eq!(normalized_subject("AW: WG: Termin"), "termin");
    assert_eq!(normalized_subject("Meeting: agenda"), "meeting: agenda");
    assert_eq!(normalized_subject("回复：项目"), "项目");
  }

  #[test]
  fn adds_prefix_once() {
    assert_eq!(reply_subject("Plan"), "Re: Plan");
    assert_eq!(reply_subject("RE: Plan"), "RE: Plan");
    assert_eq!(reply_subject("Fwd: Plan"), "Re: Fwd: Plan");
    assert_eq!(forward_subject("Re: Plan"), "Fwd: Re: Plan");
    assert_eq!(forward_subject("FW: Plan"), "FW: Plan");
    assert_eq!(reply_subject(""), "Re:");
  }

  #[test]
  fn bounds_references() {
    let ids: Vec<String> = (0..10).map(|n| n.to_string()).collect();
    assert_eq!(bound_references(ids, 4), vec!["0", "7", "8", "9"]);
  }

  #[test]
  fn chains_references() {
    let headers = Headers {
      references: vec!["a@example.com".into(), "b@example.com".into()],
      in_reply_to: vec!["b@example.com".into(), "c@example.com".into()],
      ..Headers::default()
    };
    assert_eq!(
      reference_chain(&headers),
      vec!["a@example.com", "b@example.com", "c@example.com"]
    );
  }
}
