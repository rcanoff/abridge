use abridge_remote::read_line;
use tokio::io::{AsyncReadExt, AsyncWriteExt, duplex};

use super::*;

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
