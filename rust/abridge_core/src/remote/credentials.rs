use std::{collections::HashMap, sync::Arc};

use tailcat_rust::{Identity, PeerKey, ServerConfig};
use zeroize::Zeroizing;

use crate::{CoreError, mcp::McpState};

/// The private server identity followed by an independently generated tunnel PSK. Never in preferences or status.
#[derive(Clone, PartialEq, Eq)]
pub struct RemoteSecret(Zeroizing<Vec<u8>>);

impl From<Vec<u8>> for RemoteSecret {
  fn from(value: Vec<u8>) -> Self {
    Self(Zeroizing::new(value))
  }
}

uniffi::custom_type!(RemoteSecret, Vec<u8>, {
  lower: |secret| {
    let mut bytes = secret.0;
    std::mem::take(&mut *bytes)
  },
  try_lift: |value| Ok(RemoteSecret::from(value)),
});

#[derive(Clone, uniffi::Record)]
pub struct RemoteHost {
  pub secret: RemoteSecret,
  pub region_id: i64,
}

#[derive(uniffi::Record)]
pub struct RemotePeer {
  pub peer_key: String,
  pub bot_id: String,
}

pub(super) fn invalid() -> CoreError {
  CoreError::InvalidConfig {
    message: "invalid Remote Access credentials or agent assignment".into(),
  }
}

impl RemoteHost {
  pub(super) fn restore(host: Option<Self>, has_peers: bool) -> Result<Self, CoreError> {
    match host {
      // A saved host stays valid while every device is paused. Its allowlist is then empty.
      Some(host) if host.region_id > 0 => Ok(host),
      None if !has_peers => {
        let mut secret = RemoteSecret::from(vec![0; 64]);
        secret.0[..32].copy_from_slice(&*Zeroizing::new(Identity::generate().export_secret()));
        getrandom::fill(&mut secret.0[32..]).map_err(|_| CoreError::RuntimeFailed {
          message: "could not generate Remote Access credentials".into(),
        })?;
        Ok(Self { secret, region_id: 0 })
      }
      _ => Err(invalid()),
    }
  }

  pub(super) fn config(&self, grants: &Grants) -> Result<ServerConfig, CoreError> {
    let ([key, psk], []) = self.secret.0.as_chunks::<32>() else {
      return Err(invalid());
    };
    if *psk == [0; 32] {
      return Err(invalid());
    }
    let identity = Identity::from_secret(*key).map_err(|_| invalid())?;
    Ok(ServerConfig {
      key: Some(identity),
      preshared_key: Some((*psk).into()),
      admission: tailcat_rust::Admission::Only(grants.keys().copied().collect()),
      region_id: self.region_id,
      block_local_probes: true,
      ..Default::default()
    })
  }
}

pub(super) type Grants = HashMap<PeerKey, Arc<McpState>>;

/// Resolve all grants before opening a network connection. Remote requests cannot supply a bot ID or an HTTP key.
/// Each bot has at most one key, so a match consumes it.
pub(super) fn map_grants<'a>(
  peers: Vec<RemotePeer>,
  states: impl Iterator<Item = &'a Arc<McpState>>,
) -> Result<Grants, CoreError> {
  let mut bots: HashMap<_, _> = states.map(|state| (state.bot_id(), state)).collect();
  let mut grants = Grants::with_capacity(peers.len());
  for peer in peers {
    let mut raw = [0; 32];
    hex::decode_to_slice(&peer.peer_key, &mut raw).map_err(|_| invalid())?;
    let key = PeerKey::from_bytes(raw).map_err(|_| invalid())?;
    let state = bots.remove(peer.bot_id.as_str()).ok_or_else(invalid)?;
    if grants.insert(key, Arc::clone(state)).is_some() {
      return Err(invalid());
    }
  }
  Ok(grants)
}
