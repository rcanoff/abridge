use std::fs;
use std::os::unix::fs::PermissionsExt;

use tailcat_rust::{Address, Identity};
use tempfile::tempdir;
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, duplex};

use super::*;

// Synthetic classic CBOR addresses: distinct node keys, discovery key, PSK, and map region 1.
fn address(first_key_byte: &str, suffix: &str) -> String {
  format!(
    "tcpGFwWCA{first_key_byte}{}AWFrWCAC{}AmFxWCAD{}{suffix}",
    "AQEB".repeat(10),
    "AgIC".repeat(10),
    "AwMD".repeat(10)
  )
}

fn invitation() -> Address {
  Address::parse(&address("B", "A2FpAQ")).unwrap()
}

pub(super) fn permanent() -> String {
  address("E", "A2FpAQ")
}

#[test]
fn rejects_untrusted_destinations_and_unprotected_invites() {
  let embedded = address("B", "A2FygaFhToGhYWhpbG9jYWxob3N0");
  assert!(Address::parse(&embedded).unwrap().embedded_region().is_some());
  let no_psk = format!("tco2FwWCAB{}AWFrWCAC{}AmFpAQ", "AQEB".repeat(10), "AgIC".repeat(10));
  assert!(!Address::parse_allowing_no_psk(&no_psk).unwrap().has_psk());
  for input in [
    embedded,
    no_psk,
    "Bearer private-data".into(),
    "x".repeat(MAX_ADDRESS + 1),
  ] {
    assert!(parse_address(input.as_bytes()).is_none());
  }
}

#[test]
fn pipe_accepts_one_bounded_invitation() {
  let input = invitation().encode();
  for suffix in ["", "\n", "\r\n"] {
    assert_eq!(
      pair::from_pipe(format!("{input}{suffix}").as_bytes()).unwrap(),
      invitation()
    );
  }
  let oversized = vec![b'x'; MAX_ADDRESS * 4];
  let mut input = &oversized[..];
  assert!(pair::from_pipe(&mut input).is_err());
  assert!(input.len() >= oversized.len() - MAX_ADDRESS - 2);
}

async fn offer(server: &mut DuplexStream, address: &str) {
  let mut hello = [0; b"ABRIDGE-PAIR/1\n".len()];
  server.read_exact(&mut hello).await.unwrap();
  assert_eq!(&hello, b"ABRIDGE-PAIR/1\n");
  server.write_all(address.as_bytes()).await.unwrap();
  server.write_all(b"\n").await.unwrap();
}

async fn wait_saved(server: &mut DuplexStream) {
  let mut saved = [0; 6];
  server.read_exact(&mut saved).await.unwrap();
  assert_eq!(&saved, b"SAVED\n");
  assert_eq!(
    server.read(&mut [0]).await.unwrap(),
    0,
    "connector must finish its write half"
  );
}

#[tokio::test(start_paused = true)]
async fn saves_claiming_identity_before_acknowledgement() {
  let home = tempdir().unwrap();
  let profile = Profile::at(home.path(), "test").unwrap();
  let identity = Identity::generate();
  let (client, mut server) = duplex(16);
  let peer = async {
    offer(&mut server, &permanent()).await;
    wait_saved(&mut server).await;
    let path = home.path().join(".abridge-connect/.test.pending");
    assert!(!home.path().join(".abridge-connect/test.key").exists());
    let mode = |p| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(path.parent().unwrap()), 0o700);
    assert_eq!(mode(&path), 0o600);
    assert_eq!(&fs::read(path).unwrap()[..32], &identity.export_secret());
    server.write_all(b"PAIRED\n").await.unwrap();
    server.shutdown().await.unwrap();
  };
  let (result, ()) = tokio::join!(
    pair::exchange(client, &profile, &identity, invitation().peer_key()),
    peer
  );
  result.unwrap();
  let (stored, address, _lease) = profile.load().unwrap();
  assert_eq!(stored.public_key(), identity.public_key());
  assert_eq!(address, Address::parse(&permanent()).unwrap());
}

#[tokio::test(start_paused = true)]
async fn rejects_invitation_reuse_and_non_addresses() {
  let home = tempdir().unwrap();
  let profile = Profile::at(home.path(), "test").unwrap();
  let identity = Identity::generate();
  for invalid in [invitation().encode(), address("B", "A2FpAg"), "not-a-server".into()] {
    let (client, mut server) = duplex(512);
    let peer = async {
      offer(&mut server, &invalid).await;
      assert_eq!(server.read(&mut [0]).await.unwrap(), 0);
    };
    let (result, ()) = tokio::join!(
      pair::exchange(client, &profile, &identity, invitation().peer_key()),
      peer
    );
    assert!(result.is_err());
    profile.ensure_new().unwrap();
  }
}

#[tokio::test(start_paused = true)]
async fn rolls_back_unconfirmed_credentials() {
  let home = tempdir().unwrap();
  let profile = Profile::at(home.path(), "test").unwrap();
  let identity = Identity::generate();
  for reply in [
    Some(&b"PAIRED"[..]),
    Some(&b"NO\n"[..]),
    Some(&b"PAIRED\nextra"[..]),
    None,
  ] {
    let (client, mut server) = duplex(512);
    let peer = async {
      offer(&mut server, &permanent()).await;
      wait_saved(&mut server).await;
      if let Some(reply) = reply {
        server.write_all(reply).await.unwrap();
        server.shutdown().await.unwrap();
      }
    };
    let (result, ()) = tokio::join!(
      pair::exchange(client, &profile, &identity, invitation().peer_key()),
      peer
    );
    assert!(result.is_err());
    profile.ensure_new().unwrap();
  }
}

#[tokio::test(start_paused = true)]
async fn approval_expires() {
  let home = tempdir().unwrap();
  let profile = Profile::at(home.path(), "test").unwrap();
  let (client, _server) = duplex(64);
  let start = tokio::time::Instant::now();
  let result = pair::exchange(client, &profile, &Identity::generate(), invitation().peer_key()).await;
  assert!(result.is_err());
  assert!((Duration::from_secs(300)..Duration::from_secs(301)).contains(&start.elapsed()));
  profile.ensure_new().unwrap();
}
