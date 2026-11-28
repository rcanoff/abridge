//! A scripted line-protocol server on one half of a duplex stream. Each step either sends bytes,
//! expects one client line (exact or by prefix), expects raw bytes (literals), or pauses. The
//! join handle yields everything the client wrote, or the first mismatch.

use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, DuplexStream};
use tokio::task::JoinHandle;

pub(crate) enum Step {
  /// Server sends these bytes verbatim.
  Send(String),
  /// Client must send exactly this line (CRLF stripped).
  Expect(String),
  /// Client must send a line starting with this.
  ExpectPrefix(String),
  /// Client must send exactly these bytes (a literal payload).
  ExpectBytes(Vec<u8>),
  /// Server waits.
  Pause(Duration),
  /// Server waits until the client closes or the test ends.
  Hold,
}

pub(crate) fn send(text: &str) -> Step {
  Step::Send(text.replace('\n', "\r\n"))
}

pub(crate) fn expect(line: &str) -> Step {
  Step::Expect(line.to_owned())
}

pub(crate) fn expect_prefix(prefix: &str) -> Step {
  Step::ExpectPrefix(prefix.to_owned())
}

pub(crate) type Transcript = JoinHandle<Result<String, String>>;

/// Starts the script; returns the client's stream and the server task.
pub(crate) fn serve(steps: Vec<Step>) -> (DuplexStream, Transcript) {
  let (client, server) = tokio::io::duplex(1 << 20);
  let task = tokio::spawn(async move {
    let (read, mut write) = tokio::io::split(server);
    let mut reader = BufReader::new(read);
    let mut transcript = String::new();
    for (index, step) in steps.into_iter().enumerate() {
      match step {
        Step::Send(bytes) => write
          .write_all(bytes.as_bytes())
          .await
          .map_err(|e| format!("step {index}: {e}"))?,
        Step::Expect(wanted) => {
          let line = read_line(&mut reader, index).await?;
          transcript.push_str(&line);
          transcript.push('\n');
          if line != wanted {
            return Err(format!("step {index}: expected {wanted:?}, got {line:?}"));
          }
        }
        Step::ExpectPrefix(wanted) => {
          let line = read_line(&mut reader, index).await?;
          transcript.push_str(&line);
          transcript.push('\n');
          if !line.starts_with(&wanted) {
            return Err(format!("step {index}: expected prefix {wanted:?}, got {line:?}"));
          }
        }
        Step::ExpectBytes(wanted) => {
          let mut got = vec![0u8; wanted.len()];
          reader
            .read_exact(&mut got)
            .await
            .map_err(|e| format!("step {index}: {e}"))?;
          transcript.push_str(&String::from_utf8_lossy(&got));
          if got != wanted {
            return Err(format!(
              "step {index}: expected bytes {:?}, got {:?}",
              String::from_utf8_lossy(&wanted),
              String::from_utf8_lossy(&got)
            ));
          }
        }
        Step::Pause(duration) => tokio::time::sleep(duration).await,
        Step::Hold => {
          let mut sink = Vec::new();
          let _ = reader.read_to_end(&mut sink).await;
          transcript.push_str(&String::from_utf8_lossy(&sink));
        }
      }
    }
    Ok(transcript)
  });
  (client, task)
}

async fn read_line(reader: &mut BufReader<tokio::io::ReadHalf<DuplexStream>>, index: usize) -> Result<String, String> {
  let mut line = String::new();
  let read = reader
    .read_line(&mut line)
    .await
    .map_err(|e| format!("step {index}: {e}"))?;
  if read == 0 {
    return Err(format!("step {index}: client closed the connection"));
  }
  Ok(line.trim_end_matches(['\r', '\n']).to_owned())
}
