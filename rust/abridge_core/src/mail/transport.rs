//! How the runtime reaches mail servers. Production connects with TLS through `abridge_mail_net`; tests swap in
//! an in-process fake. Sessions are boxed over one stream type so both paths share the same code.

use std::pin::Pin;
use std::sync::Arc;

use abridge_mail_net::{ImapEndpoint, ImapSession, MailNetError, SendReceipt, SmtpEndpoint, Timeouts, smtp};
use tokio::io::{AsyncRead, AsyncWrite};

use super::account::AccountSettings;

/// Any secured byte stream a session runs over.
pub(crate) trait MailStream: AsyncRead + AsyncWrite + Unpin + Send {}

impl<T: AsyncRead + AsyncWrite + Unpin + Send> MailStream for T {}

/// An authenticated IMAP session of the runtime.
pub(crate) type Session = ImapSession<Box<dyn MailStream>>;

pub(crate) type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Connects IMAP sessions and submits mail for one account.
pub(crate) trait MailTransport: Send + Sync {
  /// Opens and logs in an IMAP session.
  fn connect<'a>(&'a self, account: &'a AccountSettings) -> BoxFuture<'a, Result<Session, MailNetError>>;

  /// Submits `message` over SMTP to `recipients`.
  fn send<'a>(
    &'a self,
    account: &'a AccountSettings,
    envelope_from: &'a str,
    recipients: &'a [String],
    message: &'a [u8],
  ) -> BoxFuture<'a, Result<SendReceipt, MailNetError>>;
}

/// The real network: implicit-TLS IMAP and SMTP with STARTTLS or implicit TLS.
pub(crate) struct NetTransport;

impl NetTransport {
  pub(crate) fn shared() -> Arc<dyn MailTransport> {
    Arc::new(Self)
  }
}

impl MailTransport for NetTransport {
  fn connect<'a>(&'a self, account: &'a AccountSettings) -> BoxFuture<'a, Result<Session, MailNetError>> {
    Box::pin(async move {
      ImapSession::connect_wrapped(&account.imap, &account.credentials, account.timeouts, |tls| {
        Box::new(tls) as Box<dyn MailStream>
      })
      .await
    })
  }

  fn send<'a>(
    &'a self,
    account: &'a AccountSettings,
    envelope_from: &'a str,
    recipients: &'a [String],
    message: &'a [u8],
  ) -> BoxFuture<'a, Result<SendReceipt, MailNetError>> {
    Box::pin(async move {
      smtp::send(
        &account.smtp,
        &account.credentials,
        account.timeouts,
        envelope_from,
        recipients,
        message,
      )
      .await
    })
  }
}

/// Endpoints for verification, which runs before an account is saved.
pub(crate) fn endpoints(
  imap_host: &str,
  imap_port: u16,
  smtp_host: &str,
  smtp_port: u16,
  security: super::config::MailSmtpSecurity,
) -> (ImapEndpoint, SmtpEndpoint) {
  let security = match security {
    super::config::MailSmtpSecurity::StartTls => abridge_mail_net::SmtpSecurity::StartTls,
    super::config::MailSmtpSecurity::ImplicitTls => abridge_mail_net::SmtpSecurity::ImplicitTls,
  };
  (
    ImapEndpoint::new(imap_host, imap_port),
    SmtpEndpoint::new(smtp_host, smtp_port, security),
  )
}

/// Default network timeouts of the runtime.
pub(crate) fn default_timeouts() -> Timeouts {
  Timeouts::default()
}
