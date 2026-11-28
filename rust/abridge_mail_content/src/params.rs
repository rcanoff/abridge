//! MIME parameter decoding for structures the network layer reports (`BODYSTRUCTURE`), where values may still be
//! RFC 2231 encoded (`filename*=utf-8''%E2%82%AC.pdf`, `name*0*=…`) or RFC 2047 encoded words (`=?utf-8?B?…?=`).

use mail_parser::{MessageParser, MimeHeaders};

/// Most bytes of synthesized header text; longer parameter lists are not decoded.
const MAX_PARAM_HEADER_BYTES: usize = 16 * 1024;

/// The decoded file name of a part from its raw `Content-Type` and `Content-Disposition` parameters (lower-case
/// names, values as the server sent them): disposition `filename` first, then the type's `name`, the way a full
/// parse of the part's headers reads them. `None` when neither is present or the parameters are too long.
pub fn decode_part_filename(
  content_type_params: &[(String, String)],
  disposition_params: &[(String, String)],
) -> Option<String> {
  let mut header = String::from("Content-Type: application/octet-stream");
  push_params(&mut header, content_type_params);
  header.push_str("\r\nContent-Disposition: attachment");
  push_params(&mut header, disposition_params);
  header.push_str("\r\n\r\n");
  if header.len() > MAX_PARAM_HEADER_BYTES {
    return None;
  }
  let message = MessageParser::default().parse_headers(header.as_bytes())?;
  let name = message.parts.first()?.attachment_name()?;
  let name = repair_mojibake(name.trim());
  (!name.is_empty()).then_some(name)
}

/// Undoes UTF-8 read as Latin-1 or Windows-1252 (`relatÃ³rio` → `relatório`): when every character maps back to one
/// byte and those bytes are valid UTF-8 with non-ASCII in them, the UTF-8 reading wins. A real Latin-1 name is
/// almost never valid UTF-8 this way, so it stays as it is.
pub(crate) fn repair_mojibake(name: &str) -> String {
  if name.is_ascii() {
    return name.to_owned();
  }
  let mut bytes = Vec::with_capacity(name.len());
  for character in name.chars() {
    match single_byte(character) {
      Some(byte) => bytes.push(byte),
      None => return name.to_owned(),
    }
  }
  match String::from_utf8(bytes) {
    Ok(text) if !text.is_ascii() => text,
    _ => name.to_owned(),
  }
}

/// The Latin-1 or Windows-1252 byte that decodes to `character`.
fn single_byte(character: char) -> Option<u8> {
  const CP1252: [(char, u8); 27] = [
    ('€', 0x80),
    ('‚', 0x82),
    ('ƒ', 0x83),
    ('„', 0x84),
    ('…', 0x85),
    ('†', 0x86),
    ('‡', 0x87),
    ('ˆ', 0x88),
    ('‰', 0x89),
    ('Š', 0x8A),
    ('‹', 0x8B),
    ('Œ', 0x8C),
    ('Ž', 0x8E),
    ('‘', 0x91),
    ('’', 0x92),
    ('“', 0x93),
    ('”', 0x94),
    ('•', 0x95),
    ('–', 0x96),
    ('—', 0x97),
    ('˜', 0x98),
    ('™', 0x99),
    ('š', 0x9A),
    ('›', 0x9B),
    ('œ', 0x9C),
    ('ž', 0x9E),
    ('Ÿ', 0x9F),
  ];
  u8::try_from(u32::from(character))
    .ok()
    .or_else(|| CP1252.iter().find(|(c, _)| *c == character).map(|(_, byte)| *byte))
}

fn push_params(header: &mut String, params: &[(String, String)]) {
  for (name, value) in params {
    let name_ok = !name.is_empty()
      && name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'*' | b'.'));
    if !name_ok || value.chars().any(char::is_control) {
      continue;
    }
    header.push_str(";\r\n ");
    header.push_str(name);
    header.push('=');
    if name.ends_with('*') && value.bytes().all(|b| b.is_ascii_graphic() && !b"\"\\;".contains(&b)) {
      header.push_str(value);
    } else {
      header.push('"');
      for ch in value.chars() {
        if ch == '"' || ch == '\\' {
          header.push('\\');
        }
        header.push(ch);
      }
      header.push('"');
    }
  }
}

#[cfg(test)]
mod tests {
  use super::decode_part_filename;

  fn params(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
      .iter()
      .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
      .collect()
  }

  #[test]
  fn decodes_rfc2231_and_rfc2047() {
    assert_eq!(
      decode_part_filename(&[], &params(&[("filename*", "utf-8''Relat%C3%B3rio.pdf")])).as_deref(),
      Some("Relatório.pdf")
    );
    assert_eq!(
      decode_part_filename(&params(&[("name", "=?utf-8?B?b3LDp2FtZW50by5wZGY=?=")]), &[]).as_deref(),
      Some("orçamento.pdf")
    );
    assert_eq!(
      decode_part_filename(&params(&[("name", "plain \"q\".txt")]), &[]).as_deref(),
      Some("plain \"q\".txt")
    );
    assert_eq!(decode_part_filename(&params(&[("charset", "utf-8")]), &[]), None);
  }

  #[test]
  fn tries_utf8_before_latin1() {
    let disposition = |value: &str| params(&[("filename", value)]);
    // Raw 8-bit UTF-8, and the same name after a server read those bytes as Latin-1.
    for value in ["relatório.pdf", "relatÃ³rio.pdf"] {
      assert_eq!(
        decode_part_filename(&[], &disposition(value)).as_deref(),
        Some("relatório.pdf"),
        "{value}"
      );
    }
    // A real Latin-1 encoded word, and UTF-8 bytes mislabelled as Latin-1.
    for value in [
      "=?iso-8859-1?Q?relat=F3rio.pdf?=",
      "=?iso-8859-1?Q?relat=C3=B3rio.pdf?=",
    ] {
      assert_eq!(
        decode_part_filename(&params(&[("name", value)]), &[]).as_deref(),
        Some("relatório.pdf"),
        "{value}"
      );
    }
    // RFC 2231 continuations, UTF-8 and mislabelled.
    let continued = params(&[("filename*0*", "utf-8''relat%C3%B3"), ("filename*1", "rio-11-11.pdf")]);
    assert_eq!(
      decode_part_filename(&[], &continued).as_deref(),
      Some("relatório-11-11.pdf")
    );
    let mislabelled = params(&[("filename*", "iso-8859-1''relat%C3%B3rio.pdf")]);
    assert_eq!(
      decode_part_filename(&[], &mislabelled).as_deref(),
      Some("relatório.pdf")
    );
    // Text that only looks like mojibake stays as it is.
    assert_eq!(super::repair_mojibake("Ã la carte.txt"), "Ã la carte.txt");
    assert_eq!(super::repair_mojibake("plain.txt"), "plain.txt");
  }
}
