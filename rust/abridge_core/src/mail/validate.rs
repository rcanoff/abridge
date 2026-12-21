//! Validation of the mail part of `ServerConfig`. Messages name the account by identifier and never quote a secret.

use std::collections::HashSet;
use std::path::Path;

use super::config::MailAccountConfig;
use crate::error::CoreError;

/// Length of an account identifier.
pub(crate) const IDENTIFIER_LEN: usize = 8;

/// Checks every account and the data directory.
pub(crate) fn validate_mail_config(accounts: &[MailAccountConfig], data_dir: &str) -> Result<(), CoreError> {
  if accounts.is_empty() {
    return Ok(());
  }
  if data_dir.trim().is_empty() || !Path::new(data_dir).is_absolute() {
    return Err(invalid("mail data directory must be an absolute path".into()));
  }
  let mut identifiers = HashSet::new();
  let mut addresses = HashSet::new();
  for account in accounts {
    validate_account(account)?;
    if !identifiers.insert(account.identifier.as_str()) {
      return Err(invalid(format!(
        "duplicate mail account identifier: {}",
        account.identifier
      )));
    }
    if !addresses.insert(account.address.trim().to_ascii_lowercase()) {
      return Err(invalid(format!(
        "duplicate mail account address: {}",
        account.address.trim()
      )));
    }
  }
  for account in accounts {
    for alias in &account.aliases {
      if !addresses.insert(alias.trim().to_ascii_lowercase()) {
        return Err(invalid(format!(
          "mail account {}: alias {} is already the address or an alias of a mail account",
          account.identifier,
          alias.trim()
        )));
      }
    }
  }
  Ok(())
}

/// Checks one account on its own (also used before verifying it).
pub(crate) fn validate_account(account: &MailAccountConfig) -> Result<(), CoreError> {
  let id = &account.identifier;
  if !is_account_identifier(id) {
    return Err(invalid(
      "mail account identifier must be 8 characters of a-z and 0-9".into(),
    ));
  }
  if !is_plausible_address(account.address.trim()) {
    return Err(invalid(format!(
      "mail account {id}: address is not a valid email address"
    )));
  }
  let mut own = HashSet::from([account.address.trim().to_ascii_lowercase()]);
  for alias in &account.aliases {
    let alias = alias.trim();
    if !is_plausible_address(alias) {
      return Err(invalid(format!(
        "mail account {id}: alias {alias:?} is not a valid email address"
      )));
    }
    if !own.insert(alias.to_ascii_lowercase()) {
      return Err(invalid(format!(
        "mail account {id}: alias {alias} is already the address or an alias of a mail account"
      )));
    }
  }
  for (field, host) in [("IMAP", &account.imap_host), ("SMTP", &account.smtp_host)] {
    if !is_plausible_host(host) {
      return Err(invalid(format!("mail account {id}: {field} host must not be blank")));
    }
  }
  if account.imap_port == 0 || account.smtp_port == 0 {
    return Err(invalid(format!("mail account {id}: ports must not be 0")));
  }
  if account.username.trim().is_empty() {
    return Err(invalid(format!("mail account {id}: username must not be blank")));
  }
  if account.password.expose().is_empty() {
    return Err(invalid(format!("mail account {id}: password must not be empty")));
  }
  let key = account.database_key.expose();
  if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
    return Err(invalid(format!(
      "mail account {id}: database key must be 64 hexadecimal characters"
    )));
  }
  Ok(())
}

pub(crate) fn is_account_identifier(value: &str) -> bool {
  value.len() == IDENTIFIER_LEN && value.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// Comparison key for an account address or alias in Settings, using the server's validation rules.
#[uniffi::export]
pub fn mail_address_key(address: String) -> Option<String> {
  let trimmed = address.trim();
  is_plausible_address(trimmed).then(|| trimmed.to_ascii_lowercase())
}

fn is_plausible_address(address: &str) -> bool {
  let Some((local, domain)) = address.rsplit_once('@') else {
    return false;
  };
  !local.is_empty()
    && address.len() <= 254
    && !address
      .chars()
      .any(|ch| ch.is_whitespace() || ch.is_control() || matches!(ch, '<' | '>' | ',' | ';'))
    && !local.contains('@')
    && domain.contains('.')
    && domain.split('.').all(|label| !label.is_empty())
}

fn is_plausible_host(host: &str) -> bool {
  !host.is_empty() && host.trim() == host && !host.chars().any(|ch| ch.is_whitespace() || ch.is_control())
}

fn invalid(message: String) -> CoreError {
  CoreError::InvalidConfig { message }
}

#[cfg(test)]
mod tests {
  use super::mail_address_key;

  #[test]
  fn settings_use_the_server_address_key() {
    assert_eq!(
      mail_address_key("  JPark+Tag@Example.COM\n".into()).as_deref(),
      Some("jpark+tag@example.com")
    );
    for invalid in ["team", "a@b..com", "a@@b.com", "<a@b.com>", "a@b.com;other"] {
      assert_eq!(mail_address_key(invalid.into()), None);
    }
    assert_eq!(mail_address_key(format!("{}@a.b", "é".repeat(126))), None);
  }
}
