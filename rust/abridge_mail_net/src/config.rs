//! Endpoints and timeouts.

use std::time::Duration;

/// IMAP server reached over implicit TLS (port 993 by convention).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImapEndpoint {
  /// Host name, validated against the certificate.
  pub host: String,
  /// TCP port.
  pub port: u16,
}

impl ImapEndpoint {
  /// Builds an endpoint.
  #[must_use]
  pub fn new(host: impl Into<String>, port: u16) -> Self {
    Self {
      host: host.into(),
      port,
    }
  }

  /// iCloud Mail: `imap.mail.me.com:993`.
  #[must_use]
  pub fn icloud() -> Self {
    Self::new("imap.mail.me.com", 993)
  }
}

/// How the SMTP connection is secured. There is no plaintext option.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmtpSecurity {
  /// Plain TCP, then `STARTTLS`, which is required (port 587). Refused when not offered.
  StartTls,
  /// TLS from the first byte (port 465).
  ImplicitTls,
}

/// SMTP submission server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmtpEndpoint {
  /// Host name, validated against the certificate.
  pub host: String,
  /// TCP port.
  pub port: u16,
  /// Transport security.
  pub security: SmtpSecurity,
}

impl SmtpEndpoint {
  /// Builds an endpoint.
  #[must_use]
  pub fn new(host: impl Into<String>, port: u16, security: SmtpSecurity) -> Self {
    Self {
      host: host.into(),
      port,
      security,
    }
  }

  /// iCloud Mail: `smtp.mail.me.com:587` with STARTTLS.
  #[must_use]
  pub fn icloud() -> Self {
    Self::new("smtp.mail.me.com", 587, SmtpSecurity::StartTls)
  }
}

/// Timeouts for every network step. A step that times out closes the connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeouts {
  /// DNS + TCP connect + TLS handshake + greeting (+ STARTTLS for SMTP).
  pub connect: Duration,
  /// One ordinary command, from writing it to its completion.
  pub command: Duration,
  /// One command that transfers message data (`fetch_full`, `fetch_part`, `fetch_metadata`,
  /// `append`, SMTP `DATA`).
  pub transfer: Duration,
  /// Longest single `IDLE`; it is re-issued after this. Servers drop IDLE after 30 minutes and
  /// iCloud earlier, so keep it well below that.
  pub idle_refresh: Duration,
  /// Poll interval (`NOOP`) for `idle` when the server lacks `IDLE`.
  pub poll_interval: Duration,
}

impl Default for Timeouts {
  fn default() -> Self {
    Self {
      connect: Duration::from_secs(20),
      command: Duration::from_secs(60),
      transfer: Duration::from_secs(300),
      idle_refresh: Duration::from_secs(9 * 60),
      poll_interval: Duration::from_secs(120),
    }
  }
}
