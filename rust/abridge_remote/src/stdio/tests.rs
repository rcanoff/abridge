use abridge_remote::read_line;
use tokio::io::{AsyncReadExt, AsyncWriteExt, duplex};

use super::*;

mod eof;
mod reconnect;

async fn one_stream(
  input: impl AsyncRead + Unpin,
  output: impl AsyncWrite + Unpin,
  stream: impl AsyncRead + AsyncWrite + Unpin,
) -> io::Result<()> {
  bridge(input, output, stream, async || {
    panic!("cannot resume before initialization")
  })
  .await
}

#[tokio::test(start_paused = true)]
async fn cancellation_or_fin_behind_a_stalled_frame_closes_the_stream() {
  for cancel in [false, true] {
    let (stream, mut mac) = duplex(12);
    let (input, mut agent) = duplex(8192);
    agent
      .write_all(b"{\"id\":1,\"method\":\"tools/call\"}\n")
      .await
      .unwrap();
    if cancel {
      agent
        .write_all(b"{\"method\":\"notifications/cancelled\",\"params\":{\"requestId\":1}}\n")
        .await
        .unwrap();
    } else {
      agent.shutdown().await.unwrap();
    }
    let result = timeout(Duration::from_secs(3), one_stream(input, tokio::io::sink(), stream))
      .await
      .unwrap();
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
    let mut partial = Vec::new();
    mac.read_to_end(&mut partial).await.unwrap();
    assert!(!partial.ends_with(b"\n"));
  }
}

#[tokio::test(start_paused = true)]
async fn delivered_cancellation_does_not_time_out_the_following_call() {
  let (input, mut agent) = duplex(512);
  let (stream, mut mac) = duplex(8);
  let call = b"{\"id\":1,\"method\":\"tools/call\"}\n";
  let cancel = b"{\"method\":\"notifications/cancelled\",\"params\":{\"requestId\":1}}\n";
  let next = b"{\"id\":2,\"method\":\"tools/list\"}\n";
  agent
    .write_all(&[call.as_slice(), cancel, next].concat())
    .await
    .unwrap();
  let peer = async {
    let mut prefix = vec![0; call.len() + cancel.len()];
    mac.read_exact(&mut prefix).await.unwrap();
    assert_eq!(prefix, [call.as_slice(), cancel].concat());
    sleep(Duration::from_secs(2)).await;
    let mut rest = vec![0; next.len()];
    mac.read_exact(&mut rest).await.unwrap();
    assert_eq!(rest, next);
    agent.shutdown().await.unwrap();
    mac.shutdown().await.unwrap();
  };
  let (result, ()) = tokio::join!(one_stream(input, tokio::io::sink(), stream), peer);
  result.unwrap();
}

#[tokio::test(start_paused = true)]
async fn stalled_cancellation_drops_the_mac_before_draining_an_earlier_reply() {
  let (input, mut agent) = duplex(1024);
  let (output, mut responses) = duplex(4);
  let (stream, mut mac) = duplex(8);
  let first = b"{\"id\":1,\"method\":\"tools/list\"}\n";
  let reply = b"{\"id\":1,\"result\":{\"tools\":[]}}\n";
  let peer = async {
    agent.write_all(first).await.unwrap();
    mac.read_exact(&mut vec![0; first.len()]).await.unwrap();
    mac.write_all(reply).await.unwrap();
    let mut result = vec![responses.read_u8().await.unwrap()];
    agent.write_all(b"{\"id\":2,\"method\":\"tools/call\"}\n{\"method\":\"notifications/cancelled\",\"params\":{\"requestId\":2}}\n").await.unwrap();
    sleep(Duration::from_secs(2)).await;
    let mut partial = Vec::new();
    timeout(Duration::from_secs(1), mac.read_to_end(&mut partial))
      .await
      .unwrap()
      .unwrap();
    assert!(!partial.ends_with(b"\n"));
    responses.read_to_end(&mut result).await.unwrap();
    assert_eq!(result, reply);
  };
  let (result, ()) = tokio::join!(one_stream(input, output, stream), peer);
  assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
}

#[tokio::test(start_paused = true)]
async fn late_reply_after_half_close_has_its_own_output_deadline() {
  let (output, mut responses) = duplex(4);
  let (stream, mut mac) = duplex(128);
  let request = b"{\"id\":1,\"method\":\"tools/list\"}\n";
  let reply = b"{\"id\":1,\"result\":{\"tools\":[]}}\n";
  let peer = async {
    mac.read_to_end(&mut Vec::new()).await.unwrap();
    sleep(DRAIN_LIMIT - Duration::from_secs(1)).await;
    mac.write_all(reply).await.unwrap();
    mac.shutdown().await.unwrap();
    let mut result = vec![responses.read_u8().await.unwrap()];
    sleep(Duration::from_secs(2)).await;
    responses.read_to_end(&mut result).await.unwrap();
    assert_eq!(result, reply);
  };
  let (result, ()) = tokio::join!(one_stream(&request[..], output, stream), peer);
  result.unwrap();
}

#[tokio::test(start_paused = true)]
async fn slow_stdout_cannot_extend_the_remote_drain() {
  let (output, mut responses) = duplex(4);
  let (stream, mut mac) = duplex(256);
  let requests = b"{\"id\":1,\"method\":\"tools/list\"}\n{\"id\":2,\"method\":\"tools/list\"}\n";
  let first = b"{\"id\":1,\"result\":{}}\n";
  let peer = async {
    mac.read_to_end(&mut Vec::new()).await.unwrap();
    sleep(DRAIN_LIMIT - Duration::from_secs(1)).await;
    mac.write_all(first).await.unwrap();
    mac.write_all(b"{\"id\":2,\"result\":{}}\n").await.unwrap();
    let mut result = vec![responses.read_u8().await.unwrap()];
    sleep(Duration::from_secs(2)).await;
    assert_eq!(mac.write_u8(1).await.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
    responses.read_to_end(&mut result).await.unwrap();
    assert!(result.starts_with(first));
    let interrupted: serde_json::Value = serde_json::from_slice(&result[first.len()..]).unwrap();
    assert_eq!(interrupted["id"], 2);
    assert_eq!(interrupted["error"]["code"], -32002);
  };
  let (result, ()) = tokio::join!(one_stream(&requests[..], output, stream), peer);
  result.unwrap();
}

fn stall_flush(stream: tokio::io::DuplexStream) -> impl AsyncRead + AsyncWrite + Unpin {
  use std::pin::Pin;
  use std::task::{Context, Poll};

  struct Stalled(tokio::io::WriteHalf<tokio::io::DuplexStream>);
  impl AsyncWrite for Stalled {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, bytes: &[u8]) -> Poll<io::Result<usize>> {
      Pin::new(&mut self.0).poll_write(cx, bytes)
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
      Poll::Pending
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
      Pin::new(&mut self.0).poll_shutdown(cx)
    }
  }
  let (read, write) = tokio::io::split(stream);
  tokio::io::join(read, Stalled(write))
}

#[tokio::test(start_paused = true)]
async fn initialization_flush_cannot_hang_before_session_is_ready() {
  let (input, mut agent) = duplex(1024);
  let (stream, mut mac) = duplex(512);
  let init = b"{\"id\":1,\"method\":\"initialize\"}\n";
  agent.write_all(init).await.unwrap();
  let run = one_stream(input, tokio::io::sink(), stall_flush(stream));
  let error = timeout(DRAIN_LIMIT + Duration::from_secs(1), run)
    .await
    .unwrap()
    .unwrap_err();
  assert_eq!(error.kind(), io::ErrorKind::TimedOut);
  let mut received = Vec::new();
  mac.read_to_end(&mut received).await.unwrap();
  assert_eq!(received, init);
}

#[tokio::test(start_paused = true)]
async fn cancellation_interrupts_an_ordinary_flush_without_timing_out_ordinary_traffic() {
  let (input, mut agent) = duplex(1024);
  let (stream, mut mac) = duplex(512);
  let stalled = stall_flush(stream);
  let call = b"{\"id\":1,\"method\":\"tools/call\"}\n";
  let cancel = b"{\"method\":\"notifications/cancelled\",\"params\":{\"requestId\":1}}\n";
  let peer = async {
    agent.write_all(call).await.unwrap();
    mac.read_exact(&mut vec![0; call.len()]).await.unwrap();
    sleep(Duration::from_secs(2)).await;
    agent.write_all(cancel).await.unwrap();
    let mut received = Vec::new();
    timeout(Duration::from_secs(2), mac.read_to_end(&mut received))
      .await
      .unwrap()
      .unwrap();
    assert_eq!(received, cancel);
  };
  let (result, ()) = tokio::join!(one_stream(input, tokio::io::sink(), stalled), peer);
  assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
}

#[tokio::test(start_paused = true)]
async fn full_session_refuses_only_the_excess_call_and_still_forwards_cancellation_and_fin() {
  for large in [false, true] {
    let count = if large { 2 } else { 32 };
    let mut frames = String::new();
    for id in 0..count {
      let start = frames.len();
      frames.push_str(&format!(r#"{{"id":{id},"method":"tools/call"}}"#));
      if large {
        frames.push_str(&" ".repeat(MAX_REQUEST - (frames.len() - start)));
      }
      frames.push('\n');
    }
    let cancel = "{\"method\":\"notifications/cancelled\",\"params\":{\"requestId\":1}}\n";
    let input = format!("{frames}{{\"id\":99,\"method\":\"tools/call\"}}\n{cancel}");
    frames.push_str(cancel);
    let (stream, mut mac) = duplex(8192);
    let peer = async {
      let mut requests = String::new();
      mac.read_to_string(&mut requests).await.unwrap();
      assert_eq!(requests.len(), frames.len());
      assert!(requests == frames);
      for id in 0..count {
        mac
          .write_all(format!("{{\"id\":{id},\"result\":{{}}}}\n").as_bytes())
          .await
          .unwrap();
      }
      mac.shutdown().await.unwrap();
    };
    let mut stdout = Vec::new();
    let flow = async { tokio::join!(one_stream(input.as_bytes(), &mut stdout, stream), peer) };
    let (result, ()) = timeout(Duration::from_secs(5), flow).await.unwrap();
    result.unwrap();
    let replies: Vec<serde_json::Value> = serde_json::Deserializer::from_slice(&stdout)
      .into_iter()
      .map(Result::unwrap)
      .collect();
    assert_eq!(replies.len(), count + 1);
    assert_eq!(replies[0]["id"], 99);
    assert_eq!(replies[0]["error"]["code"], -32003);
    for (id, reply) in replies[1..].iter().enumerate() {
      assert_eq!(reply["id"], id);
      assert!(reply["result"].is_object());
    }
  }
}

#[tokio::test(start_paused = true)]
async fn drains_after_stdin_eof_without_replay() {
  let requests = b"{\"method\":\"notifications/initialized\"}\n{ \"id\":12,\"method\":\"tools/list\" }\n";
  let response = b"{\"id\":12, \"result\":{}}\n";
  let (stream, mut server) = duplex(7);
  let mut stdout = Vec::new();
  let peer = async {
    let mut received = Vec::new();
    server.read_to_end(&mut received).await.unwrap();
    assert_eq!(received, requests);
    server.write_all(response).await.unwrap();
    server.shutdown().await.unwrap();
  };
  let (result, ()) = tokio::join!(one_stream(&requests[..], &mut stdout, stream), peer);
  result.unwrap();
  assert_eq!(stdout, response);
}

#[tokio::test(start_paused = true)]
async fn remote_eof_cancels_idle_stdin() {
  let (stream, mut server) = duplex(8);
  let (input, _still_open) = duplex(8);
  let mut stdout = Vec::new();
  let peer = async {
    server.write_all(b"{\"id\":1}\n").await.unwrap();
    server.shutdown().await.unwrap();
  };
  let transfer = timeout(Duration::from_secs(1), one_stream(input, &mut stdout, stream));
  let (result, ()) = tokio::join!(transfer, peer);
  result.unwrap().unwrap();
  assert_eq!(stdout, b"{\"id\":1}\n");
}

#[tokio::test(start_paused = true)]
async fn backpressure_in_one_direction_does_not_block_the_other() {
  let (stream, mut server) = duplex(2);
  let message = b"{\"id\":1}\n";
  let mut stdout = Vec::new();
  let peer = async {
    server.write_all(message).await.unwrap();
    let mut received = Vec::new();
    server.read_to_end(&mut received).await.unwrap();
    assert_eq!(received, message);
    server.shutdown().await.unwrap();
  };
  let transfer = async { tokio::join!(one_stream(&message[..], &mut stdout, stream), peer) };
  let (result, ()) = timeout(Duration::from_secs(1), transfer).await.unwrap();
  result.unwrap();
  assert_eq!(stdout, message);
}

#[tokio::test(start_paused = true)]
async fn full_stdout_does_not_block_the_next_request() {
  let (input, mut agent) = duplex(4);
  let (output, mut replies) = duplex(4);
  let (stream, mut server) = duplex(128);
  let first = b"{\"id\":1,\"method\":\"tools/list\"}\n";
  let second = b"{\"id\":2,\"method\":\"tools/list\"}\n";
  let response = b"{\"id\":1,\"result\":{\"tools\":[]}}\n";
  let next = b"{\"id\":2,\"result\":{\"tools\":[]}}\n";
  let exercise = async {
    let mut request = vec![0; first.len()];
    agent.write_all(first).await.unwrap();
    server.read_exact(&mut request).await.unwrap();
    assert_eq!(request, first);
    server.write_all(response).await.unwrap();
    // The first reply has begun, but the client will not drain it until its next request is sent.
    let mut received = vec![replies.read_u8().await.unwrap()];
    agent.write_all(second).await.unwrap();
    server.read_exact(&mut request).await.unwrap();
    assert_eq!(request, second);
    agent.shutdown().await.unwrap();
    server.write_all(next).await.unwrap();
    server.shutdown().await.unwrap();
    replies.read_to_end(&mut received).await.unwrap();
    assert_eq!(received, [response.as_slice(), next].concat());
  };
  let run = async { tokio::join!(one_stream(input, output, stream), exercise) };
  let (result, ()) = timeout(Duration::from_secs(1), run).await.unwrap();
  result.unwrap();
}

#[tokio::test]
async fn bad_frames_never_reach_the_other_side() {
  for invalid in [
    &b"{}"[..],
    b"Bearer private-data\n",
    b"{bad}\n",
    b"{}{}\n",
    b"[]\n",
    b"{\"method\":\"initialize\",\"method\":\"tools/call\"}\n",
    &[b"{".as_slice(), &vec![b' '; MAX_REQUEST], b"}\n"].concat(),
  ] {
    let mut output = Vec::new();
    let (stream, mut peer) = duplex(64);
    let error = one_stream(invalid, tokio::io::sink(), stream).await.unwrap_err();
    peer.read_to_end(&mut output).await.unwrap();
    assert!(output.is_empty());
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
  }
}
