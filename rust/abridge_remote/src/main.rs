mod pair;
mod profile;
mod stdio;

#[cfg(test)]
mod tests;

use std::env;
use std::io;
use std::process::ExitCode;
use std::time::Duration;

use abridge_remote::{MAX_ADDRESS, MCP_PORT, PAIR_PORT, peer_id};
use tailcat_rust::{Address, Client, ClientConfig, UdpMode};
use tokio::time::timeout;

use profile::Profile;

#[derive(Debug, thiserror::Error)]
enum Error {
  #[error(
    "usage: abridge-connect pair [--from-env | --from-env=ABRIDGE_INVITATION_<SUFFIX>] [profile] | abridge-connect stdio [profile]; SUFFIX is 1–32 uppercase ASCII letters or digits"
  )]
  Usage,
  #[error("provide ABRIDGE_INVITATION using a secure secret field before running pair --from-env")]
  MissingInvitation,
  #[error("selected invitation field is missing or empty; request a fresh masked field")]
  MissingField,
  #[error("use a profile name of 1–64 ASCII letters, digits, underscores or hyphens, starting with a letter or digit")]
  Name,
  #[error("profile already exists; choose another profile name")]
  Exists,
  #[error("check ~/.abridge-connect (private directory, mode 0700) and the profile (mode 0600), or pair a new profile")]
  Profile,
  #[error("profile in use; stop and check that this is the intended registration before continuing")]
  Busy,
  #[error("profile saved but MCP is not reachable; check that Remote Access is listening before running stdio")]
  NotReady,
  #[error("invalid invitation; copy a new one from Remote Access on the server Mac")]
  Invitation,
  #[error("could not connect; check the network and Remote Access on the server Mac")]
  Connection,
  #[error("pairing failed or expired; start again with a new invitation on the server Mac")]
  Pairing,
  #[error("pairing not confirmed; revoke the device if listed on the server Mac and pair again")]
  Confirmation,
  #[error("MCP stream failed; check the connection and verify any pending operations before retrying")]
  Transfer,
  #[error("could not start the connector runtime")]
  Runtime,
}

fn parse_address(bytes: &[u8]) -> Option<Address> {
  if bytes.len() > MAX_ADDRESS {
    return None;
  }
  let address = Address::parse(str::from_utf8(bytes).ok()?).ok()?;
  address.region_id()?;
  Some(address)
}

fn main() -> ExitCode {
  match run() {
    Ok(()) => ExitCode::SUCCESS,
    Err(error) => {
      eprintln!("abridge-connect: {error}");
      ExitCode::FAILURE
    }
  }
}

fn run() -> Result<(), Error> {
  let mut args = env::args_os().skip(1).peekable();
  let action = args.next().ok_or(Error::Usage)?;
  let from_env = if action == "pair" {
    args.next_if(|arg| arg == "--from-env" || arg.as_encoded_bytes().starts_with(b"--from-env="))
  } else {
    None
  };
  let field = from_env
    .as_deref()
    .map(|option| pair::environment_field(option).ok_or(Error::Usage))
    .transpose()?;
  let name = args.next().unwrap_or_else(|| "default".into());
  if args.next().is_some() || (action != "pair" && action != "stdio") {
    return Err(Error::Usage);
  }
  let home = env::home_dir().ok_or(Error::Profile)?;
  let profile = Profile::at(&home, name.to_str().ok_or(Error::Name)?)?;
  let runtime = tokio::runtime::Builder::new_current_thread()
    .enable_all()
    .build()
    .map_err(|_| Error::Runtime)?;
  let result = if action == "pair" {
    profile.ensure_new()?;
    let invitation = if let Some(field) = field {
      pair::from_environment(field)?
    } else {
      pair::invitation()?
    };
    runtime.block_on(enroll(invitation, &profile))
  } else {
    runtime.block_on(serve(&profile))
  };
  // Tokio stdin can leave a blocking read in progress even after the remote has closed.
  runtime.shutdown_background();
  result
}

async fn serve(profile: &Profile) -> Result<(), Error> {
  // Hold the lease and the original identity across restarts. Never follow a replaced profile.
  let (identity, address, _lease) = profile.load()?;
  let mut client: Option<Client> = None;
  let mut dial = async || {
    if let Some(previous) = client.take() {
      let _ = timeout(Duration::from_secs(5), previous.close()).await;
    }
    let mut config = ClientConfig::new(address.clone());
    config.identity = identity.clone();
    config.block_local_probes = true;
    let endpoint = Client::connect(config).await.map_err(io::Error::other)?;
    let stream = endpoint.dial(MCP_PORT).await.map_err(io::Error::other)?;
    client = Some(endpoint);
    Ok(stream)
  };
  let stream = timeout(Duration::from_secs(45), dial())
    .await
    .map_err(|_| Error::Connection)?
    .map_err(|_| Error::Connection)?;
  let result = stdio::bridge(tokio::io::stdin(), tokio::io::stdout(), stream, dial).await;
  if let Some(client) = client {
    let _ = timeout(Duration::from_secs(5), client.close()).await;
  }
  result.map_err(|_| Error::Transfer)
}

async fn enroll(invitation: Address, profile: &Profile) -> Result<(), Error> {
  let mut config = ClientConfig::new(invitation);
  config.udp = UdpMode::Disabled;
  config.block_local_probes = true;
  let identity = config.identity.clone();
  let client = timeout(Duration::from_secs(45), Client::connect(config))
    .await
    .map_err(|_| Error::Connection)?
    .map_err(|_| Error::Connection)?;
  let result = match client.dial(PAIR_PORT).await {
    Err(_) => Err(Error::Connection),
    Ok(stream) => {
      let peer = stream.peer_key();
      let fingerprint = peer_id(identity.public_key());
      eprintln!(
        "Approve on the server Mac only if the fingerprint matches: {}",
        &fingerprint[..16]
      );
      pair::exchange(stream, profile, &identity, peer).await
    }
  };
  if result.is_ok() {
    // Send the final TCP acknowledgements before cancelling the temporary endpoint.
    let _ = client.drain_tcp(Duration::from_secs(5)).await;
  }
  let _ = timeout(Duration::from_secs(5), client.close()).await;
  result?;
  // Receipt of PAIRED is not proof the permanent listener is ready. Test the actual MCP port
  // with the saved credentials, without issuing or replaying a single tool call.
  let (identity, address, _lease) = profile.load()?;
  let mut config = ClientConfig::new(address);
  config.identity = identity;
  config.udp = UdpMode::Disabled;
  let verified = timeout(Duration::from_secs(45), async {
    let check = Client::connect(config).await?;
    let mut stream = check.dial(MCP_PORT).await?;
    let _ = tokio::io::AsyncWriteExt::shutdown(&mut stream).await;
    drop(stream);
    let _ = check.drain_tcp(Duration::from_secs(5)).await;
    check.close().await
  })
  .await;
  if !matches!(verified, Ok(Ok(()))) {
    return Err(Error::NotReady);
  }
  eprintln!("Paired with ABridge.");
  Ok(())
}
