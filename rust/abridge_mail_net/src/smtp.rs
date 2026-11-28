//! SMTP submission over `mail-send`'s client: implicit TLS or required STARTTLS (never plaintext
//! authentication), `AUTH PLAIN`/`AUTH LOGIN` built in zeroizing buffers, per-recipient refusal
//! reporting, and a size check against the server's `SIZE` before any data is sent.

use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use mail_send::SmtpClient;
use smtp_proto::{
  AUTH_LOGIN, AUTH_PLAIN, EXT_8BIT_MIME, EXT_SIZE, EXT_SMTP_UTF8, EXT_START_TLS, EhloResponse, Response,
};
use tokio::io::{AsyncRead, AsyncWrite};
use zeroize::Zeroizing;

use crate::config::{SmtpEndpoint, SmtpSecurity, Timeouts};
use crate::error::{MailNetError, Result, server_text};
use crate::secret::Credentials;
use crate::transport::{self, RustlsUpgrade, Upgrade};

/// EHLO name. A literal address instead of the machine's host name, so submissions do not
/// reveal it in `Received` headers.
const HELO_NAME: &str = "[127.0.0.1]";

/// What the server answered for an accepted message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendReceipt {
  /// Recipients the server accepted (all of them; a refusal aborts the send).
  pub accepted: Vec<String>,
  /// The server's final reply, often carrying a queue id (`2.0.0 Ok: queued as 4F2A1`).
  pub response: String,
}

/// What SMTP verification learned.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SmtpInfo {
  /// Largest message the server accepts (`SIZE`), when advertised.
  pub max_message_size: Option<u64>,
}

/// Sends `message` (complete RFC 5322 bytes, CRLF line endings) from `envelope_from` to
/// `recipients`. Any refused recipient aborts the transaction before `DATA`, so nothing is sent.
///
/// # Errors
/// Transport and auth errors as for IMAP, `starttls_unavailable`, `invalid_input`,
/// `message_too_large`, `sender_rejected`, `recipient_rejected`, `message_rejected`,
/// `send_unconfirmed` (the message may have been accepted), `command_timeout`.
pub async fn send(
  endpoint: &SmtpEndpoint,
  credentials: &Credentials,
  timeouts: Timeouts,
  envelope_from: &str,
  recipients: &[String],
  message: &[u8],
) -> Result<SendReceipt> {
  validate_envelope(envelope_from, recipients)?;
  let stream = transport::connect_tcp(&endpoint.host, endpoint.port, timeouts.connect).await?;
  let upgrade = RustlsUpgrade {
    port: endpoint.port,
    timeout: timeouts.connect,
  };
  send_over(
    stream,
    &upgrade,
    endpoint,
    credentials,
    timeouts,
    envelope_from,
    recipients,
    message,
  )
  .await
}

/// Connects, secures, and authenticates without sending mail.
///
/// # Errors
/// As `send`, without the transaction errors.
pub async fn verify_smtp(endpoint: &SmtpEndpoint, credentials: &Credentials, timeouts: Timeouts) -> Result<SmtpInfo> {
  let stream = transport::connect_tcp(&endpoint.host, endpoint.port, timeouts.connect).await?;
  let upgrade = RustlsUpgrade {
    port: endpoint.port,
    timeout: timeouts.connect,
  };
  verify_over(stream, &upgrade, endpoint, credentials, timeouts).await
}

pub(crate) async fn verify_over<S, U>(
  stream: S,
  upgrade: &U,
  endpoint: &SmtpEndpoint,
  credentials: &Credentials,
  timeouts: Timeouts,
) -> Result<SmtpInfo>
where
  S: AsyncRead + AsyncWrite + Unpin + Send,
  U: Upgrade<S>,
{
  let (client, ehlo) = open(stream, upgrade, endpoint, credentials, timeouts).await?;
  quit(client).await;
  let max_message_size = (ehlo.has_capability(EXT_SIZE) && ehlo.size > 0).then_some(ehlo.size as u64);
  Ok(SmtpInfo { max_message_size })
}

#[expect(clippy::too_many_arguments, reason = "mirrors `send` plus the transport seam")]
pub(crate) async fn send_over<S, U>(
  stream: S,
  upgrade: &U,
  endpoint: &SmtpEndpoint,
  credentials: &Credentials,
  timeouts: Timeouts,
  envelope_from: &str,
  recipients: &[String],
  message: &[u8],
) -> Result<SendReceipt>
where
  S: AsyncRead + AsyncWrite + Unpin + Send,
  U: Upgrade<S>,
{
  validate_envelope(envelope_from, recipients)?;
  let (mut client, ehlo) = open(stream, upgrade, endpoint, credentials, timeouts).await?;
  let result = transact(&mut client, &ehlo, timeouts, envelope_from, recipients, message).await;
  quit(client).await;
  result
}

/// Greeting, EHLO, TLS (implicit or STARTTLS), EHLO again, AUTH.
async fn open<S, U>(
  stream: S,
  upgrade: &U,
  endpoint: &SmtpEndpoint,
  credentials: &Credentials,
  timeouts: Timeouts,
) -> Result<(SmtpClient<U::Output>, EhloResponse<String>)>
where
  S: AsyncRead + AsyncWrite + Unpin + Send,
  U: Upgrade<S>,
{
  let host = endpoint.host.as_str();
  let secured = async {
    let secure_stream = match endpoint.security {
      SmtpSecurity::ImplicitTls => {
        let tls = upgrade.upgrade(stream, host).await?;
        let mut client = SmtpClient {
          stream: tls,
          timeout: timeouts.command,
        };
        greeting(&mut client).await?;
        client
      }
      SmtpSecurity::StartTls => {
        let mut plain = SmtpClient {
          stream,
          timeout: timeouts.command,
        };
        greeting(&mut plain).await?;
        let ehlo = plain
          .ehlo(HELO_NAME)
          .await
          .map_err(|err| map_error(err, "EHLO", timeouts.command))?;
        if !ehlo.has_capability(EXT_START_TLS) {
          return Err(MailNetError::StartTlsUnavailable);
        }
        let reply = plain
          .cmd(b"STARTTLS\r\n")
          .await
          .map_err(|err| map_error(err, "STARTTLS", timeouts.command))?;
        if reply.code != 220 {
          return Err(MailNetError::rejected("STARTTLS", &reply.message));
        }
        let tls = upgrade.upgrade(plain.stream, host).await?;
        SmtpClient {
          stream: tls,
          timeout: timeouts.command,
        }
      }
    };
    Ok::<_, MailNetError>(secure_stream)
  };
  let mut client = tokio::time::timeout(timeouts.connect, secured)
    .await
    .map_err(|_| transport::connect_timeout(host, endpoint.port, timeouts.connect))??;
  let ehlo = client
    .ehlo(HELO_NAME)
    .await
    .map_err(|err| map_error(err, "EHLO", timeouts.command))?;
  authenticate(&mut client, &ehlo, credentials, timeouts.command).await?;
  tracing::debug!(host, "smtp session authenticated");
  Ok((client, ehlo))
}

async fn greeting<T: AsyncRead + AsyncWrite + Unpin>(client: &mut SmtpClient<T>) -> Result<()> {
  let reply = client
    .read()
    .await
    .map_err(|err| map_error(err, "greeting", Duration::ZERO))?;
  if (200..300).contains(&reply.code) {
    Ok(())
  } else {
    Err(MailNetError::rejected("connection", &reply.message))
  }
}

async fn authenticate<T: AsyncRead + AsyncWrite + Unpin>(
  client: &mut SmtpClient<T>,
  ehlo: &EhloResponse<String>,
  credentials: &Credentials,
  timeout: Duration,
) -> Result<()> {
  let password = credentials.password.expose();
  let reply = if ehlo.auth_mechanisms & AUTH_PLAIN != 0 {
    let mut payload = Zeroizing::new(Vec::with_capacity(credentials.username.len() + password.len() + 2));
    payload.push(0);
    payload.extend_from_slice(credentials.username.as_bytes());
    payload.push(0);
    payload.extend_from_slice(password.as_bytes());
    let mut command = Zeroizing::new(String::with_capacity(payload.len().div_ceil(3) * 4 + 16));
    command.push_str("AUTH PLAIN ");
    STANDARD.encode_string(payload.as_slice(), &mut command);
    command.push_str("\r\n");
    client
      .cmd(command.as_bytes())
      .await
      .map_err(|err| map_error(err, "AUTH", timeout))?
  } else if ehlo.auth_mechanisms & AUTH_LOGIN != 0 {
    let reply = client
      .cmd(b"AUTH LOGIN\r\n")
      .await
      .map_err(|err| map_error(err, "AUTH", timeout))?;
    if reply.code != 334 {
      return Err(auth_error(&reply));
    }
    let reply = client
      .cmd(base64_line(credentials.username.as_bytes()).as_bytes())
      .await
      .map_err(|err| map_error(err, "AUTH", timeout))?;
    if reply.code != 334 {
      return Err(auth_error(&reply));
    }
    client
      .cmd(base64_line(password.as_bytes()).as_bytes())
      .await
      .map_err(|err| map_error(err, "AUTH", timeout))?
  } else {
    return Err(MailNetError::AuthUnsupported {
      reason: "the server offers neither AUTH PLAIN nor AUTH LOGIN".to_owned(),
    });
  };
  if reply.code == 235 {
    Ok(())
  } else {
    Err(auth_error(&reply))
  }
}

fn base64_line(bytes: &[u8]) -> Zeroizing<String> {
  let mut line = Zeroizing::new(String::with_capacity(bytes.len().div_ceil(3) * 4 + 2));
  STANDARD.encode_string(bytes, &mut line);
  line.push_str("\r\n");
  line
}

/// Authentication replies are never echoed into errors.
fn auth_error(reply: &Response<String>) -> MailNetError {
  tracing::info!(code = reply.code, "smtp authentication rejected");
  match reply.code {
    535 | 534 | 530 | 500..=504 => MailNetError::AuthFailed,
    code => MailNetError::CommandRejected {
      command: "AUTH",
      reason: format!("the server answered {code}; try again later"),
    },
  }
}

async fn transact<T: AsyncRead + AsyncWrite + Unpin>(
  client: &mut SmtpClient<T>,
  ehlo: &EhloResponse<String>,
  timeouts: Timeouts,
  envelope_from: &str,
  recipients: &[String],
  message: &[u8],
) -> Result<SendReceipt> {
  if ehlo.has_capability(EXT_SIZE) && ehlo.size > 0 && message.len() > ehlo.size {
    return Err(MailNetError::MessageTooLarge {
      what: "message".to_owned(),
      limit: Some(ehlo.size as u64),
    });
  }
  let needs_utf8 = !envelope_from.is_ascii() || recipients.iter().any(|r| !r.is_ascii());
  if needs_utf8 && !ehlo.has_capability(EXT_SMTP_UTF8) {
    return Err(MailNetError::invalid(
      "address",
      "the server does not accept non-ASCII addresses (no SMTPUTF8)",
    ));
  }
  let mut mail_from = format!("MAIL FROM:<{envelope_from}>");
  if ehlo.has_capability(EXT_SIZE) {
    mail_from.push_str(&format!(" SIZE={}", message.len()));
  }
  if !message.is_ascii() && ehlo.has_capability(EXT_8BIT_MIME) {
    mail_from.push_str(" BODY=8BITMIME");
  }
  if needs_utf8 {
    mail_from.push_str(" SMTPUTF8");
  }
  mail_from.push_str("\r\n");
  let reply = client
    .cmd(mail_from.as_bytes())
    .await
    .map_err(|err| map_error(err, "MAIL", timeouts.command))?;
  match reply.code {
    200..=299 => {}
    552 => {
      return Err(MailNetError::MessageTooLarge {
        what: "message".to_owned(),
        limit: None,
      });
    }
    _ => {
      return Err(MailNetError::SenderRejected {
        reason: reply_text(&reply),
      });
    }
  }

  let mut refused: Vec<String> = Vec::new();
  let mut first_reason: Option<String> = None;
  for recipient in recipients {
    let reply = client
      .cmd(format!("RCPT TO:<{recipient}>\r\n").as_bytes())
      .await
      .map_err(|err| map_error(err, "RCPT", timeouts.command))?;
    if !(200..300).contains(&reply.code) {
      refused.push(recipient.clone());
      first_reason.get_or_insert_with(|| reply_text(&reply));
    }
  }
  if !refused.is_empty() {
    // Best effort: the transaction is abandoned either way.
    let _ = client.cmd(b"RSET\r\n").await;
    return Err(MailNetError::RecipientRejected {
      recipients: refused,
      reason: first_reason.unwrap_or_default(),
    });
  }

  let reply = client
    .cmd(b"DATA\r\n")
    .await
    .map_err(|err| map_error(err, "DATA", timeouts.command))?;
  if reply.code != 354 {
    return Err(MailNetError::MessageRejected {
      code: reply.code,
      reason: reply_text(&reply),
    });
  }
  let final_reply = tokio::time::timeout(timeouts.transfer, async {
    client.write_message(message).await.map_err(mail_send::Error::Io)?;
    client.read().await
  })
  .await;
  let reply = match final_reply {
    Err(_) => {
      return Err(MailNetError::SendUnconfirmed {
        reason: format!(
          "no reply within {}s after the message was transmitted",
          timeouts.transfer.as_secs()
        ),
      });
    }
    Ok(Err(_)) => {
      return Err(MailNetError::SendUnconfirmed {
        reason: "the connection failed after the message was transmitted".to_owned(),
      });
    }
    Ok(Ok(reply)) => reply,
  };
  match reply.code {
    200..=299 => Ok(SendReceipt {
      accepted: recipients.to_vec(),
      response: reply_text(&reply),
    }),
    552 => Err(MailNetError::MessageTooLarge {
      what: "message".to_owned(),
      limit: None,
    }),
    code => Err(MailNetError::MessageRejected {
      code,
      reason: reply_text(&reply),
    }),
  }
}

async fn quit<T: AsyncRead + AsyncWrite + Unpin>(client: SmtpClient<T>) {
  if client.quit().await.is_err() {
    tracing::debug!("smtp QUIT did not complete cleanly");
  }
}

fn reply_text(reply: &Response<String>) -> String {
  let [a, b, c] = reply.esc;
  let enhanced = if a > 0 { format!("{a}.{b}.{c} ") } else { String::new() };
  server_text(&format!("{} {enhanced}{}", reply.code, reply.message))
}

fn map_error(err: mail_send::Error, command: &'static str, timeout: Duration) -> MailNetError {
  match err {
    mail_send::Error::Timeout => MailNetError::command_timeout(command, timeout),
    mail_send::Error::Io(_) => MailNetError::ConnectionClosed,
    mail_send::Error::UnexpectedReply(reply) => MailNetError::rejected(command, &reply.message),
    mail_send::Error::UnparseableReply => MailNetError::protocol(format!("unreadable SMTP reply to {command}")),
    other => MailNetError::protocol(format!("SMTP {command} failed: {other}")),
  }
}

/// Envelope addresses go on the wire as `<addr>`; refuse anything that could break the command.
fn validate_envelope(from: &str, recipients: &[String]) -> Result<()> {
  if recipients.is_empty() {
    return Err(MailNetError::invalid("recipients", "pass at least one recipient"));
  }
  validate_address(from, "from")?;
  for recipient in recipients {
    validate_address(recipient, "recipients")?;
  }
  Ok(())
}

fn validate_address(address: &str, field: &'static str) -> Result<()> {
  let bad = |reason: &str| MailNetError::invalid(field, format!("{address:?} {reason}"));
  if address.len() > 320 {
    return Err(bad("is longer than 320 characters"));
  }
  if address
    .chars()
    .any(|ch| ch.is_control() || ch.is_whitespace() || matches!(ch, '<' | '>' | ',' | ';'))
  {
    return Err(bad("contains a character not allowed in an address"));
  }
  match address.rsplit_once('@') {
    Some((local, domain)) if !local.is_empty() && !domain.is_empty() && !domain.contains('@') => Ok(()),
    _ => Err(bad("is not a plain address like jpark@example.com")),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn validates_envelope_addresses() {
    assert!(validate_address("jpark@example.com", "from").is_ok());
    assert!(validate_address("jpark@example.com>\r\nRCPT TO:<x@y", "from").is_err());
    assert!(validate_address("Jordan Park <jpark@example.com>", "from").is_err());
    assert!(validate_address("no-at-sign", "from").is_err());
    assert!(validate_envelope("jpark@example.com", &[]).is_err());
  }
}
