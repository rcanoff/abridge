//! Agent-facing identifiers: `<account>.m<n>`, `<account>.t<n>`, `<account>.f<n>`, where `n` is a store row id.

use std::fmt;

/// Length of an account identifier.
pub const ACCOUNT_IDENTIFIER_LEN: usize = 8;

/// What an identifier names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IdentifierKind {
  /// `m`: a message.
  Message,
  /// `t`: a thread.
  Thread,
  /// `f`: an attachment.
  Attachment,
}

impl IdentifierKind {
  const fn letter(self) -> char {
    match self {
      Self::Message => 'm',
      Self::Thread => 't',
      Self::Attachment => 'f',
    }
  }

  const fn from_letter(letter: u8) -> Option<Self> {
    match letter {
      b'm' => Some(Self::Message),
      b't' => Some(Self::Thread),
      b'f' => Some(Self::Attachment),
      _ => None,
    }
  }
}

/// A parsed identifier.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Identifier {
  /// Account identifier (8 chars `[a-z0-9]`).
  pub account: String,
  /// Kind.
  pub kind: IdentifierKind,
  /// Store row id (positive).
  pub row_id: i64,
}

impl Identifier {
  /// Builds an identifier; `None` when the account identifier or row id is invalid.
  #[must_use]
  pub fn new(account: &str, kind: IdentifierKind, row_id: i64) -> Option<Self> {
    (is_account_identifier(account) && row_id > 0).then(|| Self {
      account: account.to_owned(),
      kind,
      row_id,
    })
  }

  /// Parses `<account>.<letter><n>`; `None` for anything else.
  #[must_use]
  pub fn parse(text: &str) -> Option<Self> {
    let (account, rest) = text.split_once('.')?;
    if !is_account_identifier(account) {
      return None;
    }
    let (&letter, digits) = rest.as_bytes().split_first()?;
    let kind = IdentifierKind::from_letter(letter)?;
    if digits.is_empty() || digits.first() == Some(&b'0') || !digits.iter().all(u8::is_ascii_digit) {
      return None;
    }
    let row_id = std::str::from_utf8(digits).ok()?.parse::<i64>().ok()?;
    Some(Self {
      account: account.to_owned(),
      kind,
      row_id,
    })
  }
}

impl fmt::Display for Identifier {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{}.{}{}", self.account, self.kind.letter(), self.row_id)
  }
}

/// Whether `text` is 8 chars of `[a-z0-9]`.
#[must_use]
pub fn is_account_identifier(text: &str) -> bool {
  text.len() == ACCOUNT_IDENTIFIER_LEN
    && text
      .bytes()
      .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn round_trips() {
    let id = Identifier::new("ab12cd34", IdentifierKind::Message, 42).unwrap();
    assert_eq!(id.to_string(), "ab12cd34.m42");
    assert_eq!(Identifier::parse("ab12cd34.m42"), Some(id));
    assert_eq!(Identifier::parse("ab12cd34.t7").unwrap().kind, IdentifierKind::Thread);
    assert_eq!(
      Identifier::parse("ab12cd34.f1").unwrap().kind,
      IdentifierKind::Attachment
    );
  }

  #[test]
  fn rejects_malformed() {
    for text in [
      "ab12cd3.m1",
      "AB12CD34.m1",
      "ab12cd34.x1",
      "ab12cd34.m",
      "ab12cd34.m0",
      "ab12cd34.m01",
      "ab12cd34m1",
    ] {
      assert_eq!(Identifier::parse(text), None, "{text}");
    }
    assert_eq!(Identifier::new("ab12cd34", IdentifierKind::Message, 0), None);
  }
}
