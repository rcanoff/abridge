//! Markdown blocks tagged with where they came from, and the quote/signature split shared by HTML and plain text.
//!
//! Converters emit a flat list of [`Block`]s in reading order. DOM markers (Gmail, Outlook, Apple Mail, ...) and
//! plain-text markers (`>` runs, `-- `) tag blocks as quoted or signature; [`split`] then applies text heuristics
//! common to both sources and cuts off the trailing quoted history and signature.

use crate::text::tidy_lines;

/// Where a block came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
  Body,
  Quote,
  Signature,
}

/// How a block joins its neighbours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
  /// A paragraph-level block: blank line before and after.
  Para,
  /// A line-level block (an email `<div>` line or a plain text line group): a single newline between two lines.
  Line,
  /// A forced paragraph break between line blocks; carries no text.
  Break,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Block {
  pub text: String,
  pub kind: Kind,
  pub role: Role,
}

impl Block {
  pub fn new(text: String, kind: Kind, role: Role) -> Self {
    Self { text, kind, role }
  }

  pub fn brk() -> Self {
    Self::new(String::new(), Kind::Break, Role::Body)
  }

  fn has_text(&self) -> bool {
    self.kind != Kind::Break && !self.text.is_empty()
  }
}

/// Joins blocks into Markdown: a single newline between adjacent line blocks, a blank line otherwise.
pub(crate) fn join(blocks: &[Block]) -> String {
  let mut out = String::new();
  let mut previous_line = false;
  let mut broke = false;
  for block in blocks {
    if block.kind == Kind::Break {
      broke = true;
      continue;
    }
    if block.text.is_empty() {
      continue;
    }
    if !out.is_empty() {
      out.push_str(if previous_line && block.kind == Kind::Line && !broke {
        "\n"
      } else {
        "\n\n"
      });
    }
    out.push_str(&block.text);
    previous_line = block.kind == Kind::Line;
    broke = false;
  }
  tidy_lines(&out)
}

/// The role shared by every text block, or `Body` when they differ.
pub(crate) fn merged_role(blocks: &[Block]) -> Role {
  let mut roles = blocks.iter().filter(|block| block.has_text()).map(|block| block.role);
  match roles.next() {
    Some(first) if roles.all(|role| role == first) => first,
    _ => Role::Body,
  }
}

/// Body Markdown with trailing quoted history and signature separated.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Split {
  pub body: String,
  pub quoted: Option<String>,
  pub signature: Option<String>,
}

const MAX_SIGNATURE_LINES: usize = 20;

/// Separates trailing quoted history and the signature from the body. With `enabled` false (forwards), everything
/// stays in the body. When nothing but quoted text is left, the quote is the body.
pub(crate) fn split(mut blocks: Vec<Block>, enabled: bool) -> Split {
  tidy_header_fields(&mut blocks);
  if !enabled {
    return whole(&blocks);
  }
  mark_hard_cuts(&mut blocks);
  move_attributions(&mut blocks);
  mark_signature_delimiter(&mut blocks);
  mark_mobile_footer(&mut blocks);
  mark_closing_signature(&mut blocks);
  move_attributions(&mut blocks);
  let Some(last_body) = last_body_index(&blocks) else {
    return whole(&blocks);
  };
  let trailing = blocks.get(last_body + 1..).unwrap_or_default();
  if trailing
    .iter()
    .find(|block| block.role == Role::Quote && block.has_text())
    .is_some_and(|block| block.text.lines().take(3).any(is_forward_marker))
  {
    return whole(&blocks);
  }
  let quoted: Vec<Block> = trailing
    .iter()
    .filter(|block| block.role == Role::Quote)
    .cloned()
    .collect();
  let signature: Vec<Block> = trailing
    .iter()
    .filter(|block| block.role == Role::Signature)
    .cloned()
    .collect();
  Split {
    body: join(blocks.get(..=last_body).unwrap_or_default()),
    quoted: non_empty(join(&quoted)),
    signature: non_empty(join(&signature)),
  }
}

fn whole(blocks: &[Block]) -> Split {
  Split {
    body: join(blocks),
    quoted: None,
    signature: None,
  }
}

fn non_empty(text: String) -> Option<String> {
  (!text.is_empty()).then_some(text)
}

fn last_body_index(blocks: &[Block]) -> Option<usize> {
  blocks
    .iter()
    .rposition(|block| block.role == Role::Body && block.has_text())
}

/// Normalized lines of the next `max_blocks` text blocks starting at `from`, skipping breaks.
fn following_lines(blocks: &[Block], from: usize, max_blocks: usize) -> Vec<String> {
  blocks
    .iter()
    .skip(from)
    .filter(|block| block.has_text())
    .take(max_blocks)
    .flat_map(|block| block.text.lines().map(normalize_header_line).collect::<Vec<_>>())
    .take(14)
    .collect()
}

fn normalize_header_line(line: &str) -> String {
  line.replace(['*', '_'], "").trim().to_lowercase()
}

const FROM_LABELS: &[&str] = &["from:", "de:", "von:", "da:", "van:", "från:", "fra:", "od:"];
const SENT_LABELS: &[&str] = &[
  "sent:",
  "date:",
  "enviado:",
  "enviada em:",
  "enviado em:",
  "data:",
  "gesendet:",
  "datum:",
  "fecha:",
  "envoyé :",
  "envoyé:",
  "inviato:",
  "verzonden:",
  "skickat:",
  "sendt:",
];
const SUBJECT_LABELS: &[&str] = &[
  "subject:",
  "assunto:",
  "asunto:",
  "betreff:",
  "objet :",
  "objet:",
  "oggetto:",
  "onderwerp:",
  "ämne:",
  "emne:",
  "temat:",
];

fn starts_with_any(line: &str, labels: &[&str]) -> bool {
  labels.iter().any(|label| line.starts_with(label))
}

const OTHER_HEADER_LABELS: &[&str] = &[
  "to:",
  "cc:",
  "bcc:",
  "cco:",
  "reply-to:",
  "para:",
  "an:",
  "à :",
  "à:",
  "a:",
  "aan:",
  "till:",
  "til:",
  "do:",
  "kopie:",
];

fn is_header_label(label: &str) -> bool {
  [FROM_LABELS, SENT_LABELS, SUBJECT_LABELS, OTHER_HEADER_LABELS]
    .iter()
    .any(|labels| labels.contains(&label))
}

/// The label of a header line (`**Cc:** x`, `Cc:`), normalized, and whether a value follows it.
fn header_field(line: &str) -> Option<(String, bool)> {
  let plain = normalize_header_line(line);
  let colon = plain.find(':')?;
  let label = plain.get(..=colon)?;
  is_header_label(label).then(|| {
    (
      label.to_string(),
      !plain.get(colon + 1..).unwrap_or_default().trim().is_empty(),
    )
  })
}

/// Splits `**From:** a **Sent:** b` into one field per line.
fn split_header_fields(line: &str) -> Vec<String> {
  let mut out = Vec::new();
  let mut start = 0;
  let mut search = 0;
  while let Some(offset) = line.get(search..).and_then(|rest| rest.find(" **")) {
    let position = search + offset;
    let rest = line.get(position + 3..).unwrap_or_default();
    let is_field = rest
      .find("**")
      .and_then(|end| rest.get(..end))
      .is_some_and(|label| label.ends_with(':') && is_header_label(&label.trim().to_lowercase()));
    if is_field {
      out.push(line.get(start..position).unwrap_or_default().trim_end().to_string());
      start = position + 1;
    }
    search = position + 3;
  }
  out.push(line.get(start..).unwrap_or_default().to_string());
  out
}

/// In reply/forward header blocks (`From:` plus `Sent:`/`Date:` or `Subject:`): one field per line, and fields
/// without a value removed.
fn tidy_header_fields(blocks: &mut [Block]) {
  for block in blocks.iter_mut().filter(|block| block.kind != Kind::Break) {
    let fields: Vec<String> = block.text.lines().flat_map(split_header_fields).collect();
    let labels: Vec<String> = fields
      .iter()
      .filter_map(|line| header_field(line))
      .map(|(label, _)| label)
      .collect();
    let is_header = labels.iter().any(|label| FROM_LABELS.contains(&label.as_str()))
      && labels
        .iter()
        .any(|label| SENT_LABELS.contains(&label.as_str()) || SUBJECT_LABELS.contains(&label.as_str()));
    if !is_header {
      continue;
    }
    let kept: Vec<String> = fields
      .into_iter()
      .filter(|line| !matches!(header_field(line), Some((_, false))))
      .collect();
    block.text = kept.join("\n");
  }
}

const CLOSINGS: &[&str] = &[
  "regards",
  "best regards",
  "kind regards",
  "warm regards",
  "warmest regards",
  "many regards",
  "best wishes",
  "best",
  "all the best",
  "thanks",
  "thank you",
  "thanks again",
  "thanks so much",
  "thank you so much",
  "many thanks",
  "cheers",
  "sincerely",
  "yours sincerely",
  "yours truly",
  "respectfully",
  "cordially",
  "take care",
  "atenciosamente",
  "att",
  "atte",
  "abraços",
  "abraço",
  "um abraço",
  "abs",
  "obrigado",
  "obrigada",
  "muito obrigado",
  "muito obrigada",
  "grato",
  "grata",
  "cordialmente",
  "saludos",
  "un saludo",
  "saludos cordiales",
  "gracias",
  "muchas gracias",
  "mit freundlichen grüßen",
  "viele grüße",
  "beste grüße",
  "liebe grüße",
  "cordialement",
  "bien à vous",
  "merci",
  "cordiali saluti",
  "grazie",
  "met vriendelijke groet",
];

/// A sign-off line such as `Best regards,`, `Obrigado!` or `Thanks, Riley`.
fn is_closing_line(line: &str) -> bool {
  let lower = line
    .replace(['*', '_'], "")
    .trim()
    .trim_start_matches(['-', '—', ' '])
    .to_lowercase();
  if lower.is_empty() || lower.chars().count() > 40 {
    return false;
  }
  let head = lower.trim_end_matches([',', '!', '.', ' ', ';', '-']);
  if CLOSINGS.contains(&head) {
    return true;
  }
  head.split_once(',').is_some_and(|(phrase, name)| {
    CLOSINGS.contains(&phrase.trim()) && !name.trim().is_empty() && name.split_whitespace().count() <= 3
  })
}

const LEGAL_MARKERS: &[&str] = &[
  "confidential",
  "confidencial",
  "privileged",
  "intended recipient",
  "intended solely",
  "intended only",
  "destinatário",
  "destinatario",
  "disclaimer",
  "aviso legal",
  "received this",
  "recebeu esta",
  "recebeu este",
  "ha recibido",
  "this e-mail and any",
  "this email and any",
  "this message and any",
  "vertraulich",
  "notify the sender",
  "delete this",
  "proibida",
  "prohibited",
];

/// A confidentiality or legal footer paragraph: long, and naming at least two legal markers.
fn is_legal_footer(text: &str) -> bool {
  let lower = text.to_lowercase();
  (120..=4000).contains(&text.len()) && LEGAL_MARKERS.iter().filter(|marker| lower.contains(*marker)).count() >= 2
}

const MAX_CLOSING_TAIL_LINES: usize = 7;
const MAX_CONTACT_LINE_CHARS: usize = 80;

/// Marks a trailing sign-off (a closing line followed by short name/contact lines) and trailing legal footers as
/// signature. Only text at the very end of the new text is considered, and real content stays in the body.
fn mark_closing_signature(blocks: &mut Vec<Block>) {
  let Some(last) = last_body_index(blocks) else {
    return;
  };
  // Trailing legal footer paragraphs.
  let mut legal_start = None;
  for index in (0..=last).rev() {
    let Some(block) = blocks.get(index) else {
      break;
    };
    if block.kind == Kind::Break || block.text.is_empty() {
      continue;
    }
    if block.role == Role::Body && is_legal_footer(&block.text) {
      legal_start = Some(index);
    } else {
      break;
    }
  }
  let search_end = legal_start.unwrap_or(last + 1);
  // Lines before the footer, newest first, within body blocks only.
  let mut seen = 0usize;
  let mut cut = None;
  'blocks: for block_index in (0..search_end).rev() {
    let Some(block) = blocks.get(block_index) else {
      continue;
    };
    if block.kind == Kind::Break || block.text.is_empty() {
      continue;
    }
    if block.role != Role::Body {
      break;
    }
    let lines: Vec<&str> = block.text.lines().collect();
    for (line_index, line) in lines.iter().enumerate().rev() {
      if is_closing_line(line) {
        cut = Some((block_index, line_index, seen));
        break 'blocks;
      }
      seen += 1;
      if seen > MAX_CLOSING_TAIL_LINES
        || line.chars().count() > MAX_CONTACT_LINE_CHARS
        || line.trim_start().starts_with('|')
      {
        break 'blocks;
      }
    }
  }
  let has_body_before = |blocks: &[Block], block_index: usize, line_index: usize| {
    line_index > 0
      || blocks
        .iter()
        .take(block_index)
        .any(|block| block.role == Role::Body && block.has_text())
  };
  let closing_cut = cut.filter(|(block_index, line_index, tail)| {
    (*tail > 0 || legal_start.is_some()) && has_body_before(blocks, *block_index, *line_index)
  });
  let legal_cut = legal_start.filter(|start| has_body_before(blocks, *start, 0));
  let start = match closing_cut {
    Some((block_index, line_index, _)) => split_block_at_line(blocks, block_index, line_index, Role::Signature),
    None => match legal_cut {
      Some(start) => {
        if let Some(block) = blocks.get_mut(start) {
          block.role = Role::Signature;
        }
        start
      }
      _ => return,
    },
  };
  for block in blocks.iter_mut().skip(start + 1) {
    if block.role == Role::Quote {
      break;
    }
    block.role = Role::Signature;
  }
}

/// An Outlook-style header block (`From:` then `Sent:`/`Date:` and `Subject:`) starting at `lines[0]`.
fn is_header_block(lines: &[String]) -> bool {
  let Some(first) = lines.first() else {
    return false;
  };
  starts_with_any(first, FROM_LABELS)
    && lines
      .iter()
      .skip(1)
      .take(8)
      .any(|line| starts_with_any(line, SENT_LABELS))
    && lines
      .iter()
      .skip(1)
      .take(8)
      .any(|line| starts_with_any(line, SUBJECT_LABELS))
}

const ORIGINAL_MESSAGE_MARKERS: &[&str] = &[
  "original message",
  "mensagem original",
  "mensaje original",
  "message d'origine",
  "ursprüngliche nachricht",
  "messaggio originale",
  "oorspronkelijk bericht",
  "ursprungligt meddelande",
];

fn is_original_message_marker(line: &str) -> bool {
  let trimmed = line.trim();
  if !trimmed.starts_with("--") {
    return false;
  }
  let inner = trimmed
    .trim_matches(|c: char| c == '-' || c == ' ' || c == '*')
    .to_lowercase();
  ORIGINAL_MESSAGE_MARKERS.contains(&inner.as_str())
}

fn is_underscore_rule(line: &str) -> bool {
  let trimmed = line.trim();
  trimmed.len() >= 10 && trimmed.chars().all(|c| c == '_')
}

pub(crate) fn is_forward_marker(line: &str) -> bool {
  let lower = line.to_lowercase();
  [
    "forwarded message",
    "begin forwarded message",
    "mensagem encaminhada",
    "mensaje reenviado",
    "message transféré",
    "weitergeleitete nachricht",
    "messaggio inoltrato",
    "doorgestuurd bericht",
  ]
  .iter()
  .any(|marker| lower.contains(marker))
}

/// Marks everything from an "Original Message" line or an Outlook header block onward as quoted.
fn mark_hard_cuts(blocks: &mut Vec<Block>) {
  let cut = (0..blocks.len()).find_map(|index| {
    let block = blocks.get(index)?;
    if block.role != Role::Body || !block.has_text() {
      return None;
    }
    for (line_index, line) in block.text.lines().enumerate() {
      if is_original_message_marker(line) {
        return Some((index, line_index));
      }
      let underscore = is_underscore_rule(line);
      if !underscore && !starts_with_any(&normalize_header_line(line), FROM_LABELS) {
        continue;
      }
      let mut lines: Vec<String> = block
        .text
        .lines()
        .skip(line_index)
        .take(14)
        .map(normalize_header_line)
        .collect();
      lines.extend(following_lines(blocks, index + 1, 6));
      let header_lines = if underscore {
        lines.get(1..).unwrap_or_default()
      } else {
        &lines[..]
      };
      if is_header_block(header_lines) {
        return Some((index, line_index));
      }
    }
    None
  });
  let Some((index, line_index)) = cut else {
    return;
  };
  let tail = split_block_at_line(blocks, index, line_index, Role::Quote);
  for block in blocks.iter_mut().skip(tail + 1) {
    block.role = Role::Quote;
  }
}

/// Splits block `index` at `line_index`; the lines from there on keep the block's place with `role`.
/// Returns the index of the tail block.
fn split_block_at_line(blocks: &mut Vec<Block>, index: usize, line_index: usize, role: Role) -> usize {
  let Some(block) = blocks.get_mut(index) else {
    return index;
  };
  if line_index == 0 {
    block.role = role;
    return index;
  }
  let lines: Vec<&str> = block.text.lines().collect();
  let head = lines.get(..line_index).unwrap_or_default().join("\n");
  let tail = lines.get(line_index..).unwrap_or_default().join("\n");
  let kind = block.kind;
  block.text = head;
  blocks.insert(index + 1, Block::new(tail, kind, role));
  index + 1
}

fn is_signature_delimiter(line: &str) -> bool {
  line.trim_end() == "--"
}

/// Finds the last `-- ` delimiter in the body and marks what follows (up to the next quote) as signature.
fn mark_signature_delimiter(blocks: &mut Vec<Block>) {
  let found = blocks.iter().enumerate().rev().find_map(|(index, block)| {
    if block.role != Role::Body || !block.has_text() {
      return None;
    }
    block
      .text
      .lines()
      .collect::<Vec<_>>()
      .iter()
      .rposition(|line| is_signature_delimiter(line))
      .map(|line| (index, line))
  });
  let Some((index, line_index)) = found else {
    return;
  };
  let signature_lines: usize = blocks
    .iter()
    .skip(index)
    .take_while(|block| block.role != Role::Quote)
    .map(|block| block.text.lines().count())
    .sum::<usize>()
    .saturating_sub(line_index + 1);
  if signature_lines == 0 || signature_lines > MAX_SIGNATURE_LINES {
    return;
  }
  let tail = split_block_at_line(blocks, index, line_index, Role::Signature);
  if let Some(block) = blocks.get_mut(tail) {
    block.text = block.text.lines().skip(1).collect::<Vec<_>>().join("\n");
    block.kind = Kind::Para;
  }
  for block in blocks.iter_mut().skip(tail + 1) {
    if block.role == Role::Quote {
      break;
    }
    block.role = Role::Signature;
  }
}

const MOBILE_FOOTERS: &[&str] = &[
  "sent from my ",
  "sent from outlook",
  "sent from mail for windows",
  "sent from proton mail",
  "get outlook for ",
  "enviado do meu ",
  "enviado desde mi ",
  "envoyé de mon ",
  "von meinem ",
  "inviato da ",
  "obter o outlook para ",
];

/// Marks a final "Sent from my iPhone"-style line as signature.
fn mark_mobile_footer(blocks: &mut [Block]) {
  let Some(index) = last_body_index(blocks) else {
    return;
  };
  let Some(block) = blocks.get_mut(index) else {
    return;
  };
  let lower = block.text.trim().to_lowercase();
  if lower.len() <= 80 && !lower.contains('\n') && MOBILE_FOOTERS.iter().any(|footer| lower.starts_with(footer)) {
    block.role = Role::Signature;
  }
}

const ATTRIBUTION_WORDS: &[&str] = &[
  "wrote",
  "writes",
  "escreveu",
  "escribió",
  "écrit",
  "schrieb",
  "scritto",
  "schreef",
  "skrev",
  "napisał",
  "kirjoitti",
  "написал",
  "yazdı",
];

/// An "On <date>, <name> wrote:" line in one of the common languages.
pub(crate) fn is_attribution(text: &str) -> bool {
  let text = text.trim();
  if text.is_empty() || text.chars().count() > 300 || !text.ends_with(':') {
    return false;
  }
  let lower = text.to_lowercase();
  ATTRIBUTION_WORDS.iter().any(|word| lower.contains(word)) && text.chars().any(|c| c.is_ascii_digit() || c == '@')
}

/// Moves an attribution line that directly precedes trailing quoted text into the quote.
fn move_attributions(blocks: &mut Vec<Block>) {
  for _ in 0..4 {
    let Some(index) = last_body_index(blocks) else {
      return;
    };
    let next_is_quote = blocks
      .iter()
      .skip(index + 1)
      .find(|block| block.has_text())
      .is_some_and(|block| block.role == Role::Quote);
    let Some(block) = blocks.get(index) else {
      return;
    };
    let lines: Vec<&str> = block.text.lines().collect();
    let count = lines.len();
    let last_one = lines.last().copied().unwrap_or_default();
    let last_two = lines.get(count.saturating_sub(2)..).unwrap_or_default().join(" ");
    let take = if is_attribution(last_one) {
      1
    } else if count >= 2 && is_attribution(&last_two) {
      2
    } else {
      return;
    };
    // An attribution followed by nothing (the quote markers were lost) still starts a quote.
    let ends_message = blocks.iter().skip(index + 1).all(|block| !block.has_text());
    if !next_is_quote && !ends_message {
      return;
    }
    split_block_at_line(blocks, index, count - take, Role::Quote);
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn line(text: &str, role: Role) -> Block {
    Block::new(text.to_string(), Kind::Line, role)
  }

  #[test]
  fn joins_lines_and_paragraphs() {
    let blocks = vec![
      line("a", Role::Body),
      line("b", Role::Body),
      Block::brk(),
      line("c", Role::Body),
      Block::new("d".into(), Kind::Para, Role::Body),
    ];
    assert_eq!(join(&blocks), "a\nb\n\nc\n\nd");
  }

  #[test]
  fn quote_only_stays_body() {
    let split = split(vec![line("> hi", Role::Quote)], true);
    assert_eq!(split.body, "> hi");
    assert_eq!(split.quoted, None);
  }

  #[test]
  fn interleaved_quotes_stay_inline() {
    let blocks = vec![
      line("> question?", Role::Quote),
      Block::brk(),
      line("answer", Role::Body),
      Block::brk(),
      line("> old", Role::Quote),
    ];
    let split = split(blocks, true);
    assert_eq!(split.body, "> question?\n\nanswer");
    assert_eq!(split.quoted.as_deref(), Some("> old"));
  }

  #[test]
  fn cuts_at_outlook_header() {
    let blocks = vec![
      line("Sounds good.", Role::Body),
      Block::brk(),
      line(
        "**From:** Jordan Park\n**Sent:** Monday\n**To:** Riley\n**Subject:** Plan",
        Role::Body,
      ),
      Block::brk(),
      line("Old text", Role::Body),
    ];
    let split = split(blocks, true);
    assert_eq!(split.body, "Sounds good.");
    assert_eq!(
      split.quoted.as_deref(),
      Some("**From:** Jordan Park\n**Sent:** Monday\n**To:** Riley\n**Subject:** Plan\n\nOld text")
    );
  }

  #[test]
  fn detects_attribution_languages() {
    assert!(is_attribution(
      "On Mon, Nov 23, 2026 at 10:00 AM Jordan Park <jpark@example.com> wrote:"
    ));
    assert!(is_attribution(
      "Em seg., 23 de nov. de 2026 às 10:00, Jordan Park <jpark@example.com> escreveu:"
    ));
    assert!(is_attribution(
      "Am Mo., 23. Nov. 2026 um 10:00 Uhr schrieb Jordan Park <jpark@example.com>:"
    ));
    assert!(!is_attribution("She wrote:"));
  }
}
