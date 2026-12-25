use super::*;

const CALL: &[u8] = b"{\"id\":1,\"method\":\"tools/call\"}\n";
const CANCEL: &[u8] = b"{\"method\":\"notifications/cancelled\",\"params\":{\"requestId\":1}}\n";
const STEP: Duration = Duration::from_millis(350);

#[tokio::test(start_paused = true)]
async fn slow_final_request_drains_once_after_an_earlier_cancellation_flushes() {
  let next = b"{\"id\":2,\"method\":\"ping\"}\n";
  let requests = [CALL, CANCEL, next].concat();
  let replies = b"{\"id\":1,\"error\":{}}\n{\"id\":2,\"result\":{}}\n";
  let (stream, mut mac) = duplex(4);
  let mut output = Vec::new();
  let peer = async {
    let mut received = vec![0; CALL.len() + CANCEL.len()];
    mac.read_exact(&mut received).await.unwrap();
    loop {
      sleep(STEP).await;
      let mut chunk = [0; 4];
      let n = mac.read(&mut chunk).await.unwrap();
      if n == 0 {
        break;
      }
      received.extend_from_slice(&chunk[..n]);
    }
    assert_eq!(received, requests);
    mac.write_all(replies).await.unwrap();
    mac.shutdown().await.unwrap();
  };
  let (result, ()) = tokio::join!(one_stream(&requests[..], &mut output, stream), peer);
  result.unwrap();
  assert_eq!(output, replies);
}

async fn expect_timeout(input: impl AsyncRead + Unpin, stream: impl AsyncRead + AsyncWrite + Unpin, after: Duration) {
  let start = Instant::now();
  let error = one_stream(input, tokio::io::sink(), stream).await.unwrap_err();
  assert_eq!(error.kind(), io::ErrorKind::TimedOut);
  assert!((after..after + Duration::from_millis(50)).contains(&start.elapsed()));
}

#[tokio::test(start_paused = true)]
async fn progress_then_stall_expires_one_second_after_the_last_write() {
  let (stream, mut mac) = duplex(1);
  let peer = async {
    for _ in 0..3 {
      sleep(STEP).await;
      mac.read_u8().await.unwrap();
    }
  };
  tokio::join!(expect_timeout(CALL, stream, 3 * STEP + Duration::from_secs(1)), peer);
}

#[tokio::test(start_paused = true)]
async fn progress_and_later_eof_do_not_postpone_cancellation() {
  let (input, mut agent) = duplex(128);
  agent.write_all(&[CALL, CANCEL].concat()).await.unwrap();
  let (stream, mut mac) = duplex(1);
  let peer = async {
    sleep(STEP).await;
    mac.read_u8().await.unwrap();
    agent.shutdown().await.unwrap();
    sleep(STEP).await;
    mac.read_u8().await.unwrap();
  };
  tokio::join!(expect_timeout(input, stream, Duration::from_secs(1)), peer);
}

#[tokio::test(start_paused = true)]
async fn eof_still_bounds_a_stalled_flush() {
  let (stream, _mac) = duplex(128);
  expect_timeout(CALL, stall_flush(stream), Duration::from_secs(1)).await;
}

#[tokio::test(start_paused = true)]
async fn steady_writes_cannot_extend_the_absolute_deadline() {
  let (input, mut agent) = duplex(2048);
  agent.write_all(&[b' '; 1024]).await.unwrap();
  agent.write_all(CALL).await.unwrap();
  let (stream, mut mac) = duplex(1);
  let peer = async {
    // Start the drain later, so only the original write limit can expire first.
    sleep(Duration::from_secs(2)).await;
    agent.shutdown().await.unwrap();
    loop {
      sleep(Duration::from_millis(500)).await;
      if mac.read_u8().await.is_err() {
        break;
      }
    }
  };
  tokio::join!(expect_timeout(input, stream, DRAIN_LIMIT), peer);
}
