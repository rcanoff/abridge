//! Opt-in encrypted MCP streams. Only the disposable enrollment endpoint can accept an unknown identity.
mod credentials;
mod pairing;
mod transport;

pub use credentials::{RemoteHost, RemotePeer, RemoteSecret};
pub use pairing::{RemotePairing, RemotePairingStatus};

use std::{
  sync::{Arc, Weak},
  time::Duration,
};

use abridge_remote::MCP_PORT;
use tailcat_rust::{Address, Server, ServerConfig};
use tokio::{
  runtime::Handle,
  sync::{oneshot, watch},
  task::JoinHandle,
  time::timeout,
};

use crate::{CoreError, auth::BotSession};
use credentials::{Grants, map_grants};

#[derive(Clone, Copy, uniffi::Enum)]
pub enum RemoteStatus {
  Starting,
  Ready,
  Unavailable,
}

struct Ready {
  host: RemoteHost,
  address: Address,
}

pub(crate) struct RemoteAccess {
  ready: watch::Receiver<Option<Ready>>,
  pairing: Weak<RemotePairing>,
  stop: oneshot::Sender<()>,
  task: JoinHandle<()>,
}

impl RemoteAccess {
  pub fn start(
    runtime: &Handle,
    host: Option<RemoteHost>,
    peers: Vec<RemotePeer>,
    sessions: &[BotSession],
  ) -> Result<Self, CoreError> {
    let grants = map_grants(peers, sessions.iter().map(|session| &session.state))?;
    let host = RemoteHost::restore(host, !grants.is_empty())?;
    let config = host.config(&grants)?;
    let (publish, ready) = watch::channel(None);
    let (stop, stopped) = oneshot::channel();
    let task = runtime.spawn(run(host, config, grants, publish, stopped));
    Ok(Self {
      ready,
      pairing: Weak::new(),
      stop,
      task,
    })
  }

  pub fn status(&self) -> RemoteStatus {
    if self.task.is_finished() {
      RemoteStatus::Unavailable
    } else if self.ready.borrow().is_some() {
      RemoteStatus::Ready
    } else {
      RemoteStatus::Starting
    }
  }

  pub fn begin_pairing(&mut self, runtime: &Handle) -> Result<Arc<RemotePairing>, CoreError> {
    if self.task.is_finished() {
      return Err(CoreError::StateUnavailable);
    }
    let snapshot = self.ready.borrow();
    let ready = snapshot.as_ref().ok_or(CoreError::StateUnavailable)?;
    if let Some(previous) = self.pairing.upgrade() {
      previous.cancel();
    }
    let pairing = RemotePairing::start(runtime, ready.host.clone(), ready.address.clone());
    self.pairing = Arc::downgrade(&pairing);
    Ok(pairing)
  }

  pub fn stop(self) -> JoinHandle<()> {
    if let Some(pairing) = self.pairing.upgrade() {
      pairing.cancel();
    }
    let _ = self.stop.send(());
    self.task
  }
}

async fn run(
  mut host: RemoteHost,
  config: ServerConfig,
  grants: Grants,
  ready: watch::Sender<Option<Ready>>,
  mut stopped: oneshot::Receiver<()>,
) {
  // Public-map discovery and relay outages must not delay local HTTP startup, pause or revocation.
  let server = tokio::select! {
    biased;
    _ = &mut stopped => return,
    result = timeout(Duration::from_secs(30), Server::start(config)) => match result {
      Ok(Ok(server)) => server,
      _ => return,
    },
  };
  let address = server.address();
  if let Some(region_id) = address.region_id()
    && let Ok(listener) = server.listen(MCP_PORT).await
  {
    host.region_id = region_id;
    ready.send_replace(Some(Ready { host, address }));
    transport::accept(listener, grants, stopped).await;
    // The listener and all dispatchers are gone. Give Tailcat a bounded chance to send TCP FINs
    // before tearing down the tunnel, so idle agents don't have to discover a restart by timeout.
    let _ = server.drain_tcp(Duration::from_millis(200)).await;
  }
  let _ = server.close().await;
}

#[cfg(test)]
mod tests;
