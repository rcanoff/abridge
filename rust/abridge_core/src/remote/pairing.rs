use std::sync::{Arc, Mutex, MutexGuard};

use tailcat_rust::Address;
use tokio::{
  runtime::Handle,
  sync::{Notify, oneshot, watch},
};
use zeroize::Zeroizing;

use super::{RemoteHost, admission::LiveGrants};
use crate::error::CoreError;

mod worker;

#[cfg(test)]
mod tests;

#[derive(uniffi::Record)]
pub struct RemotePairingStatus {
  pub invitation: Option<String>,
  pub peer_key: Option<String>,
  pub failed: bool,
}

#[derive(uniffi::Object)]
pub struct RemotePairing {
  session: Arc<Session>,
}

// The worker shares the state, not the sheet's handle. Dropping the last handle cancels it.
struct Session {
  phase: Mutex<Phase>,
  stop: Notify,
}

// Each local decision carries the one-shot channel for its remote acknowledgement.
type Request<T> = oneshot::Sender<oneshot::Sender<T>>;
type Saved = (RemoteHost, Request<()>);

enum Phase {
  Waiting,
  Inviting(Zeroizing<String>),
  Claimed {
    peer_key: String,
    approve: Option<Request<Saved>>,
  },
  /// `None` while `finish` waits for the acknowledgement to be sent.
  Saved(Option<Request<()>>),
  Complete,
  Failed,
}

impl Session {
  fn phase(&self) -> MutexGuard<'_, Phase> {
    self.phase.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
  }

  fn publish(&self, next: Phase) -> Option<()> {
    let mut phase = self.phase();
    if matches!(*phase, Phase::Failed) {
      return None;
    }
    *phase = next;
    Some(())
  }
}

impl RemotePairing {
  pub(super) fn new() -> Arc<Self> {
    Arc::new(Self {
      session: Arc::new(Session {
        phase: Mutex::new(Phase::Waiting),
        stop: Notify::new(),
      }),
    })
  }

  pub(super) fn start(
    runtime: &Handle,
    host: RemoteHost,
    address: Address,
    grants: watch::Sender<Arc<LiveGrants>>,
  ) -> Arc<Self> {
    let pairing = Self::new();
    let session = pairing.session.clone();
    runtime.spawn(async move { session.listen(host, address, grants).await });
    pairing
  }

  /// Whether this invitation still holds the exclusive slot, including while `finish` waits.
  pub(super) fn is_active(&self) -> bool {
    !matches!(*self.session.phase(), Phase::Failed | Phase::Complete)
  }
}

impl Drop for RemotePairing {
  fn drop(&mut self) {
    self.cancel();
  }
}

// UniFFI polls these futures outside Tokio. Only the worker owns timers and network I/O.
async fn request<T>(send: Request<T>) -> Result<T, CoreError> {
  let (reply, result) = oneshot::channel();
  send.send(reply).map_err(|_| CoreError::StateUnavailable)?;
  result.await.map_err(|_| CoreError::RuntimeFailed {
    message: "Pairing ended before confirmation. Start a new invitation.".into(),
  })
}

#[uniffi::export]
impl RemotePairing {
  pub fn snapshot(&self) -> RemotePairingStatus {
    let phase = self.session.phase();
    RemotePairingStatus {
      invitation: match &*phase {
        Phase::Inviting(code) => Some(code.as_str().to_owned()),
        _ => None,
      },
      peer_key: match &*phase {
        Phase::Claimed { peer_key, .. } => Some(peer_key.clone()),
        _ => None,
      },
      failed: matches!(*phase, Phase::Failed),
    }
  }

  pub fn cancel(&self) {
    *self.session.phase() = Phase::Failed;
    self.session.stop.notify_one();
  }

  pub async fn approve(&self, peer_key: String) -> Result<RemoteHost, CoreError> {
    let approve = {
      let mut phase = self.session.phase();
      let Phase::Claimed {
        peer_key: actual,
        approve,
      } = &mut *phase
      else {
        return Err(CoreError::StateUnavailable);
      };
      let send = approve.take().ok_or(CoreError::StateUnavailable)?;
      if *actual != peer_key {
        *phase = Phase::Failed;
        return Err(CoreError::InvalidConfig {
          message: "The device key did not match. Start a new invitation.".into(),
        });
      }
      send
    };
    let (host, finish) = request(approve).await?;
    self
      .session
      .publish(Phase::Saved(Some(finish)))
      .ok_or(CoreError::StateUnavailable)?;
    Ok(host)
  }

  pub async fn finish(&self) -> Result<(), CoreError> {
    let finish = match &mut *self.session.phase() {
      Phase::Saved(send) => send.take().ok_or(CoreError::StateUnavailable)?,
      _ => return Err(CoreError::StateUnavailable),
    };
    let result = request(finish).await;
    if result.is_err() {
      self.cancel();
    }
    result
  }
}
