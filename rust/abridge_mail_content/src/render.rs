//! Markdown to email HTML for outgoing mail.
//!
//! Paragraphs become `<div>` lines separated by `<div><br></div>`, the way mail clients write them, so receiving
//! clients add no paragraph margins. Raw HTML in the Markdown is shown as text, links keep only safe schemes, and
//! images are replaced by their alt text (outgoing mail never references remote images).

use pulldown_cmark::{CowStr, Event, Options, Parser, Tag, TagEnd, html};

const QUOTE_STYLE: &str = "margin:0 0 0 0.8ex;border-left:1px solid #ccc;padding-left:1ex";

fn is_safe_link(url: &str) -> bool {
  let lower = url.trim().to_ascii_lowercase();
  ["http://", "https://", "mailto:", "tel:"]
    .iter()
    .any(|scheme| lower.starts_with(scheme))
}

fn is_container_start(tag: &Tag<'_>) -> bool {
  matches!(
    tag,
    Tag::Paragraph
      | Tag::Heading { .. }
      | Tag::BlockQuote(_)
      | Tag::CodeBlock(_)
      | Tag::HtmlBlock
      | Tag::List(_)
      | Tag::Table(_)
      | Tag::FootnoteDefinition(_)
      | Tag::DefinitionList
  )
}

fn is_container_end(tag: &TagEnd) -> bool {
  matches!(
    tag,
    TagEnd::Paragraph
      | TagEnd::Heading(_)
      | TagEnd::BlockQuote(_)
      | TagEnd::CodeBlock
      | TagEnd::HtmlBlock
      | TagEnd::List(_)
      | TagEnd::Table
      | TagEnd::FootnoteDefinition
      | TagEnd::DefinitionList
  )
}

/// Renders Markdown to an HTML fragment (no `<html>`/`<body>`).
pub(crate) fn markdown_to_html_fragment(markdown: &str) -> String {
  let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
  let mut events: Vec<Event<'_>> = Vec::new();
  let mut depth = 0usize;
  let mut finished_top_level = false;
  let mut skipped_links: Vec<bool> = Vec::new();
  let mut image_depth = 0usize;
  for event in Parser::new_ext(markdown, options) {
    match event {
      Event::Start(Tag::Image { .. }) => image_depth += 1,
      Event::End(TagEnd::Image) => image_depth = image_depth.saturating_sub(1),
      Event::Start(tag) if is_container_start(&tag) => {
        if depth == 0 && finished_top_level {
          events.push(Event::Html(CowStr::Borrowed("<div><br></div>")));
        }
        depth += 1;
        match tag {
          Tag::Paragraph => events.push(Event::Html(CowStr::Borrowed("<div>"))),
          Tag::HtmlBlock => events.push(Event::Html(CowStr::Borrowed("<div>"))),
          Tag::BlockQuote(_) => events.push(Event::Html(CowStr::from(format!(
            "<blockquote style=\"{QUOTE_STYLE}\">"
          )))),
          other => events.push(Event::Start(other)),
        }
      }
      Event::End(tag) if is_container_end(&tag) => {
        depth = depth.saturating_sub(1);
        if depth == 0 {
          finished_top_level = true;
        }
        match tag {
          TagEnd::Paragraph | TagEnd::HtmlBlock => events.push(Event::Html(CowStr::Borrowed("</div>"))),
          TagEnd::BlockQuote(_) => events.push(Event::Html(CowStr::Borrowed("</blockquote>"))),
          other => events.push(Event::End(other)),
        }
      }
      Event::Start(Tag::Link {
        dest_url,
        link_type,
        title,
        id,
      }) => {
        let safe = is_safe_link(&dest_url);
        skipped_links.push(!safe);
        if safe {
          events.push(Event::Start(Tag::Link {
            dest_url,
            link_type,
            title,
            id,
          }));
        }
      }
      Event::End(TagEnd::Link) => {
        if skipped_links.pop() == Some(false) {
          events.push(Event::End(TagEnd::Link));
        }
      }
      Event::Html(text) | Event::InlineHtml(text) => events.push(Event::Text(text)),
      Event::SoftBreak => events.push(Event::HardBreak),
      Event::Text(text) if image_depth > 0 => events.push(Event::Text(text)),
      other => events.push(other),
    }
  }
  let mut out = String::with_capacity(markdown.len() * 2);
  html::push_html(&mut out, events.into_iter());
  out
}

/// Escapes text for HTML element content and attribute values.
pub(crate) fn escape_html(text: &str) -> String {
  let mut out = String::with_capacity(text.len());
  for c in text.chars() {
    match c {
      '&' => out.push_str("&amp;"),
      '<' => out.push_str("&lt;"),
      '>' => out.push_str("&gt;"),
      '"' => out.push_str("&quot;"),
      '\'' => out.push_str("&#39;"),
      _ => out.push(c),
    }
  }
  out
}

/// Wraps a fragment in a minimal UTF-8 HTML document.
pub(crate) fn html_document(fragment: &str) -> String {
  format!(
    "<!DOCTYPE html>\n<html><head><meta http-equiv=\"Content-Type\" content=\"text/html; charset=utf-8\"></head><body>\n{fragment}\n</body></html>\n"
  )
}

pub(crate) fn quote_style() -> &'static str {
  QUOTE_STYLE
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn renders_div_paragraphs() {
    assert_eq!(
      markdown_to_html_fragment("Hi Jordan,\n\nSee **this**.\nThanks"),
      "<div>Hi Jordan,</div><div><br></div><div>See <strong>this</strong>.<br />\nThanks</div>"
    );
  }

  #[test]
  fn neutralizes_html_links_and_images() {
    let html =
      markdown_to_html_fragment("<script>x</script>\n\n[a](javascript:alert(1)) ![logo](https://t.example.com/x.png)");
    assert!(!html.contains("<script"));
    assert!(html.contains("&lt;script&gt;"));
    assert!(!html.contains("javascript:"));
    assert!(!html.contains("<img"));
    assert!(html.contains("logo"));
  }
}
