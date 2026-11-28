//! Credentials held in zeroizing memory with redacting `Debug`.

use std::fmt;

use zeroize::Zeroizing;

/// A password or token. The bytes are wiped when dropped; `Debug` never shows them and there is
/// no `Display`.
#[derive(Clone)]
pub struct Secret(Zeroizing<String>);

impl Secret {
  /// Wraps `value`, taking ownership so no unwiped copy stays with the caller.
  #[must_use]
  pub fn new(value: String) -> Self {
    Self(Zeroizing::new(value))
  }

  /// The secret text, for building wire commands in zeroizing buffers only.
  pub(crate) fn expose(&self) -> &str {
    self.0.as_str()
  }

  /// Whether the secret is empty.
  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.0.is_empty()
  }
}

impl From<String> for Secret {
  fn from(value: String) -> Self {
    Self::new(value)
  }
}

impl fmt::Debug for Secret {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str("Secret(<redacted>)")
  }
}

/// Username and password for one account (IMAP and SMTP share them unless the caller passes
/// different ones).
#[derive(Clone)]
pub struct Credentials {
  /// Login name; for iCloud the full address.
  pub username: String,
  /// Password; for iCloud an app-specific password.
  pub password: Secret,
}

impl Credentials {
  /// Builds credentials, wrapping the password at once.
  #[must_use]
  pub fn new(username: impl Into<String>, password: String) -> Self {
    Self {
      username: username.into(),
      password: Secret::new(password),
    }
  }
}

impl fmt::Debug for Credentials {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("Credentials")
      .field("username", &self.username)
      .field("password", &self.password)
      .finish()
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn debug_redacts_password() {
    let credentials = Credentials::new("jpark@example.com", "hunter2-app-pass".to_owned());
    let shown = format!("{credentials:?}");
    assert!(shown.contains("jpark@example.com"));
    assert!(!shown.contains("hunter2"));
    assert!(shown.contains("<redacted>"));
  }
}
