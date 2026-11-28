//! Body rendering: alternative choice, conversion, calendar summary, quote/signature split, snippet.

use std::collections::HashMap;

use crate::blocks::{Block, Kind, Role, join, split};
use crate::calendar::{self, CalendarInvite};
use crate::dsn;
use crate::error::{Warning, push_warning};
use crate::html::html_to_blocks;
use crate::limits::Limits;
use crate::parts::{BodyItem, PartPlan, TextKind, TextPartRef};
use crate::plain::{normalize_plain, plain_to_blocks};
use crate::text::{collapse_spaces, truncate_bytes_at_line, word_count};
use crate::thread::is_forward_subject;

/// Which rendition the body Markdown came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BodySource {
  /// Converted from `text/html`.
  Html,
  /// Taken from `text/plain`.
  Plain,
  /// Only a calendar summary.
  Calendar,
  /// No body text at all (for example, attachments only).
  #[default]
  Empty,
}

impl BodySource {
  /// Stable snake_case name.
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Html => "html",
      Self::Plain => "plain",
      Self::Calendar => "calendar",
      Self::Empty => "empty",
    }
  }
}

/// The message text as Markdown, with quoted history and signature separated.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Body {
  /// The new text of the message.
  pub markdown: String,
  /// Trailing quoted history (replies) when it could be separated.
  pub quoted_markdown: Option<String>,
  /// Trailing signature when it could be separated.
  pub signature: Option<String>,
  /// Which rendition was used.
  pub source: BodySource,
}

impl Body {
  /// Body, signature and quoted history joined, in reading order.
  pub fn full_markdown(&self) -> String {
    [
      Some(self.markdown.as_str()),
      self.signature.as_deref(),
      self.quoted_markdown.as_deref(),
    ]
    .into_iter()
    .flatten()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join("\n\n")
  }
}

/// Result of rendering a planned body.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BodyOutcome {
  /// The body.
  pub body: Body,
  /// The summarized calendar invite, when the message carries one.
  pub calendar: Option<CalendarInvite>,
  /// Short plain-text preview of the body.
  pub snippet: String,
  /// Limits hit while rendering.
  pub warnings: Vec<Warning>,
}

#[derive(Default)]
struct Rendered {
  blocks: Vec<Block>,
  html: bool,
  plain: bool,
}

impl Rendered {
  fn append(&mut self, other: Rendered) {
    if other.blocks.is_empty() {
      return;
    }
    if !self.blocks.is_empty() {
      self.blocks.push(Block::brk());
    }
    self.blocks.extend(other.blocks);
    self.html |= other.html;
    self.plain |= other.plain;
  }
}

struct Renderer<'a> {
  texts: &'a HashMap<String, String>,
  limits: &'a Limits,
  warnings: Vec<Warning>,
}

impl Renderer<'_> {
  fn items(&mut self, items: &[BodyItem]) -> Rendered {
    let mut out = Rendered::default();
    for item in items {
      let rendered = match item {
        BodyItem::Text(part) => self.text(part),
        BodyItem::Alternative(branches) => self.alternative(branches),
      };
      out.append(rendered);
    }
    out
  }

  fn text(&mut self, part: &TextPartRef) -> Rendered {
    let Some(text) = self.texts.get(&part.part_path) else {
      return Rendered::default();
    };
    match part.kind {
      TextKind::Html => Rendered {
        blocks: html_to_blocks(text, self.limits, &mut self.warnings),
        html: true,
        plain: false,
      },
      TextKind::Plain => {
        let normalized = normalize_plain(text, part.flowed, part.delsp, self.limits, &mut self.warnings);
        Rendered {
          blocks: plain_to_blocks(&normalized),
          html: false,
          plain: true,
        }
      }
      TextKind::DeliveryStatus => Rendered {
        blocks: dsn::summarize(text)
          .map(|text| Block::new(text, Kind::Para, Role::Body))
          .into_iter()
          .collect(),
        html: false,
        plain: false,
      },
    }
  }

  /// Renders every branch and keeps one: the HTML rendition when it carries structure or the plain part is a
  /// stub, the plain rendition otherwise. Never both.
  fn alternative(&mut self, branches: &[Vec<BodyItem>]) -> Rendered {
    let mut rendered: Vec<Rendered> = branches.iter().map(|branch| self.items(branch)).collect();
    let html = rendered
      .iter()
      .rposition(|branch| branch.html && !branch.blocks.is_empty());
    let plain = rendered
      .iter()
      .rposition(|branch| branch.plain && !branch.html && !branch.blocks.is_empty());
    let chosen = match (html, plain) {
      (Some(html), Some(plain)) => {
        let html_text = rendered
          .get(html)
          .map(|branch| join(&branch.blocks))
          .unwrap_or_default();
        let plain_text = rendered
          .get(plain)
          .map(|branch| join(&branch.blocks))
          .unwrap_or_default();
        Some(if prefer_html(&html_text, &plain_text) {
          html
        } else {
          plain
        })
      }
      (Some(index), None) | (None, Some(index)) => Some(index),
      (None, None) => rendered.iter().rposition(|branch| !branch.blocks.is_empty()),
    };
    chosen.map(|index| rendered.swap_remove(index)).unwrap_or_default()
  }
}

fn has_structure(markdown: &str) -> bool {
  markdown.contains("](")
    || markdown.lines().any(|line| {
      let line = line.trim_start();
      line.starts_with("- ")
        || line.starts_with("| ")
        || line.starts_with('#')
        || line
          .split_once(". ")
          .is_some_and(|(number, _)| !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()))
    })
}

fn prefer_html(html: &str, plain: &str) -> bool {
  let html_words = word_count(html);
  let plain_words = word_count(plain);
  if plain_words == 0 {
    return true;
  }
  if html_words == 0 {
    return false;
  }
  plain_words * 2 < html_words || has_structure(html)
}

fn bounded(mut text: String, limits: &Limits, warnings: &mut Vec<Warning>) -> String {
  if truncate_bytes_at_line(&mut text, limits.max_markdown_bytes) {
    push_warning(warnings, Warning::MarkdownTruncated);
  }
  text
}

/// Renders a planned body from decoded text parts keyed by part path (see [`crate::decode_part`]). Missing parts
/// are skipped. `subject` turns off quote splitting for forwards, whose quoted content is the message.
pub fn build_body(
  plan: &PartPlan,
  texts: &HashMap<String, String>,
  subject: Option<&str>,
  limits: &Limits,
) -> BodyOutcome {
  let mut renderer = Renderer {
    texts,
    limits,
    warnings: plan.warnings.clone(),
  };
  let rendered = renderer.items(&plan.body);
  let mut warnings = renderer.warnings;
  let calendar = plan.calendar.as_ref().and_then(|part| {
    let text = texts.get(&part.part_path)?;
    if text.len() > limits.max_calendar_bytes {
      push_warning(&mut warnings, Warning::CalendarTooLarge);
      return None;
    }
    calendar::summarize(text)
  });
  let source = if rendered.html {
    BodySource::Html
  } else if rendered.plain {
    BodySource::Plain
  } else if calendar.is_some() {
    BodySource::Calendar
  } else if rendered.blocks.is_empty() {
    BodySource::Empty
  } else {
    BodySource::Plain
  };
  let mut blocks = Vec::with_capacity(rendered.blocks.len() + 2);
  if let Some(invite) = &calendar {
    blocks.push(Block::new(invite.markdown.clone(), Kind::Para, Role::Body));
    blocks.push(Block::brk());
  }
  blocks.extend(rendered.blocks);
  let split_enabled = !subject.is_some_and(is_forward_subject);
  let parts = split(blocks, split_enabled);
  let body = Body {
    markdown: bounded(parts.body, limits, &mut warnings),
    quoted_markdown: parts.quoted.map(|text| bounded(text, limits, &mut warnings)),
    signature: parts.signature.map(|text| bounded(text, limits, &mut warnings)),
    source,
  };
  let snippet_source = if body.markdown.is_empty() {
    body.full_markdown()
  } else {
    body.markdown.clone()
  };
  BodyOutcome {
    snippet: snippet(&snippet_source, limits.max_snippet_chars),
    body,
    calendar,
    warnings,
  }
}

/// Plain text preview of Markdown: syntax removed, whitespace collapsed, cut to `max_chars` with an ellipsis.
pub fn snippet(markdown: &str, max_chars: usize) -> String {
  use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
  let head = markdown
    .get(..crate::text::floor_char_boundary(markdown, max_chars.saturating_mul(8).max(1024)))
    .unwrap_or(markdown);
  let mut text = String::with_capacity(max_chars * 2);
  let mut image_depth = 0usize;
  for event in Parser::new_ext(head, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH) {
    match event {
      Event::Start(Tag::Image { .. }) => image_depth += 1,
      Event::End(TagEnd::Image) => image_depth = image_depth.saturating_sub(1),
      Event::Text(value) | Event::Code(value) if image_depth == 0 => {
        text.push_str(&value);
      }
      Event::SoftBreak
      | Event::HardBreak
      | Event::End(
        TagEnd::Paragraph
        | TagEnd::Heading(_)
        | TagEnd::Item
        | TagEnd::TableCell
        | TagEnd::TableRow
        | TagEnd::TableHead
        | TagEnd::BlockQuote(_)
        | TagEnd::CodeBlock,
      ) => text.push(' '),
      _ => {}
    }
    if text.len() > max_chars.saturating_mul(4) {
      break;
    }
  }
  let collapsed = collapse_spaces(&text);
  if collapsed.chars().count() <= max_chars {
    return collapsed;
  }
  let cut = crate::text::truncate_chars(&collapsed, max_chars.saturating_sub(1));
  format!("{}…", cut.trim_end())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn snippet_strips_markdown() {
    assert_eq!(
      snippet(
        "# Title\n\nSee [the plan](https://example.com) and **this** ![logo](attachment:x)",
        200
      ),
      "Title See the plan and this"
    );
    assert_eq!(snippet("one two three", 7), "one tw…");
  }

  #[test]
  fn prefers_plain_without_structure() {
    assert!(!prefer_html("Hello there friend", "Hello there friend"));
    assert!(prefer_html("Hello [there](https://example.com)", "Hello there"));
    assert!(prefer_html(
      "A long newsletter body with many words in it",
      "View online"
    ));
  }
}
