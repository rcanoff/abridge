//! The raw 256-bit database key, held in memory that is wiped on drop.

use std::fmt;

use zeroize::Zeroizing;

use crate::error::{StoreError, StoreResult};

/// Key length in bytes (SQLCipher raw key, no KDF).
pub const KEY_LEN: usize = 32;

/// A SQLCipher raw key. Its bytes are zeroed on drop and never printed.
#[derive(Clone)]
pub struct DatabaseKey(Zeroizing<[u8; KEY_LEN]>);

impl DatabaseKey {
  /// Takes ownership of 32 raw key bytes.
  #[must_use]
  pub fn from_bytes(bytes: [u8; KEY_LEN]) -> Self {
    Self(Zeroizing::new(bytes))
  }

  /// Parses 64 hexadecimal characters (either case). The error never echoes the input.
  pub fn from_hex(hex: &str) -> StoreResult<Self> {
    let digits = hex.as_bytes();
    if digits.len() != KEY_LEN * 2 {
      return Err(StoreError::InvalidKey);
    }
    let mut key = Zeroizing::new([0_u8; KEY_LEN]);
    let (pairs, _) = digits.as_chunks::<2>();
    for (byte, &[high, low]) in key.iter_mut().zip(pairs) {
      let (Some(high), Some(low)) = (nibble(high), nibble(low)) else {
        return Err(StoreError::InvalidKey);
      };
      *byte = (high << 4) | low;
    }
    Ok(Self(key))
  }

  /// Builds `PRAGMA key = "x'<hex>'";` in a buffer that is wiped when dropped.
  pub(crate) fn pragma_sql(&self) -> Zeroizing<String> {
    const PREFIX: &str = "PRAGMA key = \"x'";
    const SUFFIX: &str = "'\";";
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut sql = Zeroizing::new(String::with_capacity(PREFIX.len() + KEY_LEN * 2 + SUFFIX.len()));
    sql.push_str(PREFIX);
    for byte in self.0.iter() {
      sql.push(char::from(HEX[usize::from(byte >> 4)]));
      sql.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    sql.push_str(SUFFIX);
    sql
  }
}

impl fmt::Debug for DatabaseKey {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str("DatabaseKey(<redacted>)")
  }
}

const fn nibble(digit: u8) -> Option<u8> {
  match digit {
    b'0'..=b'9' => Some(digit - b'0'),
    b'a'..=b'f' => Some(digit - b'a' + 10),
    b'A'..=b'F' => Some(digit - b'A' + 10),
    _ => None,
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn parses_hex_and_builds_pragma() {
    let key = DatabaseKey::from_hex(&"0A".repeat(32)).unwrap();
    assert_eq!(
      key.pragma_sql().as_str(),
      format!("PRAGMA key = \"x'{}'\";", "0a".repeat(32))
    );
  }

  #[test]
  fn rejects_bad_hex() {
    assert!(matches!(DatabaseKey::from_hex("abc"), Err(StoreError::InvalidKey)));
    assert!(matches!(
      DatabaseKey::from_hex(&"zz".repeat(32)),
      Err(StoreError::InvalidKey)
    ));
  }

  #[test]
  fn debug_is_redacted() {
    let key = DatabaseKey::from_bytes([0x5c; KEY_LEN]);
    let shown = format!("{key:?}");
    assert_eq!(shown, "DatabaseKey(<redacted>)");
    assert!(!shown.contains("5c"));
  }
}
