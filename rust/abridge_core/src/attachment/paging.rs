//! Character windows over long text: `offset` and `max_characters` count Unicode scalar values.

/// Characters returned when `max_characters` is not given.
pub(crate) const DEFAULT_CONTENT_CHARS: u64 = 15_000;
/// Largest `max_characters` a caller may ask for.
pub(crate) const MAX_CONTENT_CHARS: u64 = 100_000;

/// The window of `text` starting at character `offset`: (text, truncated, next offset when truncated).
pub(crate) fn page_text(text: &str, offset: usize, max_characters: usize) -> (String, bool, Option<usize>) {
  let indices: Vec<usize> = text.char_indices().map(|(index, _)| index).collect();
  let total = indices.len();
  if offset >= total {
    return (String::new(), false, None);
  }
  let start = indices[offset];
  let end_char = offset.saturating_add(max_characters);
  if end_char >= total {
    return (text[start..].to_string(), false, None);
  }
  (text[start..indices[end_char]].to_string(), true, Some(end_char))
}

#[cfg(test)]
mod tests {
  use super::page_text;

  #[test]
  fn pages_by_character() {
    assert_eq!(page_text("ação total", 0, 4), ("ação".to_string(), true, Some(4)));
    assert_eq!(page_text("ação total", 5, 50), ("total".to_string(), false, None));
    assert_eq!(page_text("ação", 9, 5), (String::new(), false, None));
  }
}
