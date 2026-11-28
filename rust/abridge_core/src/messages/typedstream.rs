//! Text of `message.attributedBody`: an `NSAttributedString` archived with `NSArchiver` (typedstream). Messages keeps
//! the text only there for many messages (`message.text` is empty). The string is the first `NSString` in the
//! archive: the class name, then the `+` (C string) type tag `0x01 0x2B`, a typedstream length, and UTF-8 bytes.
//! Anything else in the archive (attributes, mentions, attachment markers) is not read.

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum DecodeError {
  Empty,
  NotTypedstream,
  NoString,
  Truncated,
  BadLength,
  InvalidUtf8,
}

const LITTLE_ENDIAN: &[u8] = b"\x04\x0bstreamtyped";
const BIG_ENDIAN: &[u8] = b"\x04\x0btypedstream";
const STRING_TAG: [u8; 2] = [0x01, 0x2B];
const CLASS_NAMES: [&[u8]; 2] = [b"NSMutableString", b"NSString"];

/// The archived string, or why there is none. Never panics on short or malformed blobs.
pub(crate) fn attributed_body_text(blob: &[u8]) -> Result<String, DecodeError> {
  if blob.is_empty() {
    return Err(DecodeError::Empty);
  }
  let little_endian = if blob.starts_with(LITTLE_ENDIAN) {
    true
  } else if blob.starts_with(BIG_ENDIAN) {
    false
  } else {
    return Err(DecodeError::NotTypedstream);
  };
  let body = &blob[LITTLE_ENDIAN.len()..];
  let after_class = CLASS_NAMES
    .iter()
    .filter_map(|name| find(body, name).map(|at| at + name.len()))
    .min()
    .unwrap_or(0);
  let tag = find(&body[after_class..], &STRING_TAG).ok_or(DecodeError::NoString)?;
  let mut at = after_class + tag + STRING_TAG.len();
  let head = *body.get(at).ok_or(DecodeError::Truncated)?;
  at += 1;
  let length = match head {
    0x81 => read_uint(body, &mut at, 2, little_endian)?,
    0x82 => read_uint(body, &mut at, 4, little_endian)?,
    0x00..=0x7F => usize::from(head),
    _ => return Err(DecodeError::BadLength),
  };
  let end = at.checked_add(length).ok_or(DecodeError::BadLength)?;
  let bytes = body.get(at..end).ok_or(DecodeError::Truncated)?;
  String::from_utf8(bytes.to_vec()).map_err(|_| DecodeError::InvalidUtf8)
}

fn read_uint(body: &[u8], at: &mut usize, width: usize, little_endian: bool) -> Result<usize, DecodeError> {
  let end = at.checked_add(width).ok_or(DecodeError::Truncated)?;
  let bytes = body.get(*at..end).ok_or(DecodeError::Truncated)?;
  *at = end;
  let mut value: usize = 0;
  for index in 0..width {
    let byte = if little_endian {
      bytes[width - 1 - index]
    } else {
      bytes[index]
    };
    value = (value << 8) | usize::from(byte);
  }
  Ok(value)
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
  if needle.is_empty() || needle.len() > haystack.len() {
    return None;
  }
  haystack.windows(needle.len()).position(|window| window == needle)
}

/// A typedstream blob holding `text`, shaped like the archives Messages writes. Test fixtures only.
#[cfg(test)]
pub(crate) fn encode_for_tests(text: &str) -> Vec<u8> {
  let mut blob = LITTLE_ENDIAN.to_vec();
  blob.extend_from_slice(&[0x81, 0xE8, 0x03, 0x84, 0x01, 0x40, 0x84, 0x84, 0x84, 0x12]);
  blob.extend_from_slice(b"NSAttributedString\0");
  blob.extend_from_slice(&[0x84, 0x84, 0x08]);
  blob.extend_from_slice(b"NSObject\0");
  blob.extend_from_slice(&[0x85, 0x92, 0x84, 0x84, 0x84, 0x08]);
  blob.extend_from_slice(b"NSString");
  blob.extend_from_slice(&[0x01, 0x94, 0x84, 0x01, 0x2B]);
  let bytes = text.as_bytes();
  match u16::try_from(bytes.len()) {
    Ok(length) if length < 0x80 => blob.push(length as u8),
    Ok(length) => {
      blob.push(0x81);
      blob.extend_from_slice(&length.to_le_bytes());
    }
    Err(_) => {
      blob.push(0x82);
      blob.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    }
  }
  blob.extend_from_slice(bytes);
  blob.extend_from_slice(&[0x86, 0x84, 0x02, 0x69, 0x49, 0x01, 0x05, 0x92, 0x84, 0x84, 0x84, 0x0C]);
  blob.extend_from_slice(b"NSDictionary\0");
  blob
}

#[cfg(test)]
mod tests {
  use super::{DecodeError, attributed_body_text, encode_for_tests};

  #[test]
  fn decodes_short_and_long_strings() {
    assert_eq!(
      attributed_body_text(&encode_for_tests("See you at 6")).as_deref(),
      Ok("See you at 6")
    );
    let long = "ação ".repeat(100);
    assert_eq!(attributed_body_text(&encode_for_tests(&long)), Ok(long));
    assert_eq!(attributed_body_text(&encode_for_tests("")).as_deref(), Ok(""));
  }

  #[test]
  fn rejects_garbage_without_panicking() {
    assert_eq!(attributed_body_text(b""), Err(DecodeError::Empty));
    assert_eq!(attributed_body_text(b"hello"), Err(DecodeError::NotTypedstream));
    assert_eq!(attributed_body_text(b"\x04\x0bstreamtyped"), Err(DecodeError::NoString));
    assert_eq!(
      attributed_body_text(b"\x04\x0bstreamtypedNSString\x01\x2B"),
      Err(DecodeError::Truncated)
    );
    assert_eq!(
      attributed_body_text(b"\x04\x0bstreamtypedNSString\x01\x2B\x81\x01"),
      Err(DecodeError::Truncated)
    );
    assert_eq!(
      attributed_body_text(b"\x04\x0bstreamtypedNSString\x01\x2B\x90abc"),
      Err(DecodeError::BadLength)
    );
    assert_eq!(
      attributed_body_text(b"\x04\x0bstreamtypedNSString\x01\x2B\x02\xff\xfe"),
      Err(DecodeError::InvalidUtf8)
    );
    assert_eq!(
      attributed_body_text(b"\x04\x0bstreamtypedNSString\x01\x2B\x82\xff\xff\xff\xffab"),
      Err(DecodeError::Truncated)
    );
    let full = encode_for_tests("Lunch tomorrow?");
    for cut in 0..full.len() {
      let _ = attributed_body_text(&full[..cut]);
    }
  }

  #[test]
  fn reads_big_endian_archives() {
    assert_eq!(
      attributed_body_text(b"\x04\x0btypedstreamNSString\x01\x94\x84\x01\x2B\x81\x00\x02hi").as_deref(),
      Ok("hi")
    );
  }
}
