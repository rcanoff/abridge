//! Opt-in encrypted MCP streams. Only the disposable enrollment endpoint can accept an unknown identity.
mod admission;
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
use admission::{Admission, LiveGrants};
use credentials::{Grants, invalid, map_grants};

#[derive(Clone, Copy, uniffi::Enum)]
pub enum RemoteStatus {
  Starting,
  Ready,
  Unavailable,
  /// Ready, and the Mac wrote a full general guide on this grant. Not a receipt from the peer.
  GuideSent,
}

struct Ready {
  host: RemoteHost,
  address: Address,
}

pub(crate) struct RemoteAccess {
  runtime: Handle,
  host: RemoteHost,
  /// The app has stored this host. Without it, a missing host just means nothing is paired yet.
  saved: bool,
  grants: watch::Sender<Arc<LiveGrants>>,
  ready: watch::Receiver<Option<Ready>>,
  pairing: Weak<RemotePairing>,
  stop: oneshot::Sender<()>,
  task: JoinHandle<()>,
}

/// A retired listener whose network endpoint may still be closing.
pub(crate) struct RemoteShutdown {
  /// The sender drops once the listener, and any predecessor it waited for, has closed.
  ready: watch::Receiver<Option<Ready>>,
  task: JoinHandle<()>,
}

impl RemoteShutdown {
  pub fn into_task(self) -> JoinHandle<()> {
    self.task
  }
}

impl RemoteAccess {
  /// The new listener opens only after `previous` has closed. After an error the caller keeps `previous`.
  pub fn start(
    runtime: &Handle,
    host: Option<RemoteHost>,
    peers: Vec<RemotePeer>,
    sessions: &[Arc<BotSession>],
    previous: Option<&RemoteShutdown>,
  ) -> Result<Self, CoreError> {
    let grants = map_grants(peers, sessions.iter().map(|session| &session.state))?;
    let saved = host.is_some();
    let host = RemoteHost::restore(host, !grants.is_empty())?;
    let previous = previous.map(|shutdown| shutdown.ready.clone());
    Self::launch(runtime.clone(), host, saved, grants, previous)
  }

  fn launch(
    runtime: Handle,
    host: RemoteHost,
    saved: bool,
    grants: Grants,
    previous: Option<watch::Receiver<Option<Ready>>>,
  ) -> Result<Self, CoreError> {
    let config = host.config(&grants)?;
    let (grants, admission) = admission::channel(grants);
    let (publish, ready) = watch::channel(None);
    let (stop, stopped) = oneshot::channel();
    let task = runtime.spawn(run(host.clone(), config, admission, publish, stopped, previous));
    Ok(Self {
      runtime,
      host,
      saved,
      grants,
      ready,
      pairing: Weak::new(),
      stop,
      task,
    })
  }

  /// Apply a full snapshot without touching unchanged peers. Dropped grants are retired before
  /// this returns; the endpoint follows. A closed listener gets one new attempt per valid update.
  /// Invalid input changes nothing. After any error the caller must `stop`.
  pub fn update(
    &mut self,
    host: Option<RemoteHost>,
    peers: Vec<RemotePeer>,
    sessions: &[Arc<BotSession>],
  ) -> Result<(), CoreError> {
    let grants = map_grants(peers, sessions.iter().map(|session| &session.state))?;
    match &host {
      Some(host) if self.serves(host) => self.saved = true,
      None if grants.is_empty() => {}
      _ => return Err(invalid()),
    }
    // The app deleted this identity. A live invitation still hands it out, so wait for that to end.
    let forgotten = host.is_none() && self.saved && !self.is_pairing();
    if !forgotten && !self.is_closed() {
      admission::publish(&self.grants, grants);
      return Ok(());
    }
    // Retire first, so a failed replacement leaves no access behind.
    admission::publish(&self.grants, Grants::new());
    let saved = host.is_some();
    let host = RemoteHost::restore(host, !grants.is_empty())?;
    let next = Self::launch(self.runtime.clone(), host, saved, grants, Some(self.ready.clone()))?;
    drop(std::mem::replace(self, next).stop());
    Ok(())
  }

  /// Compare with the relay region in use, which automatic selection fills in once ready.
  fn serves(&self, host: &RemoteHost) -> bool {
    let ready = self.ready.borrow();
    let current = ready.as_ref().map_or(&self.host, |ready| &ready.host);
    host.region_id > 0 && host.region_id == current.region_id && host.secret == current.secret
  }

  fn is_pairing(&self) -> bool {
    !self.is_closed() && self.pairing.upgrade().is_some_and(|pairing| pairing.is_active())
  }

  /// The listener drops its receiver as soon as it stops admitting peers. Its task ends later,
  /// after draining TCP.
  fn is_closed(&self) -> bool {
    self.grants.is_closed()
  }

  /// Without a peer, only the listener's own state.
  pub fn status(&self, peer: Option<&RemotePeer>) -> RemoteStatus {
    if self.is_closed() {
      RemoteStatus::Unavailable
    } else if self.ready.borrow().is_some() {
      if peer.is_some_and(|peer| admission::guide_sent(&self.grants.borrow(), peer)) {
        RemoteStatus::GuideSent
      } else {
        RemoteStatus::Ready
      }
    } else {
      RemoteStatus::Starting
    }
  }

  pub fn begin_pairing(&mut self, runtime: &Handle) -> Result<Arc<RemotePairing>, CoreError> {
    if self.is_closed() || self.is_pairing() {
      return Err(CoreError::StateUnavailable);
    }
    let snapshot = self.ready.borrow();
    let ready = snapshot.as_ref().ok_or(CoreError::StateUnavailable)?;
    let pairing = RemotePairing::start(runtime, ready.host.clone(), ready.address.clone(), self.grants.clone());
    self.pairing = Arc::downgrade(&pairing);
    Ok(pairing)
  }

  /// Every grant is retired before this returns. The task then closes the network endpoint.
  pub fn stop(self) -> RemoteShutdown {
    admission::publish(&self.grants, Grants::new());
    if let Some(pairing) = self.pairing.upgrade() {
      pairing.cancel();
    }
    let _ = self.stop.send(());
    RemoteShutdown {
      ready: self.ready,
      task: self.task,
    }
  }
}

async fn run(
  mut host: RemoteHost,
  config: ServerConfig,
  admission: Admission,
  ready: watch::Sender<Option<Ready>>,
  mut stopped: oneshot::Receiver<()>,
  previous: Option<watch::Receiver<Option<Ready>>>,
) {
  // A replaced listener holds its sender until it has closed. Waiting here lets shutdown join both.
  if let Some(mut previous) = previous {
    while previous.changed().await.is_ok() {}
  }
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
    transport::accept(&server, listener, admission, stopped).await;
    // The listener and all dispatchers are gone. Give Tailcat a bounded chance to send TCP FINs
    // before tearing down the tunnel, so idle agents don't have to discover a restart by timeout.
    let _ = server.drain_tcp(Duration::from_millis(200)).await;
  }
  let _ = server.close().await;
}

#[cfg(test)]
mod tests;
