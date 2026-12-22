//! Protocol shared by the embedded Mac listener and the agent-side MCP stdio connector.

use std::io;
use tailcat_rust::PeerKey;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt};

// These are virtual ports on separate Tailcat identities, not host TCP listeners.
pub const PAIR_PORT: u16 = 3021;
pub const MCP_PORT: u16 = 3020;
pub const PAIR_HELLO: &[u8] = b"ABRIDGE-PAIR/1\n";
pub const SAVED: &[u8] = b"SAVED\n";
pub const PAIRED: &[u8] = b"PAIRED\n";
pub const MAX_ADDRESS: usize = 4096;
// Match the local HTTP body limit. Responses may include base64 attachments.
pub const MAX_REQUEST: usize = 2 * 1024 * 1024;
pub const MAX_RESPONSE: usize = 128 * 1024 * 1024;

pub fn peer_id(key: PeerKey) -> String {
  hex::encode(key.to_bytes())
}

/// One complete line, without the delimiter. Partial input must never become a tool call on disconnect.
pub async fn read_line(reader: &mut (impl AsyncBufRead + Unpin), line: &mut Vec<u8>, limit: usize) -> io::Result<bool> {
  line.clear();
  continue_line(reader, line, limit).await
}

/// Cancel-safe variant for a duplex pump. Keep the partial line across polls and clear it after delivery.
pub async fn continue_line(
  reader: &mut (impl AsyncBufRead + Unpin),
  line: &mut Vec<u8>,
  limit: usize,
) -> io::Result<bool> {
  if reader
    .take(limit.saturating_add(2).saturating_sub(line.len()) as u64)
    .read_until(b'\n', line)
    .await?
    == 0
    && line.is_empty()
  {
    return Ok(false);
  }
  if line.pop() != Some(b'\n') {
    return Err(io::ErrorKind::InvalidData.into());
  }
  if line.last() == Some(&b'\r') {
    line.pop();
  }
  if line.len() > limit {
    return Err(io::ErrorKind::InvalidData.into());
  }
  Ok(true)
}

pub async fn write_line(writer: &mut (impl AsyncWrite + Unpin), line: &[u8]) -> io::Result<()> {
  writer.write_all(line).await?;
  writer.write_all(b"\n").await?;
  writer.flush().await
}
