//! Argument parsing and response rendering for the fake IMAP server.

use super::{FakeMailbox, FakeMessage};

/// Every double-quoted string of `text`, unescaped.
pub(super) fn quoted(text: &str) -> Vec<String> {
  let mut out = Vec::new();
  let mut chars = text.chars();
  while let Some(ch) = chars.next() {
    if ch != '"' {
      continue;
    }
    let mut value = String::new();
    while let Some(ch) = chars.next() {
      match ch {
        '\\' => value.extend(chars.next()),
        '"' => break,
        other => value.push(other),
      }
    }
    out.push(value);
  }
  out
}

/// Whether `uid` is in a UID set such as `1:3,7`.
pub(super) fn in_set(set: &str, uid: u32) -> bool {
  set.split(',').any(|item| match item.split_once(':') {
    Some((a, b)) => {
      let (a, b) = (parse_uid(a), parse_uid(b));
      (a.min(b)..=a.max(b)).contains(&uid)
    }
    None => parse_uid(item) == uid,
  })
}

fn parse_uid(text: &str) -> u32 {
  if text == "*" {
    u32::MAX
  } else {
    text.parse().unwrap_or(0)
  }
}

/// A UID set in IMAP syntax.
pub(super) fn set_text(uids: &[u32]) -> String {
  uids.iter().map(u32::to_string).collect::<Vec<_>>().join(",")
}

/// The number after `keyword` in `text` (`CHANGEDSINCE 12`).
pub(super) fn number_after(text: &str, keyword: &str) -> Option<u64> {
  let upper = text.to_ascii_uppercase();
  let start = upper.find(keyword)? + keyword.len();
  text
    .get(start..)?
    .trim_start()
    .split(|c: char| !c.is_ascii_digit())
    .next()?
    .parse()
    .ok()
}

pub(super) fn flags_text(flags: &[String]) -> String {
  flags.join(" ")
}

fn literal(out: &mut Vec<u8>, bytes: &[u8]) {
  out.extend_from_slice(format!("{{{}}}\r\n", bytes.len()).as_bytes());
  out.extend_from_slice(bytes);
}

fn header_section(raw: &[u8]) -> &[u8] {
  raw
    .windows(4)
    .position(|w| w == b"\r\n\r\n")
    .map_or(raw, |end| &raw[..end + 4])
}

fn body_section(raw: &[u8]) -> &[u8] {
  raw
    .windows(4)
    .position(|w| w == b"\r\n\r\n")
    .map_or(&[][..], |end| &raw[end + 4..])
}

/// Every section a `BODY.PEEK[...]<0.N>` item asks for, in order: `(section, max)`. Header-field items are not
/// sections here.
pub(super) fn peek_sections(items: &str) -> Vec<(String, usize)> {
  let mut out = Vec::new();
  let mut rest = items;
  while let Some(found) = rest.find("BODY.PEEK[") {
    let start = found + "BODY.PEEK[".len();
    let Some(close) = rest.get(start..).and_then(|tail| tail.find(']')) else {
      break;
    };
    let end = start + close;
    let section = rest.get(start..end).unwrap_or_default().to_owned();
    let tail = rest.get(end..).unwrap_or_default();
    let max = if tail.starts_with("]<0.") {
      number_after(tail, "<0.").unwrap_or(u64::MAX)
    } else {
      u64::MAX
    };
    if !section.starts_with("HEADER") {
      out.push((section, usize::try_from(max).unwrap_or(usize::MAX)));
    }
    rest = tail;
  }
  out
}

/// One `* n FETCH (...)` response for the requested items.
pub(super) fn fetch_response(seq: usize, message: &FakeMessage, items: &str, condstore: bool) -> Vec<u8> {
  let mut out = format!(
    "* {seq} FETCH (UID {} FLAGS ({})",
    message.uid,
    flags_text(&message.flags)
  )
  .into_bytes();
  if condstore && items.contains("MODSEQ") {
    out.extend_from_slice(format!(" MODSEQ ({})", message.modseq).as_bytes());
  }
  if items.contains("X-GM-MSGID") && message.gm_msgid != 0 {
    out.extend_from_slice(format!(" X-GM-MSGID {}", message.gm_msgid).as_bytes());
  }
  if items.contains("X-GM-THRID") && message.gm_thrid != 0 {
    out.extend_from_slice(format!(" X-GM-THRID {}", message.gm_thrid).as_bytes());
  }
  if items.contains("INTERNALDATE") {
    out.extend_from_slice(b" INTERNALDATE \"14-Nov-2026 09:30:00 +0000\"");
  }
  if items.contains("RFC822.SIZE") {
    out.extend_from_slice(format!(" RFC822.SIZE {}", message.raw.len()).as_bytes());
  }
  if items.contains("BODYSTRUCTURE") {
    let structure = message.structure.clone().unwrap_or_else(|| {
      let body = body_section(&message.raw);
      let lines = body.split(|b| *b == b'\n').count();
      format!(
        "(\"text\" \"plain\" (\"charset\" \"utf-8\") NIL NIL \"7bit\" {} {lines} NIL NIL NIL NIL)",
        body.len()
      )
    });
    out.extend_from_slice(format!(" BODYSTRUCTURE {structure}").as_bytes());
  }
  if items.contains("BODY.PEEK[HEADER]") {
    let header = header_section(&message.raw);
    let max = number_after(items, "BODY.PEEK[HEADER]<0.")
      .and_then(|max| usize::try_from(max).ok())
      .unwrap_or(usize::MAX);
    out.extend_from_slice(b" BODY[HEADER]<0> ");
    literal(&mut out, &header[..header.len().min(max)]);
  } else if items.contains("BODY.PEEK[HEADER") {
    out.extend_from_slice(b" BODY[HEADER.FIELDS (MESSAGE-ID)]<0> ");
    literal(&mut out, header_section(&message.raw));
  }
  for (section, max) in peek_sections(items) {
    let bytes: Vec<u8> = if section.is_empty() {
      message.raw.clone()
    } else if let Some((_, bytes)) = message.parts.iter().find(|(path, _)| *path == section) {
      bytes.clone()
    } else if section == "1" && message.parts.is_empty() {
      body_section(&message.raw).to_vec()
    } else {
      out.extend_from_slice(format!(" BODY[{section}] NIL").as_bytes());
      continue;
    };
    let cut = &bytes[..bytes.len().min(max)];
    out.extend_from_slice(format!(" BODY[{section}]<0> ").as_bytes());
    literal(&mut out, cut);
  }
  out.extend_from_slice(b")\r\n");
  out
}

/// One `* n FETCH (UID u X-GM-LABELS (...))` response, each label a quoted string.
pub(super) fn labels_response<'a>(seq: usize, uid: u32, labels: impl Iterator<Item = &'a str>) -> String {
  let labels = labels
    .map(|label| format!("\"{}\"", label.replace('\\', "\\\\").replace('"', "\\\"")))
    .collect::<Vec<_>>()
    .join(" ");
  format!("* {seq} FETCH (UID {uid} X-GM-LABELS ({labels}))\r\n")
}

/// One `* STATUS` line with the counters this client asks for.
pub(super) fn status_line(mailbox: &FakeMailbox, condstore: bool) -> String {
  let unseen = mailbox
    .messages
    .iter()
    .filter(|message| !message.flags.iter().any(|flag| flag.eq_ignore_ascii_case("\\Seen")))
    .count();
  let modseq = if condstore {
    format!(" HIGHESTMODSEQ {}", mailbox.highestmodseq)
  } else {
    String::new()
  };
  format!(
    "* STATUS \"{}\" (MESSAGES {} UNSEEN {unseen} UIDNEXT {} UIDVALIDITY {}{modseq})\r\n",
    mailbox.name,
    mailbox.messages.len(),
    mailbox.uidnext,
    mailbox.uidvalidity
  )
}

/// The `* ... EXISTS` and code lines of a SELECT.
pub(super) fn select_lines(mailbox: &FakeMailbox, condstore: bool) -> String {
  let mut out = format!(
    "* FLAGS (\\Answered \\Flagged \\Deleted \\Seen \\Draft)\r\n* {} EXISTS\r\n* OK [UIDVALIDITY {}] UIDs valid\r\n* OK [UIDNEXT {}] Predicted next UID\r\n",
    mailbox.messages.len(),
    mailbox.uidvalidity,
    mailbox.uidnext
  );
  if condstore {
    out.push_str(&format!("* OK [HIGHESTMODSEQ {}] Highest\r\n", mailbox.highestmodseq));
  }
  out
}
