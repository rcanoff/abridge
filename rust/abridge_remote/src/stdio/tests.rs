use tokio::io::{AsyncReadExt, AsyncWriteExt, duplex};

use super::*;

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
  let (result, ()) = tokio::join!(bridge(&requests[..], &mut stdout, stream), peer);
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
  let transfer = timeout(Duration::from_secs(1), bridge(input, &mut stdout, stream));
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
  let transfer = async { tokio::join!(bridge(&message[..], &mut stdout, stream), peer) };
  let (result, ()) = timeout(Duration::from_secs(1), transfer).await.unwrap();
  result.unwrap();
  assert_eq!(stdout, message);
}

#[tokio::test]
async fn bad_frames_never_reach_the_other_side() {
  for (invalid, limit) in [
    (&b"{}"[..], 64),
    (b"Bearer private-data\n", 64),
    (b"{bad}\n", 64),
    (b"{}{}\n", 64),
    (b"{  }\n", 3),
  ] {
    let mut output = Vec::new();
    let error = transfer(invalid, &mut output, limit).await.unwrap_err();
    assert!(output.is_empty());
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
  }
}
