//! HTML to Markdown tuned for email, as a direct walk over the parsed DOM.
//!
//! Generic converters keep too much of what email HTML is made of: layout tables, spacer cells, tracking pixels,
//! hidden preheaders, Office markup. This walker is an allow-list renderer: only text, links with safe schemes,
//! `cid:` images and a fixed set of structural elements produce output; scripts, styles, forms, embedded objects
//! and hidden elements produce nothing, so the HTML needs no separate sanitizing pass before conversion. Remote
//! images are never loaded: their alt text is kept. Quote and signature containers of the common clients are
//! tagged on the emitted [`Block`]s so [`crate::blocks::split`] can separate them.

use std::collections::HashMap;

use ego_tree::iter::Edge;
use ego_tree::{NodeId, NodeRef};
use scraper::node::Element;
use scraper::{Html, Node};

use crate::blocks::{Block, Kind, Role, join, merged_role};
use crate::error::{Warning, push_warning};
use crate::limits::Limits;
use crate::text::{clean_chars, collapse_spaces, floor_char_boundary, truncate_chars};

const F_BLOCK: u8 = 1;
const F_TABLE: u8 = 2;
const F_HEAVY: u8 = 4;

const MAX_CELL_CHARS: usize = 300;
const MAX_LINK_TEXT_CHARS: usize = 300;
const MAX_MERGED_ROW_CHARS: usize = 200;

/// Converts an HTML body to Markdown blocks.
pub(crate) fn html_to_blocks(html: &str, limits: &Limits, warnings: &mut Vec<Warning>) -> Vec<Block> {
  let html = if html.len() > limits.max_html_bytes {
    push_warning(warnings, Warning::HtmlTruncated);
    html
      .get(..floor_char_boundary(html, limits.max_html_bytes))
      .unwrap_or_default()
  } else {
    html
  };
  let document = Html::parse_document(html);
  let flags = descendant_flags(&document);
  let mut walker = Walker {
    limits,
    flags,
    warnings,
    blocks: Vec::new(),
    inline: String::new(),
    inline_kind: Kind::Line,
    role: Role::Body,
    cut: false,
    depth: 0,
  };
  walker.children(document.tree.root());
  walker.flush();
  let mut blocks = walker.blocks;
  clean_lines(&mut blocks);
  blocks
}

/// For every node, which kinds of elements appear among its descendants (hidden subtrees excluded).
fn descendant_flags(document: &Html) -> HashMap<NodeId, u8> {
  let mut flags: HashMap<NodeId, u8> = HashMap::new();
  for edge in document.tree.root().traverse() {
    let Edge::Close(node) = edge else {
      continue;
    };
    let mut value = 0u8;
    for child in node.children() {
      if let Node::Element(element) = child.value() {
        if is_hidden(element) {
          continue;
        }
        value |= own_flags(element.name()) | flags.get(&child.id()).copied().unwrap_or(0);
      }
    }
    if value != 0 {
      flags.insert(node.id(), value);
    }
  }
  flags
}

fn own_flags(name: &str) -> u8 {
  match name {
    "table" => F_TABLE | F_BLOCK | F_HEAVY,
    "ul" | "ol" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote" | "pre" | "hr" => F_HEAVY | F_BLOCK,
    _ if is_block_name(name) => F_BLOCK,
    _ => 0,
  }
}

fn is_block_name(name: &str) -> bool {
  matches!(
    name,
    "p"
      | "div"
      | "center"
      | "section"
      | "article"
      | "header"
      | "footer"
      | "main"
      | "aside"
      | "nav"
      | "address"
      | "figure"
      | "figcaption"
      | "form"
      | "fieldset"
      | "details"
      | "summary"
      | "dl"
      | "dt"
      | "dd"
      | "li"
      | "tr"
      | "td"
      | "th"
      | "tbody"
      | "thead"
      | "tfoot"
      | "caption"
      | "body"
      | "html"
  )
}

/// Elements whose content never reaches the reader.
fn is_dropped_tag(name: &str) -> bool {
  matches!(
    name,
    "script"
      | "style"
      | "head"
      | "title"
      | "meta"
      | "link"
      | "base"
      | "noscript"
      | "template"
      | "svg"
      | "math"
      | "object"
      | "embed"
      | "iframe"
      | "frame"
      | "frameset"
      | "applet"
      | "audio"
      | "video"
      | "canvas"
      | "map"
      | "area"
      | "input"
      | "select"
      | "option"
      | "textarea"
      | "param"
      | "source"
      | "track"
      | "xml"
      | "col"
      | "colgroup"
  )
}

const PREHEADER_CLASSES: &[&str] = &[
  "preheader",
  "pre-header",
  "preheader-text",
  "preview-text",
  "previewtext",
];

/// Hidden from the reader: dropped tags, the `hidden` attribute, preheader classes, or a hiding inline style.
fn is_hidden(element: &Element) -> bool {
  if is_dropped_tag(element.name()) || element.attr("hidden").is_some() {
    return true;
  }
  if element
    .classes()
    .any(|class| PREHEADER_CLASSES.iter().any(|known| class.eq_ignore_ascii_case(known)))
  {
    return true;
  }
  element.attr("style").is_some_and(style_hides)
}

fn style_hides(style: &str) -> bool {
  let mut zero_size = false;
  let mut overflow_hidden = false;
  for declaration in style.split(';') {
    let Some((property, value)) = declaration.split_once(':') else {
      continue;
    };
    let property = property.trim().to_ascii_lowercase();
    let value = value.to_ascii_lowercase().replace("!important", "");
    let value = value.trim();
    match property.as_str() {
      "display" if value == "none" => return true,
      "visibility" if value == "hidden" || value == "collapse" => return true,
      "mso-hide" if value == "all" => return true,
      "opacity" if value.parse::<f32>().is_ok_and(|opacity| opacity == 0.0) => return true,
      "max-height" | "height" if is_zero_length(value) => zero_size = true,
      "overflow" if value == "hidden" => overflow_hidden = true,
      _ => {}
    }
  }
  zero_size && overflow_hidden
}

fn is_zero_length(value: &str) -> bool {
  let number: String = value.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
  !number.is_empty() && number.parse::<f32>().is_ok_and(|n| n == 0.0)
}

/// Pixel size from an attribute or inline style.
fn pixel_size(element: &Element, name: &str) -> Option<f32> {
  let from_attr = element.attr(name).and_then(|value| {
    let digits: String = value
      .trim()
      .chars()
      .take_while(|c| c.is_ascii_digit() || *c == '.')
      .collect();
    digits.parse::<f32>().ok()
  });
  from_attr.or_else(|| {
    element.attr("style").and_then(|style| {
      style.split(';').find_map(|declaration| {
        let (property, value) = declaration.split_once(':')?;
        if !property.trim().eq_ignore_ascii_case(name) {
          return None;
        }
        let digits: String = value
          .trim()
          .chars()
          .take_while(|c| c.is_ascii_digit() || *c == '.')
          .collect();
        digits.parse::<f32>().ok()
      })
    })
  })
}

fn is_tracking_pixel(element: &Element) -> bool {
  pixel_size(element, "width").is_some_and(|size| size <= 2.0)
    || pixel_size(element, "height").is_some_and(|size| size <= 2.0)
}

/// Whether a class or id equals `name`, also in the `x_`-prefixed form Outlook gives quoted or forwarded HTML.
fn name_matches(value: &str, names: &[&str]) -> bool {
  let bare = value.strip_prefix("x_").unwrap_or(value);
  names.iter().any(|name| bare.eq_ignore_ascii_case(name))
}

fn has_class(element: &Element, names: &[&str]) -> bool {
  element.classes().any(|class| name_matches(class, names))
}

fn has_id(element: &Element, names: &[&str]) -> bool {
  element.id().is_some_and(|id| name_matches(id, names))
}

/// Containers that hold quoted history.
fn is_quote_container(element: &Element) -> bool {
  (element.name() == "blockquote"
    && element
      .attr("type")
      .is_some_and(|kind| kind.eq_ignore_ascii_case("cite")))
    || has_class(
      element,
      &[
        "gmail_quote",
        "gmail_quote_container",
        "yahoo_quoted",
        "protonmail_quote",
        "moz-cite-prefix",
        "zmail_extra",
      ],
    )
}

/// Elements after which everything is quoted history (Outlook and Hotmail reply headers).
fn is_quote_cut(element: &Element) -> bool {
  has_id(
    element,
    &[
      "divRplyFwdMsg",
      "appendonsend",
      "stopSpelling",
      "mail-editor-reference-message-container",
    ],
  ) || has_class(element, &["OutlookMessageHeader"])
}

fn is_signature_container(element: &Element) -> bool {
  has_class(
    element,
    &[
      "gmail_signature",
      "moz-signature",
      "protonmail_signature_block",
      "signature",
      "yahoo-signature",
      "AppleMailSignature",
      "ms-outlook-mobile-signature",
    ],
  ) || has_id(
    element,
    &[
      "Signature",
      "AppleMailSignature",
      "ms-outlook-mobile-signature",
      "signature",
    ],
  ) || element
    .attr("data-smartmail")
    .is_some_and(|value| value == "gmail_signature")
}

const IMAGE_EXTENSIONS: &[&str] = &[
  ".png", ".jpg", ".jpeg", ".gif", ".webp", ".svg", ".bmp", ".avif", ".ico", ".tif", ".tiff",
];

/// A URL or file name that points at an image (by extension): such text carries nothing for a reader.
pub(crate) fn is_image_reference(text: &str) -> bool {
  let text = text.trim().trim_start_matches('<').trim_end_matches('>');
  if text.is_empty() || text.contains(char::is_whitespace) {
    return false;
  }
  let lower = text.to_ascii_lowercase();
  let path = lower.split(['?', '#']).next().unwrap_or_default();
  IMAGE_EXTENSIONS.iter().any(|extension| path.ends_with(extension))
}

/// Lowercase visible text of a Markdown line: link and emphasis syntax removed, whitespace collapsed.
pub(crate) fn visible_key(line: &str) -> String {
  let mut out = String::with_capacity(line.len());
  let mut chars = line.chars().peekable();
  while let Some(c) = chars.next() {
    match c {
      '*' | '~' | '#' | '\\' => {}
      ']' if chars.peek() == Some(&'(') => {
        let mut depth = 0usize;
        for next in chars.by_ref() {
          match next {
            '(' => depth += 1,
            ')' => {
              depth = depth.saturating_sub(1);
              if depth == 0 {
                break;
              }
            }
            _ => {}
          }
        }
      }
      '[' | '!' | '<' | '>' => {}
      _ => out.push(c),
    }
  }
  collapse_spaces(&out).to_lowercase()
}

/// Label of a Markdown link that ends `text` (`... [label](url)`).
fn trailing_link(text: &str) -> Option<&str> {
  let text = text.trim_end();
  let inner = text.strip_suffix(')')?;
  let middle = inner.rfind("](")?;
  let destination = inner.get(middle + 2..)?;
  if destination.contains([' ', '[', ']']) && !destination.starts_with('<') {
    return None;
  }
  let head = inner.get(..middle)?;
  let open = head.rfind('[')?;
  head.get(open + 1..)
}

/// Line-level cleanup of converted HTML: drops lines that are only an image URL, and collapses a line that
/// repeats the previous line's words (keeping the linked form when one of the two is a link).
fn clean_lines(blocks: &mut Vec<Block>) {
  let mut lines: Vec<Vec<Option<String>>> = blocks
    .iter()
    .map(|block| block.text.lines().map(|line| Some(line.to_string())).collect())
    .collect();
  let mut previous: Option<(usize, usize, String)> = None;
  for (block_index, block) in blocks.iter().enumerate() {
    if block.kind == Kind::Break {
      continue;
    }
    let Some(block_lines) = lines.get(block_index).cloned() else {
      continue;
    };
    for (line_index, line) in block_lines.iter().enumerate() {
      let Some(line) = line else {
        continue;
      };
      let trimmed = line.trim();
      if is_image_reference(trimmed) {
        set_line(&mut lines, block_index, line_index, None);
        continue;
      }
      if trimmed.starts_with('|') {
        previous = None;
        continue;
      }
      let key = visible_key(trimmed);
      if let Some((previous_block, previous_line, previous_key)) = &previous
        && *previous_key == key
        && key.chars().count() >= 3
        && blocks.get(*previous_block).map(|block| block.role) == Some(block.role)
      {
        let previous_text = lines
          .get(*previous_block)
          .and_then(|b| b.get(*previous_line))
          .cloned()
          .flatten()
          .unwrap_or_default();
        // The linked form wins; otherwise the later line wins, since an earlier copy is usually image alt text.
        if !previous_text.contains("](") {
          set_line(&mut lines, *previous_block, *previous_line, Some(line.clone()));
        }
        set_line(&mut lines, block_index, line_index, None);
        continue;
      }
      previous = Some((block_index, line_index, key));
    }
  }
  for (block, block_lines) in blocks.iter_mut().zip(lines) {
    if block.kind != Kind::Break {
      block.text = block_lines.into_iter().flatten().collect::<Vec<_>>().join("\n");
    }
  }
  blocks.retain(|block| block.kind == Kind::Break || !block.text.is_empty());
}

fn set_line(lines: &mut [Vec<Option<String>>], block: usize, line: usize, value: Option<String>) {
  if let Some(slot) = lines.get_mut(block).and_then(|block| block.get_mut(line)) {
    *slot = value;
  }
}

fn clean_url(raw: &str) -> String {
  raw
    .chars()
    .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
    .collect::<String>()
    .trim()
    .to_string()
}

fn is_allowed_link(url: &str) -> bool {
  let lower = url.to_ascii_lowercase();
  ["http://", "https://", "mailto:", "tel:"]
    .iter()
    .any(|scheme| lower.starts_with(scheme))
}

/// A Markdown link destination: angle-bracketed when it has spaces or parentheses.
fn link_destination(url: &str) -> String {
  let encoded = url.replace('<', "%3C").replace('>', "%3E");
  if encoded.contains([' ', '(', ')']) {
    format!("<{encoded}>")
  } else {
    encoded
  }
}

fn escape_brackets(text: &str) -> String {
  text.replace('[', "\\[").replace(']', "\\]")
}

fn percent_decode(input: &str) -> String {
  let bytes = input.as_bytes();
  let mut out = Vec::with_capacity(bytes.len());
  let mut index = 0;
  while let Some(&byte) = bytes.get(index) {
    if byte == b'%'
      && let (Some(high), Some(low)) = (bytes.get(index + 1), bytes.get(index + 2))
      && let (Some(high), Some(low)) = ((*high as char).to_digit(16), (*low as char).to_digit(16))
    {
      out.push(u8::try_from(high * 16 + low).unwrap_or(b'?'));
      index += 3;
      continue;
    }
    out.push(byte);
    index += 1;
  }
  String::from_utf8_lossy(&out).into_owned()
}

/// Trims every line, keeps at most one blank line in a row, and trims blank lines at both ends.
fn tidy_inline(text: &str) -> String {
  let mut out = String::with_capacity(text.len());
  let mut blank = false;
  for line in text.split('\n') {
    let line = line.trim_matches(' ');
    if line.is_empty() {
      blank = !out.is_empty();
      continue;
    }
    if !out.is_empty() {
      out.push_str(if blank { "\n\n" } else { "\n" });
    }
    blank = false;
    out.push_str(line);
  }
  out
}

struct Walker<'a> {
  limits: &'a Limits,
  flags: HashMap<NodeId, u8>,
  warnings: &'a mut Vec<Warning>,
  blocks: Vec<Block>,
  inline: String,
  inline_kind: Kind,
  role: Role,
  cut: bool,
  depth: usize,
}

type NodeHandle<'d> = NodeRef<'d, Node>;

impl Walker<'_> {
  fn role(&self) -> Role {
    if self.cut { Role::Quote } else { self.role }
  }

  fn flags(&self, node: NodeHandle<'_>) -> u8 {
    self.flags.get(&node.id()).copied().unwrap_or(0)
  }

  fn children(&mut self, node: NodeHandle<'_>) {
    for child in node.children() {
      match child.value() {
        Node::Text(text) => self.text(text),
        Node::Element(element) => self.element(child, element),
        _ => {}
      }
    }
  }

  fn text(&mut self, text: &str) {
    let cleaned = clean_chars(text);
    for c in cleaned.chars() {
      if c.is_whitespace() {
        if !self.inline.is_empty() && !self.inline.ends_with([' ', '\n']) {
          self.inline.push(' ');
        }
      } else {
        self.inline.push(c);
      }
    }
  }

  fn push_inline(&mut self, markdown: &str) {
    self.inline.push_str(markdown);
  }

  fn flush(&mut self) {
    if self.inline.is_empty() {
      return;
    }
    let raw = std::mem::take(&mut self.inline);
    let text = tidy_inline(&raw);
    let edges = raw.trim_matches(' ');
    let break_before = edges.starts_with("\n\n");
    let break_after = edges.ends_with("\n\n");
    if text.is_empty() {
      if break_before || break_after {
        self.blocks.push(Block::brk());
      }
      return;
    }
    if break_before {
      self.blocks.push(Block::brk());
    }
    let role = self.role();
    self.blocks.push(Block::new(text, self.inline_kind, role));
    if break_after {
      self.blocks.push(Block::brk());
    }
  }

  fn push_block(&mut self, text: String, kind: Kind, role: Role) {
    self.flush();
    if !text.is_empty() {
      self.blocks.push(Block::new(text, kind, role));
    }
  }

  /// Renders `render` into its own block list and returns it, leaving the current output untouched.
  fn isolate(&mut self, render: impl FnOnce(&mut Self)) -> Vec<Block> {
    self.flush();
    let saved_blocks = std::mem::take(&mut self.blocks);
    let saved_kind = std::mem::replace(&mut self.inline_kind, Kind::Line);
    render(self);
    self.flush();
    self.inline_kind = saved_kind;
    std::mem::replace(&mut self.blocks, saved_blocks)
  }

  fn with_role(&mut self, role: Role, render: impl FnOnce(&mut Self)) {
    self.flush();
    let saved = self.role;
    if self.role == Role::Body {
      self.role = role;
    }
    render(self);
    self.flush();
    self.role = saved;
  }

  fn element(&mut self, node: NodeHandle<'_>, element: &Element) {
    if is_hidden(element) {
      return;
    }
    if self.depth >= self.limits.max_html_depth {
      push_warning(self.warnings, Warning::HtmlDepthLimit);
      let text = self.text_content(node, usize::MAX);
      self.text(&text);
      self.text(" ");
      return;
    }
    self.depth += 1;
    if is_quote_cut(element) {
      self.flush();
      self.cut = true;
    }
    if is_quote_container(element) {
      self.with_role(Role::Quote, |walker| walker.dispatch(node, element));
    } else if is_signature_container(element) {
      self.with_role(Role::Signature, |walker| walker.dispatch(node, element));
    } else {
      self.dispatch(node, element);
    }
    self.depth -= 1;
  }

  fn dispatch(&mut self, node: NodeHandle<'_>, element: &Element) {
    match element.name() {
      "br" => {
        if self.inline.chars().all(|c| c == ' ') {
          self.inline.clear();
          self.push_break();
        } else {
          self.inline.push('\n');
        }
      }
      "img" => self.image(element),
      "a" => self.link(node, element),
      "b" | "strong" => self.wrap(node, "**"),
      "em" | "i" | "cite" => self.wrap(node, "*"),
      "s" | "strike" | "del" => self.wrap(node, "~~"),
      "code" | "tt" | "kbd" | "samp" => self.code(node),
      "p" => {
        let kind = if has_class(element, &["MsoNormal"]) {
          Kind::Line
        } else {
          Kind::Para
        };
        self.block(node, kind);
      }
      "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => self.heading(node, element),
      "ul" => self.list(node, None),
      "ol" => {
        let start = element
          .attr("start")
          .and_then(|start| start.trim().parse::<u64>().ok())
          .unwrap_or(1);
        self.list(node, Some(start));
      }
      "blockquote" => self.blockquote(node),
      "pre" => self.pre(node, element),
      "hr" => {
        if !has_id(element, &["stopSpelling"]) {
          let role = self.role();
          self.push_block("---".to_string(), Kind::Para, role);
        }
      }
      "table" => self.table(node, element),
      name if is_block_name(name) => self.block(node, Kind::Line),
      _ => self.children(node),
    }
  }

  fn block(&mut self, node: NodeHandle<'_>, kind: Kind) {
    self.flush();
    let saved = std::mem::replace(&mut self.inline_kind, kind);
    let before = self.blocks.len();
    self.children(node);
    self.flush();
    self.inline_kind = saved;
    if self.blocks.len() == before && kind == Kind::Line {
      self.blocks.push(Block::brk());
    }
  }

  /// Visible text of a subtree, whitespace collapsed, cut to `max_chars`.
  fn text_content(&self, node: NodeHandle<'_>, max_chars: usize) -> String {
    let mut raw = String::new();
    let mut skip: Option<NodeId> = None;
    for edge in node.traverse() {
      match edge {
        Edge::Open(current) => {
          if skip.is_some() {
            continue;
          }
          match current.value() {
            Node::Element(element) if current.id() != node.id() && is_hidden(element) => skip = Some(current.id()),
            Node::Element(element) if element.name() == "br" => raw.push(' '),
            Node::Text(text) => raw.push_str(text),
            _ => {}
          }
          if raw.len() > max_chars.saturating_mul(4) {
            break;
          }
        }
        Edge::Close(current) => {
          if skip == Some(current.id()) {
            skip = None;
          }
        }
      }
    }
    truncate_chars(&collapse_spaces(&clean_chars(&raw)), max_chars)
  }

  /// Renders inline children and wraps their text in `marker`, keeping surrounding spaces outside the markers.
  fn wrap(&mut self, node: NodeHandle<'_>, marker: &str) {
    if self.flags(node) & F_BLOCK != 0 {
      self.children(node);
      return;
    }
    let start = self.inline.len();
    self.children(node);
    if self.inline.len() < start {
      return;
    }
    let inner = self.inline.split_off(start);
    let trimmed = inner.trim_matches(' ');
    if trimmed.is_empty() {
      self.inline.push_str(&inner);
      return;
    }
    if trimmed.contains('\n') || trimmed.starts_with(marker) {
      self.inline.push_str(&inner);
      return;
    }
    if inner.starts_with(' ') && !self.inline.is_empty() && !self.inline.ends_with([' ', '\n']) {
      self.inline.push(' ');
    }
    self.inline.push_str(marker);
    self.inline.push_str(trimmed);
    self.inline.push_str(marker);
    if inner.ends_with(' ') || trimmed.ends_with(':') {
      self.inline.push(' ');
    }
  }

  fn code(&mut self, node: NodeHandle<'_>) {
    let text = self.text_content(node, usize::MAX);
    if text.is_empty() {
      return;
    }
    let fence = if text.contains('`') { "``" } else { "`" };
    if !self.inline.is_empty() && !self.inline.ends_with([' ', '\n']) {
      self.inline.push(' ');
    }
    let rendered = format!("{fence}{text}{fence}");
    self.push_inline(&rendered);
  }

  fn image(&mut self, element: &Element) {
    if is_tracking_pixel(element) {
      return;
    }
    let alt = element
      .attr("alt")
      .map(|alt| collapse_spaces(&clean_chars(alt)))
      .filter(|alt| !alt.is_empty());
    let src = element.attr("src").map(clean_url).unwrap_or_default();
    if let Some(cid) = src
      .get(..4)
      .filter(|scheme| scheme.eq_ignore_ascii_case("cid:"))
      .and(src.get(4..))
    {
      let cid = percent_decode(cid);
      let cid = cid.trim().trim_start_matches('<').trim_end_matches('>');
      if cid.is_empty() {
        return;
      }
      let alt = alt.unwrap_or_else(|| "image".to_string());
      let rendered = format!(
        "![{}]({})",
        escape_brackets(&alt),
        link_destination(&format!("attachment:{cid}"))
      );
      if !self.inline.is_empty() && !self.inline.ends_with([' ', '\n']) {
        self.inline.push(' ');
      }
      self.push_inline(&rendered);
    } else if let Some(alt) = alt.filter(|alt| !is_image_reference(alt) && !self.repeats_tail(alt)) {
      self.text(&alt);
    }
  }

  /// Whether `text` repeats what the current line already ends with.
  fn repeats_tail(&self, text: &str) -> bool {
    let key = visible_key(text);
    if key.is_empty() {
      return false;
    }
    let line = self.inline.rsplit('\n').next().unwrap_or_default();
    let tail = visible_key(line);
    tail.ends_with(&key)
      && tail
        .get(..tail.len() - key.len())
        .is_none_or(|before| before.is_empty() || before.ends_with(' '))
  }

  fn link(&mut self, node: NodeHandle<'_>, element: &Element) {
    let href = element.attr("href").map(clean_url).filter(|href| is_allowed_link(href));
    let (label, leading_space, trailing_space) = if self.flags(node) & F_BLOCK != 0 {
      let mut text = self.text_content(node, MAX_LINK_TEXT_CHARS);
      if text.is_empty() {
        text = first_image_alt(node).unwrap_or_default();
      }
      (text, true, true)
    } else {
      let start = self.inline.len();
      self.children(node);
      if self.inline.len() < start {
        return;
      }
      let inner = self.inline.split_off(start);
      let trimmed = inner.trim_matches([' ', '\n']).to_string();
      (trimmed, inner.starts_with(' '), inner.ends_with(' '))
    };
    if label.is_empty() || is_image_reference(&label) {
      return;
    }
    let Some(href) = href else {
      if leading_space && !self.inline.is_empty() && !self.inline.ends_with([' ', '\n']) {
        self.inline.push(' ');
      }
      self.push_inline(&label);
      if trailing_space {
        self.inline.push(' ');
      }
      return;
    };
    let mailto = href
      .get(..7)
      .is_some_and(|scheme| scheme.eq_ignore_ascii_case("mailto:"));
    let target = if mailto {
      href.get(7..).unwrap_or_default()
    } else {
      href.as_str()
    };
    let rendered = if label.eq_ignore_ascii_case(target) || label.eq_ignore_ascii_case(&href) {
      if mailto {
        label.clone()
      } else {
        format!("<{}>", href.replace('<', "%3C").replace('>', "%3E").replace(' ', "%20"))
      }
    } else {
      let text = if label.contains("![") {
        label.clone()
      } else {
        escape_brackets(&label)
      };
      let text = text.replace('\n', " ");
      format!("[{text}]({})", link_destination(&href))
    };
    if !self.collapse_duplicate_link(&label, &rendered) {
      if leading_space && !self.inline.is_empty() && !self.inline.ends_with([' ', '\n']) {
        self.inline.push(' ');
      }
      self.push_inline(&rendered);
    }
    if trailing_space && !self.inline.is_empty() && !self.inline.ends_with([' ', '\n']) {
      self.inline.push(' ');
    }
  }

  /// Handles a link whose label repeats what the line ends with: an identical preceding link absorbs it, and
  /// preceding plain text with the same words is replaced by it. Returns whether the link was handled.
  fn collapse_duplicate_link(&mut self, label: &str, rendered: &str) -> bool {
    let key = visible_key(label);
    if key.chars().count() < 3 {
      return false;
    }
    let trimmed_len = self.inline.trim_end().len();
    if trailing_link(&self.inline).is_some_and(|previous| visible_key(previous) == key) {
      return true;
    }
    if key.chars().count() < 12 || !self.repeats_tail(label) {
      return false;
    }
    let line_start = self
      .inline
      .get(..trimmed_len)
      .and_then(|head| head.rfind('\n'))
      .map_or(0, |index| index + 1);
    let line = self.inline.get(line_start..trimmed_len).unwrap_or_default();
    if visible_key(line) != key || line.contains("](") {
      return false;
    }
    self.inline.truncate(line_start);
    self.push_inline(rendered);
    true
  }

  fn heading(&mut self, node: NodeHandle<'_>, element: &Element) {
    let level = element
      .name()
      .get(1..)
      .and_then(|level| level.parse::<usize>().ok())
      .unwrap_or(1)
      .clamp(1, 6);
    let blocks = self.isolate(|walker| walker.children(node));
    let role = merged_role(&blocks);
    let text = collapse_spaces(&join(&blocks).replace("**", ""));
    if !text.is_empty() {
      self.push_block(format!("{} {text}", "#".repeat(level)), Kind::Para, role);
    }
  }

  fn list(&mut self, node: NodeHandle<'_>, ordered_start: Option<u64>) {
    let mut items: Vec<String> = Vec::new();
    let mut roles: Vec<Block> = Vec::new();
    let mut number = ordered_start.unwrap_or(1);
    for child in node.children() {
      let blocks = match child.value() {
        Node::Element(element) if is_hidden(element) => continue,
        Node::Element(element) if element.name() == "li" => self.isolate(|walker| walker.children(child)),
        Node::Element(element) => self.isolate(|walker| walker.element(child, element)),
        Node::Text(text) if !text.trim().is_empty() => self.isolate(|walker| walker.text(text)),
        _ => continue,
      };
      let text = blocks
        .iter()
        .filter(|block| block.kind != Kind::Break && !block.text.is_empty())
        .map(|block| block.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
      if text.is_empty() {
        continue;
      }
      let marker = match ordered_start {
        Some(_) => format!("{number}."),
        None => "-".to_string(),
      };
      number += 1;
      let indent = " ".repeat(marker.len() + 1);
      let mut item = String::new();
      for (index, line) in text.lines().enumerate() {
        if index == 0 {
          item.push_str(&marker);
          item.push(' ');
        } else {
          item.push('\n');
          if !line.is_empty() {
            item.push_str(&indent);
          }
        }
        item.push_str(line);
      }
      items.push(item);
      roles.extend(blocks);
    }
    if !items.is_empty() {
      let role = merged_role(&roles);
      self.push_block(items.join("\n"), Kind::Para, role);
    }
  }

  fn blockquote(&mut self, node: NodeHandle<'_>) {
    let blocks = self.isolate(|walker| walker.children(node));
    let role = merged_role(&blocks);
    let text = join(&blocks);
    if text.is_empty() {
      return;
    }
    let quoted = text.lines().map(|line| {
      if line.is_empty() {
        ">".to_string()
      } else {
        format!("> {line}")
      }
    });
    self.push_block(quoted.collect::<Vec<_>>().join("\n"), Kind::Para, role);
  }

  fn pre(&mut self, node: NodeHandle<'_>, element: &Element) {
    let mut raw = String::new();
    for descendant in node.descendants() {
      match descendant.value() {
        Node::Text(text) => raw.push_str(text),
        Node::Element(element) if element.name() == "br" => raw.push('\n'),
        _ => {}
      }
    }
    let text = clean_chars(&raw.replace("\r\n", "\n"));
    let text = text.trim_matches('\n');
    let text: String = text.lines().map(str::trim_end).collect::<Vec<_>>().join("\n");
    if text.trim().is_empty() {
      return;
    }
    let role = self.role();
    if element.classes().any(|class| class.starts_with("moz-")) {
      self.push_block(text, Kind::Line, role);
      return;
    }
    let longest_run = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest_run.max(2) + 1);
    self.push_block(format!("{fence}\n{text}\n{fence}"), Kind::Para, role);
  }

  fn table(&mut self, node: NodeHandle<'_>, element: &Element) {
    let rows = table_rows(node);
    if self.is_data_table(element, &rows)
      && let Some(markdown) = self.data_table(&rows)
    {
      let role = self.role();
      self.push_block(markdown, Kind::Para, role);
      return;
    }
    self.flush();
    for caption in node
      .children()
      .filter(|child| matches!(child.value(), Node::Element(e) if e.name() == "caption"))
    {
      self.block(caption, Kind::Line);
    }
    let mut previous_single = false;
    for row in rows {
      let cells: Vec<Vec<Block>> = row
        .iter()
        .map(|cell| self.isolate(|walker| walker.children(cell.node)))
        .collect();
      let filled: Vec<&Vec<Block>> = cells
        .iter()
        .filter(|blocks| {
          blocks
            .iter()
            .any(|block| block.kind != Kind::Break && !block.text.is_empty())
        })
        .collect();
      if filled.is_empty() {
        continue;
      }
      let single_lines: Option<Vec<&Block>> = filled
        .iter()
        .map(|blocks| {
          let mut texts = blocks
            .iter()
            .filter(|block| block.kind != Kind::Break && !block.text.is_empty());
          match (texts.next(), texts.next()) {
            (Some(block), None) if !block.text.contains('\n') => Some(block),
            _ => None,
          }
        })
        .collect();
      let merged = single_lines.filter(|lines| {
        lines.len() == 1
          || lines.iter().map(|block| block.text.chars().count() + 1).sum::<usize>() <= MAX_MERGED_ROW_CHARS
      });
      match merged {
        Some(lines) => {
          let role = merged_role(&lines.iter().map(|block| (*block).clone()).collect::<Vec<_>>());
          let text = lines
            .iter()
            .map(|block| block.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
          if !previous_single {
            self.push_break();
          }
          self.blocks.push(Block::new(text, Kind::Line, role));
          previous_single = true;
        }
        None => {
          for blocks in cells {
            if blocks
              .iter()
              .all(|block| block.kind == Kind::Break || block.text.is_empty())
            {
              continue;
            }
            self.push_break();
            self.blocks.extend(blocks);
          }
          previous_single = false;
        }
      }
    }
    self.push_break();
  }

  fn push_break(&mut self) {
    if self.blocks.last().is_some_and(|block| block.kind != Kind::Break) {
      self.blocks.push(Block::brk());
    }
  }

  fn is_data_table(&self, element: &Element, rows: &[Vec<Cell<'_>>]) -> bool {
    if element
      .attr("role")
      .is_some_and(|role| role.eq_ignore_ascii_case("presentation") || role.eq_ignore_ascii_case("none"))
    {
      return false;
    }
    if rows.len() < 2 {
      return false;
    }
    if rows
      .iter()
      .flatten()
      .any(|cell| self.flags(cell.node) & (F_TABLE | F_HEAVY) != 0)
    {
      return false;
    }
    let widths: Vec<usize> = rows.iter().map(|row| row.iter().map(|cell| cell.span).sum()).collect();
    let max_width = widths.iter().copied().max().unwrap_or(0);
    if max_width < 2 {
      return false;
    }
    let has_header = rows.iter().flatten().any(|cell| cell.header);
    has_header || widths.iter().all(|width| *width == max_width)
  }

  fn data_table(&mut self, rows: &[Vec<Cell<'_>>]) -> Option<String> {
    let mut grid: Vec<Vec<String>> = Vec::with_capacity(rows.len());
    for row in rows {
      let mut line = Vec::new();
      for cell in row {
        let blocks = self.isolate(|walker| walker.children(cell.node));
        if blocks
          .iter()
          .filter(|block| block.kind != Kind::Break && !block.text.is_empty())
          .count()
          > 1
        {
          return None;
        }
        let text = collapse_spaces(&join(&blocks)).replace('|', "\\|");
        if text.chars().count() > MAX_CELL_CHARS {
          return None;
        }
        line.push(text);
        line.extend(std::iter::repeat_n(String::new(), cell.span.saturating_sub(1)));
      }
      grid.push(line);
    }
    let width = grid.iter().map(Vec::len).max().unwrap_or(0);
    for line in &mut grid {
      line.resize(width, String::new());
    }
    let keep: Vec<usize> = (0..width)
      .filter(|column| {
        grid
          .iter()
          .any(|line| line.get(*column).is_some_and(|cell| !cell.is_empty()))
      })
      .collect();
    grid.retain(|line| line.iter().any(|cell| !cell.is_empty()));
    if keep.len() < 2 || grid.len() < 2 {
      return None;
    }
    let render = |line: &Vec<String>| {
      let cells: Vec<&str> = keep
        .iter()
        .map(|column| line.get(*column).map_or("", String::as_str))
        .collect();
      format!("| {} |", cells.join(" | "))
    };
    let mut out = Vec::with_capacity(grid.len() + 1);
    let mut lines = grid.iter();
    if let Some(header) = lines.next() {
      out.push(render(header));
      out.push(format!("|{}", " --- |".repeat(keep.len())));
    }
    out.extend(lines.map(render));
    Some(out.join("\n"))
  }
}

struct Cell<'d> {
  node: NodeHandle<'d>,
  span: usize,
  header: bool,
}

/// Rows of this table only (not of nested tables), skipping hidden rows and cells.
fn table_rows<'d>(table: NodeHandle<'d>) -> Vec<Vec<Cell<'d>>> {
  let mut rows = Vec::new();
  let mut push_row = |row: NodeHandle<'d>| {
    let cells: Vec<Cell<'d>> = row
      .children()
      .filter_map(|cell| match cell.value() {
        Node::Element(element) if !is_hidden(element) && matches!(element.name(), "td" | "th") => Some(Cell {
          node: cell,
          span: element
            .attr("colspan")
            .and_then(|span| span.trim().parse::<usize>().ok())
            .unwrap_or(1)
            .clamp(1, 50),
          header: element.name() == "th",
        }),
        _ => None,
      })
      .collect();
    if !cells.is_empty() {
      rows.push(cells);
    }
  };
  for child in table.children() {
    match child.value() {
      Node::Element(element) if is_hidden(element) => {}
      Node::Element(element) if element.name() == "tr" => push_row(child),
      Node::Element(element) if matches!(element.name(), "thead" | "tbody" | "tfoot") => {
        for row in child.children() {
          if let Node::Element(element) = row.value()
            && element.name() == "tr"
            && !is_hidden(element)
          {
            push_row(row);
          }
        }
      }
      _ => {}
    }
  }
  rows
}

fn first_image_alt(node: NodeHandle<'_>) -> Option<String> {
  node.descendants().find_map(|descendant| match descendant.value() {
    Node::Element(element) if element.name() == "img" && !is_tracking_pixel(element) => element
      .attr("alt")
      .map(|alt| collapse_spaces(&clean_chars(alt)))
      .filter(|alt| !alt.is_empty()),
    _ => None,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  fn convert(html: &str) -> String {
    let mut warnings = Vec::new();
    join(&html_to_blocks(html, &Limits::default(), &mut warnings))
  }

  #[test]
  fn renders_inline_formatting() {
    assert_eq!(
      convert("<p>Hello <b> big </b>world, <i>really</i>.</p>"),
      "Hello **big** world, *really*."
    );
    assert_eq!(
      convert("<p><a href='https://example.com/x'>Open <b>it</b></a></p>"),
      "[Open **it**](https://example.com/x)"
    );
    assert_eq!(convert("<p><a href='javascript:alert(1)'>Click</a></p>"), "Click");
    assert_eq!(
      convert("<p><a href='mailto:jpark@example.com'>jpark@example.com</a></p>"),
      "jpark@example.com"
    );
    assert_eq!(
      convert("<p><a href='https://example.com'>https://example.com</a></p>"),
      "<https://example.com>"
    );
  }

  #[test]
  fn drops_hidden_and_pixels() {
    let html = "<div style='display:none'>preview</div><p>Hi<img src='https://t.example.com/p.gif' width='1' height='1'></p>\
                <script>alert(1)</script><style>p{}</style>";
    assert_eq!(convert(html), "Hi");
  }

  #[test]
  fn email_divs_join_as_lines() {
    let html = "<div dir='ltr'>Hi Jordan,<div><br></div><div>Line one</div><div>Line two</div></div>";
    assert_eq!(convert(html), "Hi Jordan,\n\nLine one\nLine two");
  }

  #[test]
  fn renders_lists_and_quotes() {
    assert_eq!(
      convert("<ul><li>One</li><li>Two<ul><li>Inner</li></ul></li></ul>"),
      "- One\n- Two\n  - Inner"
    );
    assert_eq!(
      convert("<ol start='3'><li>Three</li><li>Four</li></ol>"),
      "3. Three\n4. Four"
    );
    assert_eq!(convert("<blockquote><p>a</p><p>b</p></blockquote>"), "> a\n>\n> b");
  }

  #[test]
  fn deep_nesting_is_bounded() {
    let html = format!("{}deep{}", "<div>".repeat(5000), "</div>".repeat(5000));
    let mut warnings = Vec::new();
    let blocks = html_to_blocks(&html, &Limits::default(), &mut warnings);
    assert_eq!(join(&blocks), "deep");
    assert_eq!(warnings, vec![Warning::HtmlDepthLimit]);
  }
}
