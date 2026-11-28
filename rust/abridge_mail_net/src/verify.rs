//! Account verification: IMAP login and SMTP authentication, no mail sent.

use crate::config::{ImapEndpoint, SmtpEndpoint, Timeouts};
use crate::error::MailNetError;
use crate::imap::ImapSession;
use crate::secret::Credentials;
use crate::smtp;

/// Which server a verification step talked to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MailService {
  /// Incoming (IMAP).
  Imap,
  /// Outgoing (SMTP).
  Smtp,
}

impl MailService {
  /// `imap` or `smtp`.
  #[must_use]
  pub const fn as_str(self) -> &'static str {
    match self {
      Self::Imap => "imap",
      Self::Smtp => "smtp",
    }
  }
}

/// Verification failed at one server.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{} server: {error}", if *.service == MailService::Imap { "incoming (IMAP)" } else { "outgoing (SMTP)" })]
pub struct VerifyFailure {
  /// The server that failed.
  pub service: MailService,
  /// What went wrong.
  pub error: MailNetError,
}

impl VerifyFailure {
  /// The underlying error's stable code.
  #[must_use]
  pub const fn code(&self) -> &'static str {
    self.error.code()
  }
}

/// What verification learned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verified {
  /// IMAP capabilities after login.
  pub imap_capabilities: Vec<String>,
  /// Whether QRESYNC was enabled (fast incremental sync).
  pub qresync: bool,
  /// Whether the server supports IDLE (push).
  pub idle: bool,
  /// SMTP `SIZE` limit, when advertised.
  pub smtp_max_message_size: Option<u64>,
}

/// Logs in to IMAP and authenticates to SMTP with the same credentials, sending no mail.
///
/// # Errors
/// The first failing server and its error.
pub async fn verify(
  imap: &ImapEndpoint,
  smtp_endpoint: &SmtpEndpoint,
  credentials: &Credentials,
  timeouts: Timeouts,
) -> Result<Verified, VerifyFailure> {
  let imap_failure = |error| VerifyFailure {
    service: MailService::Imap,
    error,
  };
  let session = ImapSession::connect(imap, credentials, timeouts)
    .await
    .map_err(imap_failure)?;
  let imap_capabilities = session.capabilities().iter().map(str::to_owned).collect();
  let qresync = session.qresync_enabled();
  let idle = session.capabilities().idle();
  session.logout().await.map_err(imap_failure)?;
  let info = smtp::verify_smtp(smtp_endpoint, credentials, timeouts)
    .await
    .map_err(|error| VerifyFailure {
      service: MailService::Smtp,
      error,
    })?;
  Ok(Verified {
    imap_capabilities,
    qresync,
    idle,
    smtp_max_message_size: info.max_message_size,
  })
}
