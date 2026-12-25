mod session;

use std::collections::VecDeque;
use std::io;
use std::time::Duration;

use abridge_remote::{MAX_REQUEST, MAX_RESPONSE, continue_line, write_line};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::time::{Instant, sleep, sleep_until, timeout};

use session::{Admission, Session};

const DRAIN_LIMIT: Duration = Duration::from_secs(300);
const CLOSE_GRACE: Duration = Duration::from_secs(1);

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
    timeout(DRAIN_LIMIT, session.interrupted(&mut output)).await??;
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
    timeout(DRAIN_LIMIT, write_line(&mut output, session::CHANGED)).await??;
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

// Keep one response in flight. write_all_buf advances the cursor even when another branch
// wins select!, so the client never sees a duplicate prefix or a truncated JSON frame.
async fn deliver(output: &mut (impl AsyncWrite + Unpin), reply: &mut io::Cursor<Vec<u8>>) -> io::Result<()> {
  output.write_all_buf(reply).await?;
  output.flush().await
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
  let mut reply = io::Cursor::new(Vec::new());
  let mut busy = Vec::new();
  let mut sending = Vec::new();
  let mut sent = 0;
  let mut fin_by = None;
  let mut probing = false;
  let mut urgent = VecDeque::<(usize, Instant)>::new();
  let mut activity = Instant::now();
  let mut deliver_by = activity + DRAIN_LIMIT;
  let mut write_by = activity + DRAIN_LIMIT;
  let transfer = async {
  loop {
      // Local capacity errors wait behind any partially written reply, never behind a Mac decision.
      if reply.get_ref().is_empty() && !busy.is_empty() {
        reply = io::Cursor::new(std::mem::take(&mut busy));
        deliver_by = Instant::now() + DRAIN_LIMIT;
      }
    let delivering = !reply.get_ref().is_empty();
    let idle = session.idle() && sending.is_empty() && !delivering;
    let closing = fin_by.is_some();
    let (end, deadline) = urgent.front().copied().unwrap_or((sending.len(), fin_by.unwrap_or(write_by)));
    let wait = if probing {
      Duration::from_secs(10)
    } else if idle && !closing {
      Duration::from_secs(15)
    } else {
      DRAIN_LIMIT
    };
    tokio::select! {
      // Observe a waiting FIN before committing a new request to a dead connection.
      biased;
        // A slow stdout must not extend the half-closed Mac connection. Drop both halves and finish
        // only the reply already handed to stdout; the session reports the remaining calls interrupted.
        _ = sleep_until(activity + DRAIN_LIMIT), if closing => {
          if delivering { break; }
          return Err(io::ErrorKind::TimedOut.into());
        }
        _ = sleep_until(deadline.min(write_by)), if !sending.is_empty() => {
          if !closing && urgent.is_empty() && session.ready() { break; }
          return Err(io::ErrorKind::TimedOut.into());
        }
      result = continue_line(&mut reader, &mut response, MAX_RESPONSE), if !delivering => {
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
          response.clear();
        } else {
          session.response(&mut response)?;
          response.push(b'\n');
          reply = io::Cursor::new(std::mem::take(&mut response));
          deliver_by = Instant::now() + DRAIN_LIMIT;
        }
        if !closing {
          activity = Instant::now();
        }
      }
      result = deliver(output, &mut reply), if delivering => {
        if let Err(error) = result { reply.get_mut().clear(); return Err(error); }
        if response.is_empty() {
          response = std::mem::take(reply.get_mut());
          response.clear();
        } else {
          // A local reply can finish in the middle of reading a Mac response.
          reply.get_mut().clear();
        }
      }
      // Partial writes must not block a simultaneous reply or survive a lost transport.
      result = async {
        if sent == end { writer.flush().await.map(|()| None) }
        else { writer.write(&sending[sent..end]).await.map(Some) }
      }, if !sending.is_empty() => {
        match result {
          Err(_) | Ok(Some(0)) => break,
          Ok(Some(count)) => {
            sent += count;
            // EOF bounds inactivity, not frame size. Never move a cancellation or the write limit.
            if closing { fin_by = Some(Instant::now() + CLOSE_GRACE); }
            continue;
          }
          Ok(None) => { urgent.pop_front(); }
        }
        if sent == sending.len() {
          sending.clear();
          sent = 0;
          if closing {
            let by = (Instant::now() + CLOSE_GRACE).min(write_by);
            if tokio::time::timeout_at(by, writer.shutdown()).await?.is_err() { break; }
          }
        }
      }
      // When the peer stops reading, cancellation and stdin EOF must still close the transport.
      // The final read-ahead slot can hold a cancellation even at the count or byte limit.
      result = continue_line(input, request, MAX_REQUEST), if !closing && !probing
        && sending.len() <= 2 * MAX_REQUEST + 32 && busy.len() < MAX_REQUEST => {
        if result? {
          let cancel = match session.request(request)? {
            Admission::Busy(id) => {
              request.clear();
              serde_json::to_writer(&mut busy, &serde_json::json!({"jsonrpc":"2.0", "id":id,
                "error":{"code":-32003,"message":"Too many outstanding requests. This request was not forwarded."}}))?;
              busy.push(b'\n');
              continue;
            }
            Admission::Cancel => true,
            Admission::Forward => false,
          };
          if sending.is_empty() {
            std::mem::swap(request, &mut sending);
              write_by = Instant::now() + DRAIN_LIMIT;
          } else {
            sending.extend_from_slice(request);
            request.clear();
          }
          sending.push(b'\n');
          if cancel { urgent.push_back((sending.len(), Instant::now() + CLOSE_GRACE)); }
        } else {
          fin_by = Some(Instant::now() + CLOSE_GRACE);
          if sending.is_empty() && timeout(CLOSE_GRACE, writer.shutdown()).await?.is_err() { break; }
        }
        activity = Instant::now();
      }
        _ = sleep_until(if delivering { deliver_by } else { activity + wait }), if delivering || (!closing && session.ready()) => {
        if delivering { reply.get_mut().clear(); return Err(io::ErrorKind::TimedOut.into()); }
        if probing || !idle {
          break;
        }
        // A stopped Mac may disappear without a FIN. Probe only between calls, with stdin paused
        // until its reply, so even a client using this exact ID cannot collide with the ping.
        sending.extend_from_slice(session::PING);
        sending.push(b'\n');
        probing = true;
          write_by = Instant::now() + DRAIN_LIMIT;
        activity = Instant::now();
      }
    }
  }
    Ok(())
  }.await;
  drop(reader);
  drop(writer);
  if !reply.get_ref().is_empty() {
    // A failed remote write must not interleave interruption errors with an earlier partial reply.
    tokio::time::timeout_at(deliver_by, deliver(output, &mut reply)).await??;
  }
  if !busy.is_empty() {
    tokio::time::timeout_at(deliver_by, deliver(output, &mut io::Cursor::new(busy))).await??;
  }
  transfer?;
  Ok(match fin_by {
    Some(_) => End::Stdin,
    None => End::Disconnected,
  })
}

#[cfg(test)]
mod tests;
