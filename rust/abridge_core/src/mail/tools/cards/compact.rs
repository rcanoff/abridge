//! The triage rendering of a card's `body`: link targets removed (the link text stays, a bare URL becomes its
//! host), images removed, runs of blank lines collapsed, and the text cut at a paragraph or line boundary.
//! `mail_get_thread` and `mail_get_message` keep the full Markdown with its URLs.

/// Renders `markdown` compactly and cuts it near `max_chars`; the flag says whether text was cut.
pub(crate) fn compact(markdown: &str, max_chars: usize) -> (String, bool) {
  let stripped = strip_links(markdown);
  let collapsed = collapse_blank_lines(&stripped);
  cut(collapsed.trim(), max_chars)
}

/// Removes images and link targets; bare `http(s)://` URLs become their host.
fn strip_links(text: &str) -> String {
  let chars: Vec<char> = text.chars().collect();
  let mut out = String::with_capacity(text.len());
  let mut index = 0;
  while index < chars.len() {
    let c = chars[index];
    if c == '!'
      && chars.get(index + 1) == Some(&'[')
      && let Some((_, end)) = link_at(&chars, index + 1)
    {
      index = end;
      continue;
    }
    if c == '['
      && let Some((label, end)) = link_at(&chars, index)
    {
      out.push_str(&strip_links(&label));
      index = end;
      continue;
    }
    if c == '<'
      && matches!(chars.get(index + 1), Some('h' | 'H'))
      && let Some(close) = chars[index + 1..]
        .iter()
        .take_while(|c| !c.is_whitespace())
        .position(|c| *c == '>')
    {
      let inner: String = chars[index + 1..index + 1 + close].iter().collect();
      if let Some(host) = url_host(&inner) {
        out.push_str(&host);
        index += close + 2;
        continue;
      }
    }
    let at_word_start = index == 0 || !chars[index - 1].is_alphanumeric();
    if at_word_start && (c == 'h' || c == 'H') {
      let rest: String = chars[index..chars.len().min(index + 8)].iter().collect();
      let lower = rest.to_ascii_lowercase();
      if lower.starts_with("http://") || lower.starts_with("https://") {
        let end = chars[index..]
          .iter()
          .position(|c| c.is_whitespace() || matches!(c, ')' | ']' | '>' | '"' | '\''))
          .map_or(chars.len(), |offset| index + offset);
        let url: String = chars[index..end].iter().collect();
        let url = url.trim_end_matches(['.', ',', ';', ':', '!', '?']);
        if let Some(host) = url_host(url) {
          out.push_str(&host);
          index += url.chars().count();
          continue;
        }
      }
    }
    out.push(c);
    index += 1;
  }
  out
}

/// `[label](target)` starting at `open`: the label and the index after `)`.
fn link_at(chars: &[char], open: usize) -> Option<(String, usize)> {
  let mut depth = 0_usize;
  let mut close = None;
  for (offset, c) in chars[open..].iter().enumerate() {
    match c {
      '[' => depth += 1,
      ']' => {
        depth = depth.checked_sub(1)?;
        if depth == 0 {
          close = Some(open + offset);
          break;
        }
      }
      '\n' if chars.get(open + offset + 1) == Some(&'\n') => return None,
      _ => {}
    }
  }
  let close = close?;
  if chars.get(close + 1) != Some(&'(') {
    return None;
  }
  let mut depth = 0_usize;
  for (offset, c) in chars[close + 1..].iter().enumerate() {
    match c {
      '(' => depth += 1,
      ')' => {
        depth = depth.checked_sub(1)?;
        if depth == 0 {
          let label = chars[open + 1..close].iter().collect();
          return Some((label, close + 1 + offset + 1));
        }
      }
      c if c.is_whitespace() && *c != ' ' => return None,
      _ => {}
    }
  }
  None
}

/// The host of an `http(s)` URL, without `www.`.
fn url_host(url: &str) -> Option<String> {
  let lower = url.to_ascii_lowercase();
  let rest = lower
    .strip_prefix("https://")
    .or_else(|| lower.strip_prefix("http://"))?;
  let authority = rest.split(['/', '?', '#']).next()?;
  let host = authority.rsplit('@').next()?.split(':').next()?;
  let host = host.strip_prefix("www.").unwrap_or(host);
  (!host.is_empty()).then(|| host.to_owned())
}

/// Trims trailing spaces and keeps at most one blank line between paragraphs.
fn collapse_blank_lines(text: &str) -> String {
  let mut out = String::with_capacity(text.len());
  let mut blank = false;
  for line in text.lines() {
    let line = line.trim_end();
    if line.trim().is_empty() {
      blank = !out.is_empty();
      continue;
    }
    if blank {
      out.push('\n');
      blank = false;
    }
    out.push_str(line);
    out.push('\n');
  }
  out
}

/// Cuts at the last paragraph break before `max_chars`, else the last line break, else the last space, as long
/// as that keeps at least half the allowance.
fn cut(text: &str, max_chars: usize) -> (String, bool) {
  if text.chars().count() <= max_chars {
    return (text.to_owned(), false);
  }
  let end = text
    .char_indices()
    .nth(max_chars)
    .map_or(text.len(), |(index, _)| index);
  let head = &text[..end];
  let floor = head.len() / 2;
  let at = [head.rfind("\n\n"), head.rfind('\n'), head.rfind(' ')]
    .into_iter()
    .flatten()
    .find(|at| *at >= floor)
    .unwrap_or(end);
  (head[..at].trim_end().to_owned(), true)
}

#[cfg(test)]
mod tests {
  use super::compact;

  #[test]
  fn links_keep_their_text_and_urls_become_hosts() {
    let markdown = "Track it [here](https://t.example.com/c/abc?u=1) or visit https://www.ups.com/track?n=1Z9.\n\n\
                    ![logo](https://cdn.example.com/l.png)[![Shop](https://img.example.com/s.png)](https://shop.example.com)\
                    \n\n\n\nSee <https://help.example.com/x>.";
    let (body, cut) = compact(markdown, 1_200);
    assert!(!cut);
    assert_eq!(body, "Track it here or visit ups.com.\n\nSee help.example.com.");
  }

  #[test]
  fn cuts_at_a_paragraph_boundary() {
    let first = "a".repeat(700);
    let second = "b".repeat(700);
    let (body, cut) = compact(&format!("{first}\n\n{second}"), 1_200);
    assert!(cut);
    assert_eq!(body, first);
    let (words, cut) = compact(&"word ".repeat(400), 1_200);
    assert!(cut && words.ends_with("word") && words.len() <= 1_200);
  }
}
