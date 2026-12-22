use std::io;
use std::time::Duration;

use abridge_remote::{MAX_REQUEST, MAX_RESPONSE, read_line, write_line};
use serde::de::IgnoredAny;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::time::timeout;

pub(super) async fn bridge(
  input: impl AsyncRead + Unpin,
  output: impl AsyncWrite + Unpin,
  stream: impl AsyncRead + AsyncWrite + Unpin,
) -> io::Result<()> {
  let (reader, mut writer) = tokio::io::split(stream);
  let responses = transfer(reader, output, MAX_RESPONSE);
  tokio::pin!(responses);
  tokio::select! {
    result = &mut responses => result,
    result = transfer(input, &mut writer, MAX_REQUEST) => {
      result?;
      // EOF on a pipe does not cancel already submitted requests. Send FIN and drain replies.
      writer.shutdown().await?;
      timeout(Duration::from_secs(300), responses).await?
    }
  }
}

async fn transfer(input: impl AsyncRead + Unpin, mut output: impl AsyncWrite + Unpin, limit: usize) -> io::Result<()> {
  let mut reader = BufReader::new(input);
  let mut line = Vec::new();
  while read_line(&mut reader, &mut line, limit).await? {
    // Validate without building a second copy of large attachment responses or rewriting JSON-RPC IDs.
    let text = str::from_utf8(&line).map_err(|_| io::ErrorKind::InvalidData)?;
    if !text.trim_start().starts_with('{') || serde_json::from_str::<IgnoredAny>(text).is_err() {
      return Err(io::ErrorKind::InvalidData.into());
    }
    write_line(&mut output, &line).await?;
  }
  Ok(())
}

#[cfg(test)]
mod tests;
