//! IMAP framing over any byte stream: tagged commands out, complete responses (lines plus their
//! literals) in, with byte and nesting bounds enforced before anything is parsed.
//!
//! Reads are cancel-safe: the framing state lives in the connection, so a caller may race a read
//! against a timer (IDLE) and read again later. A command that does not run to its tagged reply
//! leaves the connection marked broken; every later call fails with `connection_closed`.

use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::Instant;

use crate::error::{MailNetError, Result};

/// Deepest parenthesis nesting accepted in one response (BODYSTRUCTURE is the deep one).
pub const MAX_NESTING: usize = 64;
/// Bound for one response that carries no message data (LIST, SEARCH, STATUS, ...).
pub const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
/// Extra room on top of a requested byte limit for the response framing around a literal.
pub(crate) const FRAMING_OVERHEAD: usize = 64 * 1024;

const READ_CHUNK: usize = 16 * 1024;

pub(crate) struct Connection<S> {
  stream: S,
  buf: Vec<u8>,
  /// Start of the line being framed (past already-framed lines and literals).
  line_start: usize,
  /// Where the CRLF search resumes inside the current line.
  search_from: usize,
  /// End of a literal still arriving.
  literal_end: Option<usize>,
  /// Nesting depth so far in the response being framed.
  depth: usize,
  next_tag: u32,
  broken: bool,
}

impl<S: AsyncRead + AsyncWrite + Unpin> Connection<S> {
  pub(crate) fn new(stream: S) -> Self {
    Self {
      stream,
      buf: Vec::with_capacity(READ_CHUNK),
      line_start: 0,
      search_from: 0,
      literal_end: None,
      depth: 0,
      next_tag: 0,
      broken: false,
    }
  }

  pub(crate) fn next_tag(&mut self) -> String {
    self.next_tag += 1;
    format!("A{}", self.next_tag)
  }

  pub(crate) const fn is_broken(&self) -> bool {
    self.broken
  }

  pub(crate) const fn set_broken(&mut self, broken: bool) {
    self.broken = broken;
  }

  pub(crate) fn ensure_usable(&self) -> Result<()> {
    if self.broken {
      Err(MailNetError::ConnectionClosed)
    } else {
      Ok(())
    }
  }

  /// Writes `bytes` and flushes before `deadline`.
  pub(crate) async fn write(&mut self, bytes: &[u8], deadline: Deadline, command: &'static str) -> Result<()> {
    let write = async {
      self.stream.write_all(bytes).await?;
      self.stream.flush().await
    };
    match tokio::time::timeout_at(deadline.at, write).await {
      Err(_) => {
        self.broken = true;
        Err(MailNetError::CommandTimeout {
          command,
          seconds: deadline.budget.as_secs(),
        })
      }
      Ok(Err(_)) => {
        self.broken = true;
        Err(MailNetError::ConnectionClosed)
      }
      Ok(Ok(())) => Ok(()),
    }
  }

  /// Reads one complete response of at most `limit` bytes before `deadline`.
  pub(crate) async fn read_response(
    &mut self,
    limit: usize,
    deadline: Deadline,
    command: &'static str,
  ) -> Result<Vec<u8>> {
    match tokio::time::timeout_at(deadline.at, self.read_response_unbounded(limit)).await {
      Ok(result) => result,
      Err(_) => {
        self.broken = true;
        Err(MailNetError::CommandTimeout {
          command,
          seconds: deadline.budget.as_secs(),
        })
      }
    }
  }

  /// Reads one complete response with no deadline; cancel-safe.
  pub(crate) async fn read_response_unbounded(&mut self, limit: usize) -> Result<Vec<u8>> {
    loop {
      match self.frame(limit) {
        Ok(Some(end)) => {
          let rest = self.buf.split_off(end);
          let response = std::mem::replace(&mut self.buf, rest);
          self.line_start = 0;
          self.search_from = 0;
          self.depth = 0;
          return Ok(response);
        }
        Ok(None) => {}
        Err(err) => {
          self.broken = true;
          return Err(err);
        }
      }
      self.buf.reserve(READ_CHUNK);
      match self.stream.read_buf(&mut self.buf).await {
        Ok(0) | Err(_) => {
          self.broken = true;
          return Err(MailNetError::ConnectionClosed);
        }
        Ok(_) => {}
      }
    }
  }

  /// Advances the framing state; `Some(end)` once `buf[..end]` holds a full response.
  fn frame(&mut self, limit: usize) -> Result<Option<usize>> {
    loop {
      if let Some(end) = self.literal_end {
        if self.buf.len() < end {
          return Ok(None);
        }
        self.literal_end = None;
        self.line_start = end;
        self.search_from = end;
      }
      let found = self
        .buf
        .get(self.search_from..)
        .and_then(|rest| rest.windows(2).position(|w| w == b"\r\n"));
      let Some(offset) = found else {
        if self.buf.len() > limit {
          return Err(too_large(limit));
        }
        // Resume one byte back so a CR at the end of this read pairs with an LF in the next.
        self.search_from = self.buf.len().saturating_sub(1).max(self.line_start);
        return Ok(None);
      };
      let line_end = self.search_from + offset;
      let line = self.buf.get(self.line_start..line_end).unwrap_or_default();
      self.depth = nesting_after(line, self.depth)?;
      let after_crlf = line_end + 2;
      if after_crlf > limit {
        return Err(too_large(limit));
      }
      match literal_length(line) {
        None => return Ok(Some(after_crlf)),
        Some(length) => {
          let end = length
            .checked_add(after_crlf)
            .filter(|end| *end <= limit)
            .ok_or_else(|| too_large(limit))?;
          self.literal_end = Some(end);
        }
      }
    }
  }
}

fn too_large(limit: usize) -> MailNetError {
  MailNetError::protocol(format!("server response exceeds {limit} bytes"))
}

/// When a command must be done, and the budget it was given (for error messages).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Deadline {
  at: Instant,
  budget: Duration,
}

impl Deadline {
  pub(crate) fn after(budget: Duration) -> Self {
    Self {
      at: Instant::now() + budget,
      budget,
    }
  }
}

/// Length of the literal announced at the end of `line` (`{12}`, `{12+}`, `~{12}`).
pub(crate) fn literal_length(line: &[u8]) -> Option<usize> {
  let inner = line.strip_suffix(b"}")?;
  let open = inner.iter().rposition(|byte| *byte == b'{')?;
  let digits = inner.get(open + 1..)?;
  let digits = digits.strip_suffix(b"+").unwrap_or(digits);
  if digits.is_empty() || digits.len() > 12 || !digits.iter().all(u8::is_ascii_digit) {
    return None;
  }
  std::str::from_utf8(digits).ok()?.parse().ok()
}

/// Parenthesis depth after `line` given the depth before it, skipping quoted strings.
fn nesting_after(line: &[u8], mut depth: usize) -> Result<usize> {
  let mut in_quote = false;
  let mut escaped = false;
  let mut max = depth;
  for byte in line {
    if in_quote {
      match (escaped, byte) {
        (true, _) => escaped = false,
        (false, b'\\') => escaped = true,
        (false, b'"') => in_quote = false,
        _ => {}
      }
      continue;
    }
    match byte {
      b'"' => in_quote = true,
      b'(' => {
        depth += 1;
        max = max.max(depth);
      }
      b')' => depth = depth.saturating_sub(1),
      _ => {}
    }
  }
  if max > MAX_NESTING {
    return Err(MailNetError::protocol(format!(
      "server response nests deeper than {MAX_NESTING} levels"
    )));
  }
  Ok(depth)
}

/// Quotes `value` as an IMAP quoted string, refusing what a quoted string cannot carry.
pub(crate) fn quote(value: &str, field: &'static str) -> Result<String> {
  if value.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0) {
    return Err(MailNetError::invalid(field, "must not contain line breaks or NUL"));
  }
  if !value.is_ascii() {
    return Err(MailNetError::invalid(field, "must be ASCII on the wire"));
  }
  let mut out = String::with_capacity(value.len() + 2);
  out.push('"');
  for ch in value.chars() {
    if ch == '"' || ch == '\\' {
      out.push('\\');
    }
    out.push(ch);
  }
  out.push('"');
  Ok(out)
}

#[cfg(test)]
mod tests {
  use std::time::Duration;

  use tokio::io::AsyncWriteExt;

  use super::*;

  #[test]
  fn detects_literals() {
    assert_eq!(literal_length(b"* 1 FETCH (BODY[] {12}"), Some(12));
    assert_eq!(literal_length(b"A1 APPEND x {5+}"), Some(5));
    assert_eq!(literal_length(b"* OK {abc}"), None);
    assert_eq!(literal_length(b"* OK done"), None);
  }

  #[test]
  fn quotes_safely() {
    assert_eq!(quote("a\"b\\c", "mailbox").unwrap(), "\"a\\\"b\\\\c\"");
    assert!(quote("a\r\nb", "mailbox").is_err());
  }

  #[tokio::test]
  async fn frames_literals_split_across_reads() {
    let (client, mut server) = tokio::io::duplex(64);
    let mut conn = Connection::new(client);
    let deadline = Deadline::after(Duration::from_secs(5));
    let writer = tokio::spawn(async move {
      server
        .write_all(b"* 1 FETCH (UID 7 BODY[] {11}\r\nhello")
        .await
        .unwrap();
      tokio::time::sleep(Duration::from_millis(10)).await;
      server.write_all(b"\r\nworld)\r\nA1 OK done\r\n").await.unwrap();
      server
    });
    let first = conn.read_response(1024, deadline, "FETCH").await.unwrap();
    assert_eq!(first, b"* 1 FETCH (UID 7 BODY[] {11}\r\nhello\r\nworld)\r\n");
    let second = conn.read_response(1024, deadline, "FETCH").await.unwrap();
    assert_eq!(second, b"A1 OK done\r\n");
    drop(writer.await.unwrap());
  }

  #[tokio::test]
  async fn refuses_oversized_literal_before_reading_it() {
    let (client, mut server) = tokio::io::duplex(1024);
    let mut conn = Connection::new(client);
    server.write_all(b"* 1 FETCH (BODY[] {999999999}\r\n").await.unwrap();
    let deadline = Deadline::after(Duration::from_secs(5));
    let err = conn.read_response(4096, deadline, "FETCH").await.unwrap_err();
    assert_eq!(err.code(), "protocol_error");
    assert!(conn.is_broken());
  }

  #[tokio::test]
  async fn refuses_deep_nesting() {
    let (client, mut server) = tokio::io::duplex(4096);
    let mut conn = Connection::new(client);
    let deep = format!("* 1 FETCH (BODYSTRUCTURE {}{})\r\n", "(".repeat(100), ")".repeat(100));
    server.write_all(deep.as_bytes()).await.unwrap();
    let deadline = Deadline::after(Duration::from_secs(5));
    assert_eq!(
      conn.read_response(1 << 20, deadline, "FETCH").await.unwrap_err().code(),
      "protocol_error"
    );
  }
}
