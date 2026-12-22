use std::io::ErrorKind;

use abridge_remote::{peer_id, read_line, write_line};
use tailcat_rust::PeerKey;
use tokio::io::BufReader;

#[tokio::test]
async fn boundaries_do_not_merge_or_split_messages() {
  let mut source = BufReader::with_capacity(2, &b"abc\r\ndef\n\n"[..]);
  let mut line = Vec::new();
  let mut destination = Vec::new();
  while read_line(&mut source, &mut line, 3).await.unwrap() {
    write_line(&mut destination, &line).await.unwrap();
  }
  assert_eq!(destination, b"abc\ndef\n\n");
}

#[tokio::test]
async fn incomplete_or_oversized_input_is_never_delivered() {
  for bytes in [&b"abc"[..], b"abcd\n", b"ab\rc\n", b"abcdefghi"] {
    let mut line = Vec::new();
    let error = read_line(&mut &*bytes, &mut line, 3).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidData);
    assert!(line.len() <= 5);
  }
}

#[test]
fn peer_ids_preserve_leading_zeroes_and_the_entire_key() {
  let mut key = [0; 32];
  key[31] = 0xfe;
  assert_eq!(
    peer_id(PeerKey::from_bytes(key).unwrap()),
    format!("{}fe", "0".repeat(62))
  );
}
