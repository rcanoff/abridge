//! Typed errors with stable snake_case codes.
//!
//! Messages never carry credentials: authentication failures do not echo the server's text, and
//! server text elsewhere is truncated and stripped of control characters before it is kept.

use std::time::Duration;

/// Longest server text kept in an error message.
const MAX_SERVER_TEXT: usize = 200;

/// Result alias for this crate.
pub type Result<T, E = MailNetError> = std::result::Result<T, E>;

/// Every failure of an IMAP or SMTP step.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum MailNetError {
  /// The host name did not resolve or the TCP connection failed.
  #[error("could not reach {host}:{port} ({reason}); check the host name, the port, and the network")]
  NetworkUnreachable {
    /// Server host name.
    host: String,
    /// Server port.
    port: u16,
    /// Operating system reason.
    reason: String,
  },
  /// The TCP connection, TLS handshake, or greeting did not finish in time.
  #[error("connecting to {host}:{port} timed out after {seconds}s; check the host name, the port, and the network")]
  ConnectTimeout {
    /// Server host name.
    host: String,
    /// Server port.
    port: u16,
    /// Timeout that elapsed.
    seconds: u64,
  },
  /// The TLS handshake or certificate validation failed.
  #[error("TLS with {host} failed: {reason}; the connection was closed before any credentials were sent")]
  TlsFailed {
    /// Server host name.
    host: String,
    /// rustls reason (certificate, protocol version, ...).
    reason: String,
  },
  /// The SMTP server does not offer STARTTLS on a port configured to require it.
  #[error(
    "the SMTP server does not offer STARTTLS; use implicit TLS (usually port 465) instead; no credentials were sent"
  )]
  StartTlsUnavailable,
  /// The server rejected the username or password.
  #[error(
    "the server rejected the username or password; for iCloud use an app-specific password and the full address as username"
  )]
  AuthFailed,
  /// The server offers no authentication mechanism this client supports over TLS.
  #[error("the server offers no supported authentication mechanism ({reason}); no credentials were sent")]
  AuthUnsupported {
    /// What was missing.
    reason: String,
  },
  /// A command did not complete in time; the connection was closed.
  #[error("{command} timed out after {seconds}s; the connection was closed, reconnect and retry")]
  CommandTimeout {
    /// Command name (`FETCH`, `DATA`, ...).
    command: &'static str,
    /// Timeout that elapsed.
    seconds: u64,
  },
  /// The connection was closed by the server or after an earlier failure.
  #[error("the connection is closed; reconnect and retry")]
  ConnectionClosed,
  /// The server sent something that violates the protocol or a size/nesting bound.
  #[error("protocol error: {reason}; the connection was closed")]
  ProtocolError {
    /// What was wrong.
    reason: String,
  },
  /// The mailbox does not exist on the server.
  #[error("mailbox {mailbox:?} does not exist on the server; list mailboxes and pass an existing path or role")]
  MailboxNotFound {
    /// Mailbox path as given.
    mailbox: String,
  },
  /// No message with this UID exists in the selected mailbox.
  #[error("no message with uid {uid} in the selected mailbox; it may have been moved or deleted")]
  MessageNotFound {
    /// Requested UID.
    uid: u32,
  },
  /// The message or part exceeds the allowed size.
  #[error("{what} is too large{}; nothing was changed or sent", limit_note(*.limit))]
  MessageTooLarge {
    /// What was too large (`message`, `part 1.2`, ...).
    what: String,
    /// Byte limit that applied, when known.
    limit: Option<u64>,
  },
  /// The SMTP server refused the envelope sender.
  #[error("the SMTP server refused the sender address ({reason}); nothing was sent")]
  SenderRejected {
    /// Server reply.
    reason: String,
  },
  /// The SMTP server refused one or more recipients; the transaction was aborted.
  #[error("the SMTP server refused {recipients:?} ({reason}); nothing was sent")]
  RecipientRejected {
    /// Refused recipient addresses.
    recipients: Vec<String>,
    /// Server reply for the first refusal.
    reason: String,
  },
  /// The SMTP server refused the message content.
  #[error("the SMTP server refused the message ({code} {reason}); nothing was sent")]
  MessageRejected {
    /// SMTP reply code.
    code: u16,
    /// Server reply.
    reason: String,
  },
  /// The SMTP server did not confirm the message after it was transmitted.
  #[error(
    "the SMTP server did not confirm the message ({reason}); it may or may not have been sent, check Sent before retrying"
  )]
  SendUnconfirmed {
    /// What happened.
    reason: String,
  },
  /// The server refused an IMAP or SMTP command.
  #[error("the server refused {command}: {reason}; nothing was changed")]
  CommandRejected {
    /// Command name.
    command: &'static str,
    /// Server text.
    reason: String,
  },
  /// The server lacks an extension the call needs.
  #[error("the server does not support {capability}; nothing was changed")]
  Unsupported {
    /// Missing capability.
    capability: &'static str,
  },
  /// A caller-supplied value cannot be sent safely.
  #[error("invalid {field}: {reason}; nothing was sent")]
  InvalidInput {
    /// Offending field.
    field: &'static str,
    /// Why it was refused.
    reason: String,
  },
  /// The server refused because of a rate or connection limit (`[LIMIT]`, `[UNAVAILABLE]`, `[INUSE]`, "too
  /// many connections"). Back off and retry later with fewer connections; nothing was changed.
  #[error("the server is limiting this account ({reason}); nothing was changed, retry later")]
  Throttled {
    /// Server text.
    reason: String,
  },
}

impl MailNetError {
  /// Stable snake_case code for agents, audit entries, and status rows.
  #[must_use]
  pub const fn code(&self) -> &'static str {
    match self {
      Self::NetworkUnreachable { .. } => "network_unreachable",
      Self::ConnectTimeout { .. } => "connect_timeout",
      Self::TlsFailed { .. } => "tls_failed",
      Self::StartTlsUnavailable => "starttls_unavailable",
      Self::AuthFailed => "auth_failed",
      Self::AuthUnsupported { .. } => "auth_unsupported",
      Self::CommandTimeout { .. } => "command_timeout",
      Self::ConnectionClosed => "connection_closed",
      Self::ProtocolError { .. } => "protocol_error",
      Self::MailboxNotFound { .. } => "mailbox_not_found",
      Self::MessageNotFound { .. } => "message_not_found",
      Self::MessageTooLarge { .. } => "message_too_large",
      Self::SenderRejected { .. } => "sender_rejected",
      Self::RecipientRejected { .. } => "recipient_rejected",
      Self::MessageRejected { .. } => "message_rejected",
      Self::SendUnconfirmed { .. } => "send_unconfirmed",
      Self::CommandRejected { .. } => "command_rejected",
      Self::Unsupported { .. } => "unsupported",
      Self::InvalidInput { .. } => "invalid_input",
      Self::Throttled { .. } => "throttled",
    }
  }

  /// Whether reconnecting and retrying later may succeed (network trouble, timeouts, closed
  /// connections). Authentication, TLS, and input errors are not retryable without a change.
  #[must_use]
  pub const fn is_retryable(&self) -> bool {
    matches!(
      self,
      Self::NetworkUnreachable { .. }
        | Self::ConnectTimeout { .. }
        | Self::CommandTimeout { .. }
        | Self::ConnectionClosed
        | Self::ProtocolError { .. }
        | Self::Throttled { .. }
    )
  }

  pub(crate) fn command_timeout(command: &'static str, timeout: Duration) -> Self {
    Self::CommandTimeout {
      command,
      seconds: timeout.as_secs(),
    }
  }

  pub(crate) fn protocol(reason: impl Into<String>) -> Self {
    Self::ProtocolError { reason: reason.into() }
  }

  pub(crate) fn rejected(command: &'static str, text: &str) -> Self {
    if is_throttle(text) {
      return Self::Throttled {
        reason: server_text(text),
      };
    }
    Self::CommandRejected {
      command,
      reason: server_text(text),
    }
  }

  pub(crate) fn invalid(field: &'static str, reason: impl Into<String>) -> Self {
    Self::InvalidInput {
      field,
      reason: reason.into(),
    }
  }
}

/// Whether a refusal's text (response code or wording) says the server is rate- or connection-limiting.
pub(crate) fn is_throttle(text: &str) -> bool {
  let upper = text.trim_start().to_ascii_uppercase();
  let code = upper
    .strip_prefix('[')
    .and_then(|inner| inner.split([']', ' ']).next())
    .unwrap_or_default();
  matches!(code, "LIMIT" | "UNAVAILABLE" | "INUSE" | "THROTTLED" | "OVERQUOTA")
    || upper.contains("TOO MANY")
    || upper.contains("RATE LIMIT")
    || upper.contains("THROTTL")
    || upper.contains("BANDWIDTH")
    || upper.contains("SIMULTANEOUS CONNECTIONS")
}

/// Server text made safe to keep: control characters removed, bounded length.
pub(crate) fn server_text(text: &str) -> String {
  let mut out = String::with_capacity(text.len().min(MAX_SERVER_TEXT));
  for ch in text.trim().chars().filter(|ch| !ch.is_control()) {
    if out.len() + ch.len_utf8() > MAX_SERVER_TEXT {
      out.push('…');
      break;
    }
    out.push(ch);
  }
  if out.is_empty() {
    out.push_str("no reason given");
  }
  out
}

fn limit_note(limit: Option<u64>) -> String {
  limit.map(|limit| format!(" (limit {limit} bytes)")).unwrap_or_default()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn server_text_is_bounded_and_clean() {
    let long = "x".repeat(500);
    assert!(server_text(&long).chars().count() <= MAX_SERVER_TEXT + 1);
    assert_eq!(server_text("bad\r\n\u{7}thing"), "badthing");
    assert_eq!(server_text("  "), "no reason given");
  }

  #[test]
  fn codes_are_snake_case() {
    assert_eq!(MailNetError::AuthFailed.code(), "auth_failed");
    assert_eq!(
      MailNetError::MailboxNotFound { mailbox: "X".into() }.code(),
      "mailbox_not_found"
    );
    assert!(MailNetError::ConnectionClosed.is_retryable());
    assert!(!MailNetError::AuthFailed.is_retryable());
  }
}
