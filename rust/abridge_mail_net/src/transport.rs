//! TCP connect and TLS (rustls, TLS 1.2+, system trust through `rustls-platform-verifier`).

use std::sync::{Arc, LazyLock};
use std::time::Duration;

use rustls::ClientConfig;
use rustls::pki_types::ServerName;
use rustls_platform_verifier::BuilderVerifierExt;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

use crate::error::{MailNetError, Result};

/// The shared connector: ring provider, TLS 1.2 and 1.3 only, platform certificate verification.
static CONNECTOR: LazyLock<Result<TlsConnector, String>> = LazyLock::new(|| {
  let config = ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
    .with_protocol_versions(rustls::ALL_VERSIONS)
    .map_err(|err| err.to_string())?
    .with_platform_verifier()
    .map_err(|err| err.to_string())?
    .with_no_client_auth();
  Ok(TlsConnector::from(Arc::new(config)))
});

fn connector(host: &str) -> Result<TlsConnector> {
  CONNECTOR.clone().map_err(|reason| MailNetError::TlsFailed {
    host: host.to_owned(),
    reason,
  })
}

/// Resolves and connects within `timeout`.
pub(crate) async fn connect_tcp(host: &str, port: u16, timeout: Duration) -> Result<TcpStream> {
  let stream = tokio::time::timeout(timeout, TcpStream::connect((host, port)))
    .await
    .map_err(|_| connect_timeout(host, port, timeout))?
    .map_err(|err| MailNetError::NetworkUnreachable {
      host: host.to_owned(),
      port,
      reason: err.kind().to_string(),
    })?;
  stream
    .set_nodelay(true)
    .map_err(|err| MailNetError::NetworkUnreachable {
      host: host.to_owned(),
      port,
      reason: err.kind().to_string(),
    })?;
  Ok(stream)
}

pub(crate) fn connect_timeout(host: &str, port: u16, timeout: Duration) -> MailNetError {
  MailNetError::ConnectTimeout {
    host: host.to_owned(),
    port,
    seconds: timeout.as_secs(),
  }
}

/// Runs the TLS handshake over `stream`, validating the certificate for `host`.
pub(crate) async fn tls_handshake<S>(stream: S, host: &str, port: u16, timeout: Duration) -> Result<TlsStream<S>>
where
  S: AsyncRead + AsyncWrite + Unpin,
{
  let name = ServerName::try_from(host.to_owned())
    .map_err(|_| MailNetError::invalid("host", "not a valid DNS name or IP address"))?;
  let connector = connector(host)?;
  match tokio::time::timeout(timeout, connector.connect(name, stream)).await {
    Err(_) => Err(connect_timeout(host, port, timeout)),
    Ok(Ok(stream)) => Ok(stream),
    Ok(Err(err)) => {
      let reason = err
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<rustls::Error>())
        .map_or_else(|| err.kind().to_string(), ToString::to_string);
      Err(MailNetError::TlsFailed {
        host: host.to_owned(),
        reason,
      })
    }
  }
}

/// Turns a plain stream into a secured one; production runs rustls, tests swap in a passthrough
/// so scripted fakes need no certificates.
pub(crate) trait Upgrade<S>: Sync {
  /// The secured stream.
  type Output: AsyncRead + AsyncWrite + Unpin + Send;

  /// Secures `stream` for `host`.
  fn upgrade(&self, stream: S, host: &str) -> impl Future<Output = Result<Self::Output>> + Send;
}

/// rustls with system trust.
pub(crate) struct RustlsUpgrade {
  pub(crate) port: u16,
  pub(crate) timeout: Duration,
}

impl<S> Upgrade<S> for RustlsUpgrade
where
  S: AsyncRead + AsyncWrite + Unpin + Send,
{
  type Output = TlsStream<S>;

  fn upgrade(&self, stream: S, host: &str) -> impl Future<Output = Result<Self::Output>> + Send {
    tls_handshake(stream, host, self.port, self.timeout)
  }
}

#[cfg(test)]
pub(crate) struct Passthrough;

#[cfg(test)]
impl<S> Upgrade<S> for Passthrough
where
  S: AsyncRead + AsyncWrite + Unpin + Send,
{
  type Output = S;

  fn upgrade(&self, stream: S, _host: &str) -> impl Future<Output = Result<Self::Output>> + Send {
    std::future::ready(Ok(stream))
  }
}
