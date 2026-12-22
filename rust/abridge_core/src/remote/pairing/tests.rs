use std::{sync::Arc, time::Duration};

use tokio::{
  io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, DuplexStream, duplex},
  time::timeout,
};

use super::{Phase, RemoteHost, RemotePairing};

const PEER: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const LIMIT: Duration = Duration::from_secs(2);

fn invite(lifetime: Duration) -> (Arc<RemotePairing>, BufReader<DuplexStream>) {
  let (client, stream) = duplex(256);
  let pairing = RemotePairing::new();
  let session = pairing.session.clone();
  session
    .publish(Phase::Inviting("invitation".to_owned().into()))
    .unwrap();
  tokio::spawn(async move {
    let host = RemoteHost {
      secret: vec![42; 64].into(),
      region_id: 7,
    };
    let exchange = session.exchange(stream, PEER.to_owned(), host, "permanent");
    if let Some(done) = session.supervise(lifetime, exchange).await {
      let _ = done.send(());
    }
  });
  (pairing, BufReader::new(client))
}

async fn claim() -> (Arc<RemotePairing>, BufReader<DuplexStream>) {
  let (pairing, mut client) = invite(LIMIT);
  assert_eq!(pairing.snapshot().invitation.as_deref(), Some("invitation"));
  assert!(pairing.approve(PEER.to_owned()).await.is_err());
  client.write_all(b"ABRIDGE-PAIR/1\n").await.unwrap();
  timeout(LIMIT, async {
    while pairing.snapshot().peer_key.is_none() {
      assert!(!pairing.snapshot().failed);
      tokio::task::yield_now().await;
    }
  })
  .await
  .unwrap();
  let status = pairing.snapshot();
  assert!(status.invitation.is_none());
  assert_eq!(status.peer_key.as_deref(), Some(PEER));
  (pairing, client)
}

async fn remaining(mut client: BufReader<DuplexStream>) -> Vec<u8> {
  let mut bytes = Vec::new();
  timeout(LIMIT, client.read_to_end(&mut bytes)).await.unwrap().unwrap();
  bytes
}

async fn address(client: &mut BufReader<DuplexStream>) {
  let mut line = String::new();
  client.read_line(&mut line).await.unwrap();
  assert_eq!(line, "permanent\n");
}

#[tokio::test]
async fn approval_and_confirmation_are_separate_and_single_use() {
  let (pairing, mut client) = claim().await;
  assert!(pairing.finish().await.is_err());
  let (host, ()) = tokio::join!(pairing.approve(PEER.to_owned()), async {
    address(&mut client).await;
    assert!(pairing.finish().await.is_err());
    assert!(pairing.approve(PEER.to_owned()).await.is_err());
    client.write_all(b"SAVED\n").await.unwrap();
  });
  let host = host.unwrap();
  assert_eq!(host.region_id, 7);
  assert!(host.secret == vec![42; 64].into());
  assert!(pairing.approve(PEER.to_owned()).await.is_err());
  tokio::select! {
    biased;
    _ = client.fill_buf() => panic!("confirmed before persistence"),
    _ = std::future::ready(()) => {}
  }
  pairing.finish().await.unwrap();
  assert_eq!(remaining(client).await, b"PAIRED\n");
  assert!(pairing.finish().await.is_err());
}

#[tokio::test]
async fn matching_display_prefix_is_not_approval() {
  let (pairing, client) = claim().await;
  let wrong = format!("{}0", &PEER[..63]);
  assert!(pairing.approve(wrong).await.is_err());
  assert!(pairing.approve(PEER.to_owned()).await.is_err());
  assert!(remaining(client).await.is_empty());
  assert!(pairing.snapshot().failed);
}

#[tokio::test]
async fn cancellation_interrupts_pending_save() {
  let (pairing, mut client) = claim().await;
  let (result, ()) = tokio::join!(pairing.approve(PEER.to_owned()), async {
    address(&mut client).await;
    pairing.cancel();
    pairing.cancel();
  });
  assert!(result.is_err());
  assert!(pairing.finish().await.is_err());
  assert!(remaining(client).await.is_empty());
}

#[tokio::test]
async fn dropping_sheet_closes_claim_without_disclosing_address() {
  let (pairing, client) = claim().await;
  drop(pairing);
  assert!(remaining(client).await.is_empty());
}

#[tokio::test]
async fn expiry_withdraws_invitation_and_closes_stream() {
  let (pairing, client) = invite(Duration::from_millis(10));
  assert!(remaining(client).await.is_empty());
  let status = pairing.snapshot();
  assert!(status.failed && status.invitation.is_none() && status.peer_key.is_none());
  assert!(pairing.approve(PEER.to_owned()).await.is_err());
}

#[tokio::test]
async fn malformed_truncated_and_pipelined_claims_fail_closed() {
  for input in [
    "{}\n",
    "ABRIDGE-PAIR/1",
    "ABRIDGE-PAIR/1 with self-asserted key\n",
    "ABRIDGE-PAIR/1\nSAVED\n",
  ] {
    let (pairing, mut client) = invite(LIMIT);
    client.write_all(input.as_bytes()).await.unwrap();
    client.shutdown().await.unwrap();
    assert!(remaining(client).await.is_empty());
    assert!(pairing.snapshot().failed);
    assert!(pairing.approve(PEER.to_owned()).await.is_err());
  }
}

#[tokio::test]
async fn replayed_hello_is_not_a_save_receipt() {
  let (pairing, mut client) = claim().await;
  let (result, ()) = tokio::join!(pairing.approve(PEER.to_owned()), async {
    address(&mut client).await;
    client.write_all(b"ABRIDGE-PAIR/1\n").await.unwrap();
  });
  assert!(result.is_err());
  assert!(pairing.finish().await.is_err());
  assert!(remaining(client).await.is_empty());
}
