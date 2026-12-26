//! Session core: greeting, login, capabilities, the command/response loop, IDLE, and logout.

use std::ops::RangeInclusive;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use imap_proto::{Capability, MailboxDatum, Outcome, Response, ResponseCode, Status};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::time::Instant;
use tokio_rustls::client::TlsStream;
use zeroize::Zeroizing;

use super::conn::{Connection, Deadline, MAX_RESPONSE_BYTES};
use super::types::{Capabilities, IdleOutcome};
use crate::config::{ImapEndpoint, Timeouts};
use crate::error::{MailNetError, Result, server_text};
use crate::secret::Credentials;
use crate::transport;

/// An untagged response handed to a command's handler.
pub(crate) enum Untagged<'a> {
  /// Parsed by `imap-proto`.
  Parsed(&'a Response<'a>),
  /// Not understood by `imap-proto` (ESEARCH, unusual FETCH items); the raw bytes.
  Raw(&'a [u8]),
}

/// Response code of a tagged completion this client acts on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Code {
  AppendUid(u32, Option<u32>),
  CopyUid(u32, Vec<RangeInclusive<u32>>, Vec<RangeInclusive<u32>>),
  TryCreate,
  ReadOnly,
  Capabilities(Vec<String>),
}

/// A tagged completion.
#[derive(Debug)]
pub(crate) struct Tagged {
  pub(crate) status: Status,
  pub(crate) code: Option<Code>,
  pub(crate) text: String,
}

impl Tagged {
  pub(crate) fn is_ok(&self) -> bool {
    self.status == Status::Ok
  }

  /// The upper-cased response code `imap-proto` left in the text (`NOMODSEQ`, `ALREADYEXISTS`).
  pub(crate) fn text_code(&self) -> Option<String> {
    text_code(&self.text)
  }

  pub(crate) fn require_ok(self, command: &'static str) -> Result<Self> {
    if self.is_ok() {
      Ok(self)
    } else {
      Err(MailNetError::rejected(command, &self.text))
    }
  }
}

pub(crate) fn text_code(text: &str) -> Option<String> {
  let inner = text.trim_start().strip_prefix('[')?;
  let end = inner.find(']')?;
  let code = inner.get(..end)?;
  Some(code.split_whitespace().next().unwrap_or_default().to_ascii_uppercase())
}

/// An authenticated IMAP session over any secured byte stream.
///
/// Methods are not cancel-safe except `idle`'s interrupt: dropping a call mid-command closes the
/// session logically and every later call answers `connection_closed`; reconnect then.
pub struct ImapSession<S> {
  pub(crate) conn: Connection<S>,
  pub(crate) capabilities: Capabilities,
  pub(crate) qresync_enabled: bool,
  pub(crate) timeouts: Timeouts,
  pub(crate) selected: Option<String>,
  pub(crate) exists: Option<u32>,
  pub(crate) changed: bool,
  bye: bool,
}

impl ImapSession<TlsStream<TcpStream>> {
  /// Connects over implicit TLS (system trust, TLS 1.2+), logs in, and reads the post-login
  /// capabilities. Enables QRESYNC (or CONDSTORE) when offered.
  ///
  /// # Errors
  /// `network_unreachable`, `connect_timeout`, `tls_failed`, `auth_failed`, `auth_unsupported`,
  /// `command_timeout`, `protocol_error`.
  pub async fn connect(endpoint: &ImapEndpoint, credentials: &Credentials, timeouts: Timeouts) -> Result<Self> {
    ImapSession::connect_wrapped(endpoint, credentials, timeouts, |tls| tls).await
  }
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send> ImapSession<S> {
  /// As `connect`, with the TLS stream passed through `wrap` first (for example boxed, so callers
  /// can hold production and test sessions as one type).
  ///
  /// # Errors
  /// As `connect`.
  pub async fn connect_wrapped<F>(
    endpoint: &ImapEndpoint,
    credentials: &Credentials,
    timeouts: Timeouts,
    wrap: F,
  ) -> Result<Self>
  where
    F: FnOnce(TlsStream<TcpStream>) -> S,
  {
    let tcp = transport::connect_tcp(&endpoint.host, endpoint.port, timeouts.connect).await?;
    let tls = transport::tls_handshake(tcp, &endpoint.host, endpoint.port, timeouts.connect).await?;
    tracing::debug!(host = %endpoint.host, port = endpoint.port, "imap tls established");
    Self::establish(wrap(tls), credentials, timeouts)
      .await
      .map_err(|err| match err {
        MailNetError::CommandTimeout {
          command: "greeting", ..
        } => transport::connect_timeout(&endpoint.host, endpoint.port, timeouts.connect),
        other => other,
      })
  }

  /// Reads the greeting and logs in over `stream`, which must already be secured (TLS or a trusted
  /// local tunnel): the password is sent as is.
  ///
  /// # Errors
  /// As `connect`, minus the transport errors.
  pub async fn establish(stream: S, credentials: &Credentials, timeouts: Timeouts) -> Result<Self> {
    let mut session = Self {
      conn: Connection::new(stream),
      capabilities: Capabilities::default(),
      qresync_enabled: false,
      timeouts,
      selected: None,
      exists: None,
      changed: false,
      bye: false,
    };
    let preauth = session.read_greeting().await?;
    if session.capabilities.iter().next().is_none() {
      session.refresh_capabilities().await?;
    }
    if !preauth {
      session.login(credentials).await?;
    }
    session.enable_extensions().await?;
    tracing::debug!(qresync = session.qresync_enabled, "imap session ready");
    Ok(session)
  }

  /// Capabilities read after login.
  #[must_use]
  pub const fn capabilities(&self) -> &Capabilities {
    &self.capabilities
  }

  /// Whether `ENABLE QRESYNC` succeeded; `select` then accepts a `QresyncState`.
  #[must_use]
  pub const fn qresync_enabled(&self) -> bool {
    self.qresync_enabled
  }

  /// Currently selected mailbox.
  #[must_use]
  pub fn selected_mailbox(&self) -> Option<&str> {
    self.selected.as_deref()
  }

  /// Whether the session can still run commands.
  #[must_use]
  pub const fn is_usable(&self) -> bool {
    !self.conn.is_broken() && !self.bye
  }

  async fn read_greeting(&mut self) -> Result<bool> {
    let deadline = Deadline::after(self.timeouts.connect);
    let raw = self
      .conn
      .read_response(MAX_RESPONSE_BYTES, deadline, "greeting")
      .await?;
    let Ok((_, Response::Data { status, outcome })) = Response::parse(&raw) else {
      self.conn.set_broken(true);
      return Err(MailNetError::protocol("the server did not send an IMAP greeting"));
    };
    self.take_capability_code(&outcome);
    match status {
      Status::Ok => Ok(false),
      Status::PreAuth => Ok(true),
      _ => {
        self.conn.set_broken(true);
        let text = outcome.information.as_deref().unwrap_or_default();
        Err(MailNetError::rejected("connection", text))
      }
    }
  }

  fn take_capability_code(&mut self, outcome: &Outcome<'_>) {
    if let Some(ResponseCode::Capabilities(list)) = &outcome.code {
      self.capabilities = Capabilities::from_atoms(list.iter().map(capability_text));
    }
  }

  pub(crate) async fn refresh_capabilities(&mut self) -> Result<()> {
    let mut atoms: Option<Vec<String>> = None;
    self
      .run(
        "CAPABILITY",
        "CAPABILITY",
        self.timeouts.command,
        MAX_RESPONSE_BYTES,
        |untagged| match untagged {
          Untagged::Parsed(Response::Capabilities(list)) => {
            atoms = Some(list.iter().map(capability_text).collect());
            true
          }
          _ => false,
        },
      )
      .await?
      .require_ok("CAPABILITY")?;
    let atoms = atoms.ok_or_else(|| MailNetError::protocol("the server sent no CAPABILITY list"))?;
    self.capabilities = Capabilities::from_atoms(atoms);
    Ok(())
  }

  async fn login(&mut self, credentials: &Credentials) -> Result<()> {
    let tagged = if self.capabilities.has("AUTH=PLAIN") {
      self.authenticate_plain(credentials).await?
    } else if self.capabilities.has("LOGINDISABLED") {
      return Err(MailNetError::AuthUnsupported {
        reason: "LOGIN is disabled and AUTH=PLAIN is not offered".to_owned(),
      });
    } else {
      self.login_command(credentials).await?
    };
    match tagged.status {
      Status::Ok => {}
      Status::No => {
        if crate::error::is_throttle(&tagged.text) {
          tracing::info!("imap login deferred by a server limit");
          return Err(MailNetError::Throttled {
            reason: crate::error::server_text(&tagged.text),
          });
        }
        tracing::info!("imap login rejected");
        return Err(MailNetError::AuthFailed);
      }
      _ => return Err(MailNetError::protocol("the server refused the login command")),
    }
    match tagged.code {
      Some(Code::Capabilities(atoms)) => self.capabilities = Capabilities::from_atoms(atoms),
      _ => self.refresh_capabilities().await?,
    }
    Ok(())
  }

  async fn authenticate_plain(&mut self, credentials: &Credentials) -> Result<Tagged> {
    let password = credentials.password.expose();
    let mut payload = Zeroizing::new(Vec::with_capacity(credentials.username.len() + password.len() + 2));
    payload.push(0);
    payload.extend_from_slice(credentials.username.as_bytes());
    payload.push(0);
    payload.extend_from_slice(password.as_bytes());
    let mut encoded = Zeroizing::new(String::with_capacity(payload.len().div_ceil(3) * 4 + 2));
    STANDARD.encode_string(payload.as_slice(), &mut encoded);
    encoded.push_str("\r\n");

    self.begin()?;
    let deadline = Deadline::after(self.timeouts.command);
    let tag = self.conn.next_tag();
    if self.capabilities.has("SASL-IR") {
      let mut line = Zeroizing::new(Vec::with_capacity(tag.len() + encoded.len() + 32));
      line.extend_from_slice(format!("{tag} AUTHENTICATE PLAIN ").as_bytes());
      line.extend_from_slice(encoded.as_bytes());
      self.conn.write(&line, deadline, "AUTHENTICATE").await?;
    } else {
      self
        .conn
        .write(
          format!("{tag} AUTHENTICATE PLAIN\r\n").as_bytes(),
          deadline,
          "AUTHENTICATE",
        )
        .await?;
      if let Some(tagged) = self.await_continuation(&tag, deadline, "AUTHENTICATE").await? {
        return Ok(self.end(tagged));
      }
      self.conn.write(encoded.as_bytes(), deadline, "AUTHENTICATE").await?;
    }
    let tagged = self
      .finish(&tag, "AUTHENTICATE", deadline, MAX_RESPONSE_BYTES, |_| false)
      .await?;
    Ok(self.end(tagged))
  }

  async fn login_command(&mut self, credentials: &Credentials) -> Result<Tagged> {
    let password = credentials.password.expose();
    if credentials
      .username
      .bytes()
      .chain(password.bytes())
      .any(|b| b == 0 || b == b'\r' || b == b'\n')
    {
      return Err(MailNetError::invalid(
        "credentials",
        "must not contain line breaks or NUL",
      ));
    }
    self.begin()?;
    let deadline = Deadline::after(self.timeouts.command);
    let tag = self.conn.next_tag();
    let mut line = Zeroizing::new(Vec::with_capacity(credentials.username.len() + password.len() + 32));
    line.extend_from_slice(format!("{tag} LOGIN ").as_bytes());
    let parts = [credentials.username.as_str(), password];
    for (index, part) in parts.iter().enumerate() {
      if part.is_ascii() {
        quote_into(&mut line, part);
      } else {
        // 8-bit text needs a literal: announce it and wait unless LITERAL+ allows sending at once.
        let plus = self.capabilities.literal_plus();
        line.extend_from_slice(format!("{{{}{}}}\r\n", part.len(), if plus { "+" } else { "" }).as_bytes());
        self.conn.write(&line, deadline, "LOGIN").await?;
        line.clear();
        if !plus && let Some(tagged) = self.await_continuation(&tag, deadline, "LOGIN").await? {
          return Ok(self.end(tagged));
        }
        line.extend_from_slice(part.as_bytes());
      }
      line.extend_from_slice(if index == 0 { b" " } else { b"\r\n" });
    }
    self.conn.write(&line, deadline, "LOGIN").await?;
    let tagged = self
      .finish(&tag, "LOGIN", deadline, MAX_RESPONSE_BYTES, |_| false)
      .await?;
    Ok(self.end(tagged))
  }

  async fn enable_extensions(&mut self) -> Result<()> {
    if !self.capabilities.has("ENABLE") {
      return Ok(());
    }
    let wanted = if self.capabilities.qresync() {
      "QRESYNC"
    } else if self.capabilities.has("CONDSTORE") {
      "CONDSTORE"
    } else {
      return Ok(());
    };
    let mut enabled: Vec<String> = Vec::new();
    let tagged = self
      .run(
        &format!("ENABLE {wanted}"),
        "ENABLE",
        self.timeouts.command,
        MAX_RESPONSE_BYTES,
        |untagged| match untagged {
          Untagged::Parsed(Response::Capabilities(list)) => {
            enabled.extend(list.iter().map(capability_text));
            true
          }
          _ => false,
        },
      )
      .await?;
    if !tagged.is_ok() {
      tracing::debug!(extension = wanted, "server refused ENABLE; continuing without it");
      return Ok(());
    }
    self.qresync_enabled = enabled.iter().any(|atom| atom.eq_ignore_ascii_case("QRESYNC"));
    Ok(())
  }

  /// Marks the start of a command; a command that never finishes leaves the session closed.
  pub(crate) fn begin(&mut self) -> Result<()> {
    if self.bye {
      return Err(MailNetError::ConnectionClosed);
    }
    self.conn.ensure_usable()?;
    self.conn.set_broken(true);
    Ok(())
  }

  /// Marks a command finished in sync with the server.
  pub(crate) fn end(&mut self, tagged: Tagged) -> Tagged {
    self.conn.set_broken(self.bye);
    tagged
  }

  /// Runs one single-line command and returns its tagged completion; `handle` sees every untagged
  /// response first and returns whether it consumed it.
  pub(crate) async fn run<F>(
    &mut self,
    command: &str,
    name: &'static str,
    timeout: Duration,
    limit: usize,
    handle: F,
  ) -> Result<Tagged>
  where
    F: FnMut(Untagged<'_>) -> bool,
  {
    self.begin()?;
    let deadline = Deadline::after(timeout);
    let tag = self.conn.next_tag();
    self
      .conn
      .write(format!("{tag} {command}\r\n").as_bytes(), deadline, name)
      .await?;
    let tagged = self.finish(&tag, name, deadline, limit, handle).await?;
    Ok(self.end(tagged))
  }

  /// Reads responses until the tagged completion of `tag`.
  pub(crate) async fn finish<F>(
    &mut self,
    tag: &str,
    name: &'static str,
    deadline: Deadline,
    limit: usize,
    mut handle: F,
  ) -> Result<Tagged>
  where
    F: FnMut(Untagged<'_>) -> bool,
  {
    loop {
      let raw = self.conn.read_response(limit, deadline, name).await?;
      if raw.starts_with(b"+") {
        self.conn.set_broken(true);
        return Err(MailNetError::protocol(format!("unexpected continuation during {name}")));
      }
      if raw.starts_with(b"* ") {
        self.dispatch_untagged(&raw, &mut handle);
        continue;
      }
      return self.parse_tagged(&raw, tag);
    }
  }

  /// Waits for a `+` continuation; `Some(tagged)` when the server answered with a completion.
  pub(crate) async fn await_continuation(
    &mut self,
    tag: &str,
    deadline: Deadline,
    name: &'static str,
  ) -> Result<Option<Tagged>> {
    loop {
      let raw = self.conn.read_response(MAX_RESPONSE_BYTES, deadline, name).await?;
      if raw.starts_with(b"+") {
        return Ok(None);
      }
      if raw.starts_with(b"* ") {
        self.dispatch_untagged(&raw, &mut |_| false);
        continue;
      }
      return self.parse_tagged(&raw, tag).map(Some);
    }
  }

  fn dispatch_untagged<F>(&mut self, raw: &[u8], handle: &mut F)
  where
    F: FnMut(Untagged<'_>) -> bool,
  {
    match Response::parse(raw) {
      Ok((_, response)) => {
        if !handle(Untagged::Parsed(&response)) {
          self.note_unsolicited(&response);
        }
      }
      Err(_) => {
        if !handle(Untagged::Raw(raw)) {
          tracing::debug!(
            bytes = raw.len(),
            "skipped an untagged response this client does not parse"
          );
        }
      }
    }
  }

  /// Records changes the server reports outside the command that is running.
  fn note_unsolicited(&mut self, response: &Response<'_>) {
    match response {
      Response::MailboxData(MailboxDatum::Exists(count)) => {
        if self.exists != Some(*count) {
          self.exists = Some(*count);
          self.changed = true;
        }
      }
      Response::Expunge(_) | Response::Vanished { .. } | Response::Fetch(..) => self.changed = true,
      Response::Data {
        status: Status::Bye, ..
      } => {
        tracing::debug!("imap server said BYE");
        self.bye = true;
      }
      _ => {}
    }
  }

  fn parse_tagged(&mut self, raw: &[u8], expected: &str) -> Result<Tagged> {
    let (tag, tagged) = match Response::parse(raw) {
      Ok((_, Response::Done { tag, status, outcome })) => (tag.0, tagged_from(status, &outcome)),
      _ => parse_tagged_loosely(raw).ok_or_else(|| {
        self.conn.set_broken(true);
        MailNetError::protocol("the server sent a response this client cannot read")
      })?,
    };
    if tag != expected {
      self.conn.set_broken(true);
      return Err(MailNetError::protocol(format!(
        "expected completion for {expected}, got {tag}"
      )));
    }
    Ok(tagged)
  }

  /// Sends `NOOP`; returns whether the selected mailbox changed since the last check.
  ///
  /// # Errors
  /// `connection_closed`, `command_timeout`, `command_rejected`.
  pub async fn noop(&mut self) -> Result<bool> {
    self
      .run("NOOP", "NOOP", self.timeouts.command, MAX_RESPONSE_BYTES, |_| false)
      .await?
      .require_ok("NOOP")?;
    Ok(std::mem::take(&mut self.changed))
  }

  /// Waits up to `max_wait` for the selected mailbox to change, re-issuing `IDLE` every
  /// `Timeouts::idle_refresh`; without `IDLE` it polls with `NOOP` every `Timeouts::poll_interval`.
  /// When `interrupt` completes first the IDLE is ended cleanly and `Interrupted` is returned.
  ///
  /// # Errors
  /// `invalid_input` without a selected mailbox; `connection_closed`, `command_timeout`,
  /// `protocol_error`.
  pub async fn idle<F>(&mut self, max_wait: Duration, interrupt: F) -> Result<IdleOutcome>
  where
    F: Future<Output = ()>,
  {
    if self.selected.is_none() {
      return Err(MailNetError::invalid("mailbox", "select a mailbox before idle"));
    }
    let end = Instant::now() + max_wait;
    let mut interrupt = std::pin::pin!(interrupt);
    loop {
      if std::mem::take(&mut self.changed) {
        return Ok(IdleOutcome::Changed);
      }
      if Instant::now() >= end {
        return Ok(IdleOutcome::Timeout);
      }
      let round = if self.capabilities.idle() {
        let round_end = end.min(Instant::now() + self.timeouts.idle_refresh);
        self.idle_round(round_end, interrupt.as_mut()).await?
      } else {
        let round_end = end.min(Instant::now() + self.timeouts.poll_interval);
        let woke = tokio::select! {
          () = tokio::time::sleep_until(round_end) => Round::Elapsed,
          () = interrupt.as_mut() => Round::Interrupted,
        };
        if woke == Round::Elapsed {
          self.noop_noting_changes().await?;
        }
        woke
      };
      if round == Round::Interrupted {
        return Ok(IdleOutcome::Interrupted);
      }
    }
  }

  async fn idle_round<F>(&mut self, round_end: Instant, mut interrupt: std::pin::Pin<&mut F>) -> Result<Round>
  where
    F: Future<Output = ()>,
  {
    self.begin()?;
    let deadline = Deadline::after(self.timeouts.command);
    let tag = self.conn.next_tag();
    self
      .conn
      .write(format!("{tag} IDLE\r\n").as_bytes(), deadline, "IDLE")
      .await?;
    if let Some(tagged) = self.await_continuation(&tag, deadline, "IDLE").await? {
      self.end(tagged);
      // A server that advertises IDLE but refuses it: fall back to polling for this session.
      self.capabilities =
        Capabilities::from_atoms(self.capabilities.iter().filter(|a| *a != "IDLE").map(str::to_owned));
      return Ok(Round::Elapsed);
    }
    let round = loop {
      if self.changed {
        break Round::Changed;
      }
      let raw = tokio::select! {
        raw = self.conn.read_response_unbounded(MAX_RESPONSE_BYTES) => raw?,
        () = tokio::time::sleep_until(round_end) => break Round::Elapsed,
        () = interrupt.as_mut() => break Round::Interrupted,
      };
      if raw.starts_with(b"* ") {
        self.dispatch_untagged(&raw, &mut |_| false);
      } else if !raw.starts_with(b"+") {
        self.conn.set_broken(true);
        return Err(MailNetError::protocol("the server ended IDLE unexpectedly"));
      }
    };
    let deadline = Deadline::after(self.timeouts.command);
    self.conn.write(b"DONE\r\n", deadline, "IDLE").await?;
    let tagged = self
      .finish(&tag, "IDLE", deadline, MAX_RESPONSE_BYTES, |_| false)
      .await?;
    self.end(tagged);
    Ok(round)
  }

  /// Logs out and closes the session.
  ///
  /// # Errors
  /// `command_timeout` or `protocol_error`; a server that closes at once after `BYE` is fine.
  pub async fn logout(mut self) -> Result<()> {
    match self
      .run("LOGOUT", "LOGOUT", self.timeouts.command, MAX_RESPONSE_BYTES, |_| false)
      .await
    {
      Ok(_) | Err(MailNetError::ConnectionClosed) => Ok(()),
      Err(err) => Err(err),
    }
  }

  /// `NOOP` that leaves the change flag for `idle` to report.
  async fn noop_noting_changes(&mut self) -> Result<()> {
    self
      .run("NOOP", "NOOP", self.timeouts.command, MAX_RESPONSE_BYTES, |_| false)
      .await?
      .require_ok("NOOP")?;
    Ok(())
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Round {
  Changed,
  Elapsed,
  Interrupted,
}

pub(crate) fn capability_text(capability: &Capability<'_>) -> String {
  match capability {
    Capability::Imap4rev1 => "IMAP4REV1".to_owned(),
    Capability::Auth(mechanism) => format!("AUTH={mechanism}"),
    Capability::Atom(atom) => atom.to_string(),
  }
}

fn tagged_from(status: Status, outcome: &Outcome<'_>) -> Tagged {
  let code = match &outcome.code {
    Some(ResponseCode::AppendUid(validity, members)) => {
      let uid = match members.as_slice() {
        [imap_proto::rfc4315::UidSetMember::Uid(uid)] => Some(*uid),
        _ => None,
      };
      Some(Code::AppendUid(*validity, uid))
    }
    Some(ResponseCode::CopyUid(validity, source, destination)) => Some(Code::CopyUid(
      *validity,
      member_ranges(source),
      member_ranges(destination),
    )),
    Some(ResponseCode::TryCreate) => Some(Code::TryCreate),
    Some(ResponseCode::ReadOnly) => Some(Code::ReadOnly),
    Some(ResponseCode::Capabilities(list)) => Some(Code::Capabilities(list.iter().map(capability_text).collect())),
    _ => None,
  };
  Tagged {
    status,
    code,
    text: outcome.information.as_deref().unwrap_or_default().to_owned(),
  }
}

pub(crate) fn member_ranges(members: &[imap_proto::rfc4315::UidSetMember]) -> Vec<RangeInclusive<u32>> {
  members
    .iter()
    .map(|member| match member {
      imap_proto::rfc4315::UidSetMember::UidRange(range) => range.clone(),
      imap_proto::rfc4315::UidSetMember::Uid(uid) => *uid..=*uid,
    })
    .collect()
}

/// `TAG OK|NO|BAD text` when `imap-proto` cannot parse the response code.
fn parse_tagged_loosely(raw: &[u8]) -> Option<(String, Tagged)> {
  let line = std::str::from_utf8(raw).ok()?.trim_end();
  let mut parts = line.splitn(3, ' ');
  let tag = parts.next()?.to_owned();
  let status = match parts.next()?.to_ascii_uppercase().as_str() {
    "OK" => Status::Ok,
    "NO" => Status::No,
    "BAD" => Status::Bad,
    _ => return None,
  };
  let text = server_text(parts.next().unwrap_or_default());
  Some((
    tag,
    Tagged {
      status,
      code: None,
      text,
    },
  ))
}

fn quote_into(out: &mut Vec<u8>, value: &str) {
  out.push(b'"');
  for byte in value.bytes() {
    if byte == b'"' || byte == b'\\' {
      out.push(b'\\');
    }
    out.push(byte);
  }
  out.push(b'"');
}
