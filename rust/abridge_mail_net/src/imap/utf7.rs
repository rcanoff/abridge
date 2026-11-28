//! Modified UTF-7 mailbox names (RFC 3501 §5.1.3).

use base64::Engine;
use base64::alphabet::IMAP_MUTF7;
use base64::engine::DecodePaddingMode;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};

const ENGINE: GeneralPurpose = GeneralPurpose::new(
  &IMAP_MUTF7,
  GeneralPurposeConfig::new()
    .with_encode_padding(false)
    .with_decode_padding_mode(DecodePaddingMode::RequireNone),
);

/// Encodes a UTF-8 mailbox name for the wire.
pub(crate) fn encode(name: &str) -> String {
  let mut out = String::with_capacity(name.len());
  let mut pending: Vec<u16> = Vec::new();
  for ch in name.chars() {
    if (' '..='~').contains(&ch) {
      flush(&mut pending, &mut out);
      if ch == '&' {
        out.push_str("&-");
      } else {
        out.push(ch);
      }
    } else {
      let mut units = [0u16; 2];
      pending.extend_from_slice(ch.encode_utf16(&mut units));
    }
  }
  flush(&mut pending, &mut out);
  out
}

fn flush(pending: &mut Vec<u16>, out: &mut String) {
  if pending.is_empty() {
    return;
  }
  let bytes: Vec<u8> = pending.iter().flat_map(|unit| unit.to_be_bytes()).collect();
  out.push('&');
  ENGINE.encode_string(&bytes, out);
  out.push('-');
  pending.clear();
}

/// Decodes a wire mailbox name; `None` when it is not valid modified UTF-7.
pub(crate) fn decode(wire: &str) -> Option<String> {
  let mut out = String::with_capacity(wire.len());
  let mut rest = wire;
  while let Some(start) = rest.find('&') {
    out.push_str(rest.get(..start)?);
    let after = rest.get(start + 1..)?;
    let end = after.find('-')?;
    let chunk = after.get(..end)?;
    if chunk.is_empty() {
      out.push('&');
    } else {
      let bytes = ENGINE.decode(chunk).ok()?;
      let (pairs, remainder) = bytes.as_chunks::<2>();
      if !remainder.is_empty() {
        return None;
      }
      let units: Vec<u16> = pairs.iter().map(|pair| u16::from_be_bytes(*pair)).collect();
      out.push_str(&String::from_utf16(&units).ok()?);
    }
    rest = after.get(end + 1..)?;
  }
  out.push_str(rest);
  Some(out)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn round_trips_non_ascii() {
    for name in [
      "INBOX",
      "Itens Enviados",
      "Lixo Eletrônico",
      "Rock & Roll",
      "日本語",
      "a😀b",
    ] {
      assert_eq!(decode(&encode(name)).as_deref(), Some(name), "{name}");
    }
  }

  #[test]
  fn matches_rfc_examples() {
    assert_eq!(encode("~peter/mail/台北/日本語"), "~peter/mail/&U,BTFw-/&ZeVnLIqe-");
    assert_eq!(decode("&Jjo-!").as_deref(), Some("☺!"));
    assert_eq!(encode("&"), "&-");
  }

  #[test]
  fn rejects_broken_input() {
    assert_eq!(decode("&Jjo"), None);
    assert_eq!(decode("&A-"), None);
  }
}
