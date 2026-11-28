//! File and folder names for `mail_export_messages`, made from untrusted subjects, senders, and attachment names:
//! no path separators, control characters, or leading dots; cut at a word boundary (marked `…`, never leaving an
//! unbalanced bracket) within a character and byte budget; unique within a folder (compared case-insensitively, as
//! APFS does).

use std::collections::HashSet;

use abridge_mail_store::Address;
use jiff::tz::TimeZone;

use super::export_index::day;

/// Longest subject part of a message file name, in characters.
const SUBJECT_CHARS: usize = 80;
/// Longest sender part, in characters.
const SENDER_CHARS: usize = 30;
/// Longest file name, in bytes: APFS allows 255; this leaves room for ` (NN)` and the extension.
pub(crate) const MAX_NAME_BYTES: usize = 200;
/// Shortest subject budget a long export path still leaves.
const MIN_SUBJECT_BYTES: usize = 16;

/// `text` as one safe name part: separators, control and format characters become spaces, whitespace collapses,
/// leading dots and spaces go. Longer than `max_chars` characters or `max_bytes` bytes, it is cut at the last word
/// boundary that fits (mid-word only for one long word), an unbalanced trailing bracket goes, and `…` marks the cut.
/// `None` when nothing is left.
pub(crate) fn clean(text: &str, max_chars: usize, max_bytes: usize) -> Option<String> {
  let spaced: String = text
    .chars()
    .map(|c| {
      if matches!(c, '/' | '\\' | ':' | '\0') || c.is_control() || is_format(c) {
        ' '
      } else {
        c
      }
    })
    .collect();
  let joined = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
  let trimmed = joined.trim_start_matches(['.', ' ']);
  let fits = |part: &str| part.chars().count() <= max_chars && part.len() <= max_bytes;
  let result = if fits(trimmed) {
    trimmed.trim_end_matches([' ', '.']).to_owned()
  } else {
    let ellipsis = '…';
    let budget_chars = max_chars.saturating_sub(1);
    let budget_bytes = max_bytes.saturating_sub(ellipsis.len_utf8());
    let mut end = 0;
    for (index, c) in trimmed.char_indices() {
      let next = index + c.len_utf8();
      if trimmed[..next].chars().count() > budget_chars || next > budget_bytes {
        break;
      }
      end = next;
    }
    let mut cut = &trimmed[..end];
    // Back to the last word boundary when the cut fell inside a word.
    if trimmed[end..].chars().next().is_some_and(|c| !c.is_whitespace())
      && let Some(space) = cut.rfind(' ')
    {
      cut = &cut[..space];
    }
    let cut = drop_unbalanced(cut.trim_end_matches([' ', '.', '-', ',']));
    if cut.is_empty() {
      String::new()
    } else {
      format!("{cut}{ellipsis}")
    }
  };
  (!result.is_empty()).then_some(result)
}

/// `text` without its last unclosed `(`, `[`, or `{` and what follows it.
fn drop_unbalanced(text: &str) -> String {
  let mut open: Vec<(usize, char)> = Vec::new();
  for (index, c) in text.char_indices() {
    match c {
      '(' | '[' | '{' => open.push((index, c)),
      ')' | ']' | '}' => {
        let expected = match c {
          ')' => '(',
          ']' => '[',
          _ => '{',
        };
        if open.last().is_some_and(|(_, last)| *last == expected) {
          open.pop();
        }
      }
      _ => {}
    }
  }
  match open.first() {
    Some((index, _)) => text[..*index].trim_end_matches([' ', '.', '-', ',']).to_owned(),
    None => text.to_owned(),
  }
}

/// Bidirectional and zero-width characters that could disguise a name.
fn is_format(c: char) -> bool {
  matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
}

/// The sender as a name: the display name, else the address.
pub(crate) fn sender(from: &[Address]) -> String {
  from
    .first()
    .map(|address| {
      address
        .name
        .clone()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| address.address.clone())
    })
    .unwrap_or_default()
}

/// `NNN - YYYY-MM-DD - sender - subject` within `max_bytes`, each part cleaned, the date in `zone`; `number` is
/// padded to `width` digits. The subject takes what the other parts leave (at least a few words).
pub(crate) fn message_stem(
  number: usize,
  width: usize,
  date: i64,
  zone: &TimeZone,
  from: &[Address],
  subject: &str,
  max_bytes: usize,
) -> String {
  let mut parts = vec![format!("{number:0width$}"), day(date, zone)];
  parts.extend(clean(&sender(from), SENDER_CHARS, 4 * SENDER_CHARS));
  let used: usize = parts.iter().map(|part| part.len() + 3).sum();
  let budget = max_bytes.saturating_sub(used).max(MIN_SUBJECT_BYTES);
  parts.push(clean(subject, SUBJECT_CHARS, budget).unwrap_or_else(|| "No subject".to_owned()));
  parts.retain(|part| !part.is_empty());
  parts.join(" - ")
}

/// Names already used in one folder.
#[derive(Default)]
pub(crate) struct Names {
  used: HashSet<String>,
}

impl Names {
  /// `stem.extension`, or `stem (2).extension` and so on when taken. `stem` must already be clean.
  pub(crate) fn unique(&mut self, stem: &str, extension: &str) -> String {
    let dotted = if extension.is_empty() {
      String::new()
    } else {
      format!(".{extension}")
    };
    let mut candidate = format!("{stem}{dotted}");
    let mut counter = 2;
    while !self.used.insert(candidate.to_lowercase()) {
      candidate = format!("{stem} ({counter}){dotted}");
      counter += 1;
    }
    candidate
  }

  /// An attachment's own file name, cleaned and made unique within `max_bytes`; its extension kept when it is
  /// short and plain.
  pub(crate) fn attachment(&mut self, file_name: &str, max_bytes: usize) -> String {
    let flat = clean(file_name, usize::MAX, usize::MAX).unwrap_or_default();
    let (stem, extension) = match flat.rsplit_once('.') {
      Some((stem, extension))
        if !stem.is_empty() && extension.len() <= 10 && extension.chars().all(|c| c.is_ascii_alphanumeric()) =>
      {
        (stem.to_owned(), extension.to_owned())
      }
      _ => (flat, String::new()),
    };
    let budget = max_bytes.saturating_sub(extension.len() + 1).max(MIN_SUBJECT_BYTES);
    let stem = clean(&stem, SUBJECT_CHARS, budget).unwrap_or_else(|| "attachment".to_owned());
    self.unique(&stem, &extension)
  }
}
