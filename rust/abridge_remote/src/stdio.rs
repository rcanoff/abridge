mod session;

use std::io;
use std::time::Duration;

use abridge_remote::{MAX_REQUEST, MAX_RESPONSE, continue_line, write_line};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::time::{Instant, sleep, sleep_until, timeout};

use session::Session;

pub(super) async fn bridge<S: AsyncRead + AsyncWrite + Unpin>(
  input: impl AsyncRead + Unpin,
  mut output: impl AsyncWrite + Unpin,
  mut stream: S,
  mut dial: impl AsyncFnMut() -> io::Result<S>,
) -> io::Result<()> {
  let mut input = BufReader::new(input);
  let mut request = Vec::new();
  let mut session = Session::default();
  loop {
    let end = exchange(&mut input, &mut request, &mut output, stream, &mut session).await?;
    session.interrupted(&mut output).await?;
    if matches!(end, End::Stdin) || !session.ready() {
      return Ok(());
    }
    let reconnect = timeout(Duration::from_secs(45), reconnect(&mut session, &mut dial));
    tokio::pin!(reconnect);
    // Keep at most the existing read-ahead. Anything already submitted died with its stream.
    stream = tokio::select! {
      result = &mut reconnect => result??,
      bytes = input.fill_buf() => {
        if bytes?.is_empty() {
          return if request.is_empty() { Ok(()) } else { Err(io::ErrorKind::InvalidData.into()) };
        }
        reconnect.await??
      }
    };
    write_line(&mut output, session::CHANGED).await?;
  }
}

async fn reconnect<S: AsyncRead + AsyncWrite + Unpin>(
  session: &mut Session,
  dial: &mut impl AsyncFnMut() -> io::Result<S>,
) -> io::Result<S> {
  let mut delay = Duration::from_millis(250);
  loop {
    sleep(delay).await;
    let attempt = async {
      let mut stream = dial().await?;
      session.resume(&mut stream).await?;
      Ok::<_, io::Error>(stream)
    };
    match timeout(Duration::from_secs(15), attempt).await {
      Ok(Ok(stream)) => return Ok(stream),
      Ok(Err(error))
        if matches!(
          error.kind(),
          io::ErrorKind::InvalidData | io::ErrorKind::PermissionDenied
        ) =>
      {
        return Err(error);
      }
      _ => delay = (delay * 2).min(Duration::from_secs(4)),
    }
  }
}

enum End {
  Stdin,
  Disconnected,
}

async fn exchange(
  input: &mut BufReader<impl AsyncRead + Unpin>,
  request: &mut Vec<u8>,
  output: &mut (impl AsyncWrite + Unpin),
  stream: impl AsyncRead + AsyncWrite + Unpin,
  session: &mut Session,
) -> io::Result<End> {
  let (reader, mut writer) = tokio::io::split(stream);
  let mut reader = BufReader::new(reader);
  let mut response = Vec::new();
  let mut sending = Vec::new();
  let mut sent = 0;
  let mut closing = false;
  let mut probing = false;
  let mut activity = Instant::now();
  loop {
    let idle = session.idle() && sending.is_empty();
    let wait = if probing {
      10
    } else if idle && !closing {
      15
    } else {
      300
    };
    tokio::select! {
      // Observe a waiting FIN before committing a new request to a dead connection.
      biased;
      result = continue_line(&mut reader, &mut response, MAX_RESPONSE) => {
        match result {
          Ok(true) => {}
          Err(error) if !session.ready() => return Err(error),
          Ok(false) | Err(_) => break,
        }
        if probing {
          if !session::is_pong(&response)? {
            return Err(io::ErrorKind::InvalidData.into());
          }
          probing = false;
        } else {
          session.response(&mut response)?;
          write_line(output, &response).await?;
        }
        response.clear();
        if !closing {
          activity = Instant::now();
        }
      }
      result = continue_line(input, request, MAX_REQUEST),
        if !closing && !probing && sending.is_empty() && session.has_capacity() => {
        if result? {
          session.request(request)?;
          std::mem::swap(request, &mut sending);
          sending.push(b'\n');
        } else {
          // A pipe can close with replies outstanding. Send FIN, then drain without reconnecting.
          closing = true;
          if writer.shutdown().await.is_err() {
            break;
          }
        }
        activity = Instant::now();
      }
      // Partial writes must not block a simultaneous reply or survive a lost transport.
      result = writer.write(&sending[sent..]), if !sending.is_empty() => {
        let Ok(count) = result else { break };
        if count == 0 {
          break;
        }
        sent += count;
        if sent == sending.len() {
          if writer.flush().await.is_err() {
            break;
          }
          sending.clear();
          sent = 0;
        }
      }
      _ = sleep_until(activity + Duration::from_secs(wait)), if closing || session.ready() => {
        if closing {
          return Err(io::ErrorKind::TimedOut.into());
        }
        if probing || !idle {
          break;
        }
        // A stopped Mac may disappear without a FIN. Probe only between calls, with stdin paused
        // until its reply, so even a client using this exact ID cannot collide with the ping.
        sending.extend_from_slice(session::PING);
        sending.push(b'\n');
        probing = true;
        activity = Instant::now();
      }
    }
  }
  Ok(if closing { End::Stdin } else { End::Disconnected })
}

#[cfg(test)]
mod tests;
