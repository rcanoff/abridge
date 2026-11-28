//! Character-level cleanup shared by every converter: invisible characters, odd spaces, controls, truncation.

/// Characters that render as nothing and are used to pad preheaders, hide text, or reorder it.
fn is_invisible(c: char) -> bool {
  matches!(
    c,
    '\u{00ad}'
      | '\u{034f}'
      | '\u{061c}'
      | '\u{115f}'
      | '\u{1160}'
      | '\u{17b4}'
      | '\u{17b5}'
      | '\u{180e}'
      | '\u{200b}'..='\u{200f}'
      | '\u{202a}'..='\u{202e}'
      | '\u{2060}'..='\u{2064}'
      | '\u{2066}'..='\u{2069}'
      | '\u{3164}'
      | '\u{fe00}'..='\u{fe0e}'
      | '\u{feff}'
      | '\u{ffa0}'
  )
}

/// Space characters other than the ASCII space that should read as one.
fn is_odd_space(c: char) -> bool {
  matches!(
    c,
    '\u{00a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
  )
}

/// Line-breaking or other characters that must never appear in a header value.
pub(crate) fn is_header_breaking(c: char) -> bool {
  (c.is_control() && c != '\t') || matches!(c, '\u{2028}' | '\u{2029}' | '\u{0085}')
}

/// Removes invisible characters (keeping a zero-width joiner inside emoji sequences), maps odd spaces to ASCII
/// spaces, and drops control characters except `\n` and `\t`.
pub(crate) fn clean_chars(input: &str) -> String {
  let mut out = String::with_capacity(input.len());
  let mut chars = input.chars().peekable();
  while let Some(c) = chars.next() {
    if c == '\u{200d}' {
      let prev_symbol = out
        .chars()
        .next_back()
        .is_some_and(|p| !p.is_ascii() && !p.is_whitespace());
      let next_symbol = chars
        .peek()
        .is_some_and(|n| !n.is_ascii() && !n.is_whitespace() && !is_invisible(*n));
      if prev_symbol && next_symbol {
        out.push(c);
      }
    } else if is_invisible(c) {
      continue;
    } else if is_odd_space(c) {
      out.push(' ');
    } else if c == '\n' || c == '\t' || !c.is_control() {
      out.push(c);
    }
  }
  out
}

/// Cleans a header value for display: invisible and control characters removed, whitespace collapsed, bounded.
pub(crate) fn clean_header_text(input: &str, max_chars: usize) -> String {
  let cleaned = clean_chars(input);
  let collapsed = collapse_spaces(&cleaned);
  truncate_chars(&collapsed, max_chars)
}

/// Collapses every whitespace run (including newlines) to one space and trims.
pub(crate) fn collapse_spaces(input: &str) -> String {
  let mut out = String::with_capacity(input.len());
  for word in input.split_whitespace() {
    if !out.is_empty() {
      out.push(' ');
    }
    out.push_str(word);
  }
  out
}

/// First `max` characters of `input`.
pub(crate) fn truncate_chars(input: &str, max: usize) -> String {
  match input.char_indices().nth(max) {
    Some((index, _)) => input.get(..index).unwrap_or(input).to_string(),
    None => input.to_string(),
  }
}

/// Byte index at or below `max` that falls on a character boundary.
pub(crate) fn floor_char_boundary(input: &str, max: usize) -> usize {
  if max >= input.len() {
    return input.len();
  }
  let mut index = max;
  while index > 0 && !input.is_char_boundary(index) {
    index -= 1;
  }
  index
}

/// Cuts `input` to at most `max` bytes, preferring the last line break in the final quarter. Returns whether it cut.
pub(crate) fn truncate_bytes_at_line(input: &mut String, max: usize) -> bool {
  if input.len() <= max {
    return false;
  }
  let mut cut = floor_char_boundary(input, max);
  if let Some(newline) = input.get(..cut).and_then(|head| head.rfind('\n'))
    && newline >= cut - cut / 4
  {
    cut = newline;
  }
  input.truncate(cut);
  let trimmed = input.trim_end().len();
  input.truncate(trimmed);
  true
}

/// Trims trailing spaces on each line, keeps at most one blank line in a row, and trims leading/trailing blank lines.
pub(crate) fn tidy_lines(input: &str) -> String {
  let mut out = String::with_capacity(input.len());
  let mut blank_run = 0usize;
  for line in input.lines() {
    let line = line.trim_end();
    if line.is_empty() {
      blank_run += 1;
      continue;
    }
    if !out.is_empty() {
      out.push('\n');
      if blank_run > 0 {
        out.push('\n');
      }
    }
    blank_run = 0;
    out.push_str(line);
  }
  out
}

/// Number of whitespace-separated words.
pub(crate) fn word_count(input: &str) -> usize {
  input.split_whitespace().count()
}

/// Escapes control characters and cuts to 100 characters, for echoing a rejected value in an error message.
pub(crate) fn error_echo(input: &str) -> String {
  let escaped: String = input.chars().flat_map(char::escape_debug).collect();
  truncate_chars(&escaped, 100)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn removes_invisible_and_keeps_emoji_joiner() {
    assert_eq!(clean_chars("a\u{200b}b\u{feff}c\u{00a0}d"), "abc d");
    assert_eq!(clean_chars("\u{1f468}\u{200d}\u{1f469}"), "\u{1f468}\u{200d}\u{1f469}");
    assert_eq!(clean_chars("a\u{200d}b"), "ab");
    assert_eq!(clean_chars("a\u{7}b\r\nc"), "ab\nc");
  }

  #[test]
  fn tidies_blank_lines() {
    assert_eq!(tidy_lines("\n\na  \n\n\n\nb\n\n"), "a\n\nb");
  }

  #[test]
  fn truncates_at_line() {
    let mut text = "first line\nsecond line".to_string();
    assert!(truncate_bytes_at_line(&mut text, 12));
    assert_eq!(text, "first line");
    let mut short = "é".repeat(3);
    assert!(truncate_bytes_at_line(&mut short, 3));
    assert_eq!(short, "é");
  }
}
