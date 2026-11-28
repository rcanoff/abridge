//! Plain text bodies: `format=flowed` decoding, cleanup, and segmentation into tagged blocks.

use crate::blocks::{Block, Kind, Role};
use crate::error::{Warning, push_warning};
use crate::limits::Limits;
use crate::text::{clean_chars, floor_char_boundary};

/// Normalizes line endings, decodes `format=flowed` (RFC 3676), removes invisible characters, and bounds the size.
pub(crate) fn normalize_plain(
  text: &str,
  flowed: bool,
  delsp: bool,
  limits: &Limits,
  warnings: &mut Vec<Warning>,
) -> String {
  let text = if text.len() > limits.max_text_bytes {
    push_warning(warnings, Warning::TextTruncated);
    text
      .get(..floor_char_boundary(text, limits.max_text_bytes))
      .unwrap_or_default()
  } else {
    text
  };
  let text = text.replace("\r\n", "\n").replace('\r', "\n");
  let text = if flowed { unflow(&text, delsp) } else { text };
  clean_chars(&text)
    .lines()
    .map(str::trim_end)
    .collect::<Vec<_>>()
    .join("\n")
}

/// Joins soft-broken flowed lines, removes space-stuffing, and rewrites quote depth as `> ` prefixes.
fn unflow(text: &str, delsp: bool) -> String {
  let mut out: Vec<String> = Vec::new();
  let mut current: Option<(usize, String)> = None;
  for raw in text.split('\n') {
    let depth = raw.chars().take_while(|c| *c == '>').count();
    let mut content = raw.get(depth..).unwrap_or_default();
    if let Some(stripped) = content.strip_prefix(' ') {
      content = stripped;
    }
    let signature = content == "-- ";
    let soft = content.ends_with(' ') && !signature;
    let piece = if soft && delsp {
      content.get(..content.len() - 1).unwrap_or(content)
    } else {
      content
    };
    match &mut current {
      Some((current_depth, buffer)) if *current_depth == depth && !signature => buffer.push_str(piece),
      _ => {
        if let Some(finished) = current.take() {
          out.push(render_flowed(finished));
        }
        current = Some((depth, piece.to_string()));
      }
    }
    if !soft && let Some(finished) = current.take() {
      out.push(render_flowed(finished));
    }
  }
  if let Some(finished) = current.take() {
    out.push(render_flowed(finished));
  }
  out.join("\n")
}

fn render_flowed((depth, text): (usize, String)) -> String {
  if depth == 0 {
    text
  } else if text.is_empty() {
    ">".repeat(depth)
  } else {
    format!("{} {text}", ">".repeat(depth))
  }
}

fn is_quote_line(line: &str) -> bool {
  line.trim_start().starts_with('>')
}

/// Splits normalized plain text into line blocks: paragraphs separated by breaks, and a new block wherever lines
/// switch between quoted (`>`) and unquoted, or a `-- ` signature delimiter starts.
pub(crate) fn plain_to_blocks(text: &str) -> Vec<Block> {
  let mut blocks: Vec<Block> = Vec::new();
  let mut current: Option<Block> = None;
  for line in text.lines() {
    if line.trim().is_empty() {
      if let Some(block) = current.take() {
        blocks.push(finish(block));
        blocks.push(Block::brk());
      }
      continue;
    }
    let role = if is_quote_line(line) { Role::Quote } else { Role::Body };
    let delimiter = line.trim_end() == "--";
    match &mut current {
      Some(block) if block.role == role && !delimiter => {
        block.text.push('\n');
        block.text.push_str(line);
      }
      _ => {
        if let Some(block) = current.take() {
          blocks.push(finish(block));
        }
        current = Some(Block::new(line.to_string(), Kind::Line, role));
      }
    }
  }
  if let Some(block) = current {
    blocks.push(finish(block));
  }
  blocks
}

/// Drops trailing lines of a quoted block that hold only `>` markers.
fn finish(mut block: Block) -> Block {
  if block.role == Role::Quote {
    let lines: Vec<&str> = block.text.lines().collect();
    let keep = lines
      .iter()
      .rposition(|line| !line.chars().all(|c| c == '>' || c == ' '))
      .map_or(0, |index| index + 1);
    if keep > 0 {
      block.text = lines.get(..keep).unwrap_or_default().join("\n");
    }
  }
  block
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::blocks::join;

  #[test]
  fn unflows_soft_breaks() {
    let text = "This is a long \nline that wraps.\n> quoted soft \n> line\n\n-- \nRiley";
    assert_eq!(
      unflow(text, false),
      "This is a long line that wraps.\n> quoted soft line\n\n-- \nRiley"
    );
    assert_eq!(unflow("split-\u{20}\nword", true), "split-word");
  }

  #[test]
  fn removes_space_stuffing() {
    assert_eq!(unflow(" From here\n >not a quote", false), "From here\n>not a quote");
  }

  #[test]
  fn segments_quotes() {
    let blocks = plain_to_blocks("Hi\nThere\n> old\n> text\n\nBye");
    assert_eq!(blocks.len(), 4);
    assert_eq!(blocks[1].role, Role::Quote);
    assert_eq!(join(&blocks), "Hi\nThere\n> old\n> text\n\nBye");
  }
}
