//! Mail functions exported to Swift: account verification before saving, and removal of an account's cache.

use std::path::Path;

use abridge_mail_net::{Credentials, verify};
use abridge_mail_store::Store;

use super::account::database_path;
use super::config::MailAccountConfig;
use super::transport;
use super::validate::{is_account_identifier, validate_account};
use crate::error::CoreError;

/// Result of [`verify_mail_account`].
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MailAccountVerification {
  /// IMAP login and SMTP authentication both succeeded.
  pub ok: bool,
  /// Stable snake_case failure code (`auth_failed`, `tls_failed`, `network_unreachable`, `invalid_config`, …).
  pub code: Option<String>,
  /// What failed and what to change; never contains the password.
  pub message: Option<String>,
}

/// Logs in to IMAP and authenticates to SMTP with the account's settings, sending no mail. Blocks for up to the
/// connect and command timeouts; call it off the main thread.
#[uniffi::export]
pub fn verify_mail_account(account: MailAccountConfig) -> MailAccountVerification {
  if let Err(CoreError::InvalidConfig { message }) = validate_account(&account) {
    return failure("invalid_config", message);
  }
  let (imap, smtp) = transport::endpoints(
    &account.imap_host,
    account.imap_port,
    &account.smtp_host,
    account.smtp_port,
    account.smtp_security,
  );
  let credentials = Credentials::new(account.username.clone(), account.password.expose().to_owned());
  drop(account);
  let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
    Ok(runtime) => runtime,
    Err(error) => return failure("runtime_failed", error.to_string()),
  };
  match runtime.block_on(verify(&imap, &smtp, &credentials, transport::default_timeouts())) {
    Ok(_) => MailAccountVerification {
      ok: true,
      code: None,
      message: None,
    },
    Err(failed) => failure(failed.code(), failed.to_string()),
  }
}

/// Deletes an account's cache files (database, WAL, shared memory). Call it after the server has restarted
/// without the account. A missing file is not an error.
#[uniffi::export]
pub fn delete_mail_account_data(mail_data_dir: String, identifier: String) -> Result<(), CoreError> {
  if !is_account_identifier(&identifier) {
    return Err(CoreError::InvalidConfig {
      message: "mail account identifier must be 8 characters of a-z and 0-9".into(),
    });
  }
  let dir = Path::new(&mail_data_dir);
  if !dir.is_absolute() {
    return Err(CoreError::InvalidConfig {
      message: "mail data directory must be an absolute path".into(),
    });
  }
  Store::destroy(database_path(dir, &identifier)).map_err(|error| CoreError::StorageFailed {
    message: error.to_string(),
  })
}

fn failure(code: &str, message: String) -> MailAccountVerification {
  MailAccountVerification {
    ok: false,
    code: Some(code.to_owned()),
    message: Some(message),
  }
}
