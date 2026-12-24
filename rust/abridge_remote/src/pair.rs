use std::ffi::OsStr;
use std::io::{self, BufRead, IsTerminal, Read};
use std::os::unix::ffi::OsStringExt;
use std::time::Duration;

use abridge_remote::{MAX_ADDRESS, PAIR_HELLO, PAIRED, SAVED, read_line};
use tailcat_rust::{Address, Identity, PeerKey};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::time::timeout;
use zeroize::Zeroizing;

use crate::{Error, Profile, parse_address};

const DEFAULT_FIELD: &str = "ABRIDGE_INVITATION";

/// The field a `--from-env` option selects. Only invitation fields are readable, never arbitrary variables.
pub(super) fn environment_field(option: &OsStr) -> Option<&str> {
  if option == "--from-env" {
    return Some(DEFAULT_FIELD);
  }
  let field = option.to_str()?.strip_prefix("--from-env=")?;
  let suffix = field.strip_prefix("ABRIDGE_INVITATION_")?;
  ((1..=32).contains(&suffix.len()) && suffix.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()))
    .then_some(field)
}

pub(super) fn from_environment(field: &str) -> Result<Address, Error> {
  let value = std::env::var_os(field)
    .filter(|value| !value.is_empty())
    .ok_or(if field == DEFAULT_FIELD {
      Error::MissingInvitation
    } else {
      Error::MissingField
    })?;
  let bytes = Zeroizing::new(value.into_vec());
  parse_address(&bytes).ok_or(Error::Invitation)
}

pub(super) fn invitation() -> Result<Address, Error> {
  let stdin = io::stdin();
  if !stdin.is_terminal() {
    return from_pipe(stdin.lock());
  }
  let input = Zeroizing::new(rpassword::prompt_password("ABridge invitation: ").map_err(|_| Error::Invitation)?);
  parse_address(input.as_bytes()).ok_or(Error::Invitation)
}

pub(super) fn from_pipe(reader: impl BufRead) -> Result<Address, Error> {
  // A clipboard pipe may end without a newline. Protocol frames, in contrast, always require LF.
  let mut input = Zeroizing::new(Vec::with_capacity(MAX_ADDRESS + 2));
  Read::take(reader, (MAX_ADDRESS + 2) as u64)
    .read_until(b'\n', &mut input)
    .map_err(|_| Error::Invitation)?;
  if input.last() == Some(&b'\n') {
    input.pop();
    if input.last() == Some(&b'\r') {
      input.pop();
    }
  }
  parse_address(&input).ok_or(Error::Invitation)
}

pub(super) async fn exchange(
  stream: impl AsyncRead + AsyncWrite + Unpin,
  profile: &Profile,
  identity: &Identity,
  temporary_peer: PeerKey,
) -> Result<(), Error> {
  let mut stream = BufReader::new(stream);
  let mut line = Zeroizing::new(Vec::with_capacity(MAX_ADDRESS + 2));
  let approved = timeout(Duration::from_secs(300), async {
    stream.write_all(PAIR_HELLO).await?;
    stream.flush().await?;
    read_line(&mut stream, &mut line, MAX_ADDRESS).await
  })
  .await;
  if !matches!(approved, Ok(Ok(true))) || parse_address(&line).is_none_or(|a| a.peer_key() == temporary_peer) {
    return Err(Error::Pairing);
  }

  let pending = profile.save(identity, &line)?;
  let confirmed = timeout(Duration::from_secs(30), async {
    stream.write_all(SAVED).await?;
    stream.shutdown().await?;
    let received = read_line(&mut stream, &mut line, PAIRED.len() - 1).await?;
    Ok::<_, io::Error>(received && line.as_slice() == &PAIRED[..PAIRED.len() - 1] && stream.read(&mut [0]).await? == 0)
  })
  .await;
  if !matches!(confirmed, Ok(Ok(true))) {
    return Err(Error::Confirmation);
  }
  pending.confirm()
}
