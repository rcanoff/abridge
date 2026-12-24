//! Live grants for authenticated peers. A grant is one uninterrupted authorization epoch:
//! pausing, revoking or changing permissions retires it, and it never becomes active again.
use std::{
  collections::HashMap,
  io,
  sync::{
    Arc, Mutex, MutexGuard, PoisonError, Weak,
    atomic::{AtomicBool, Ordering},
  },
};

use tailcat_rust::{PeerKey, Server};
use tokio::{
  io::{AsyncRead, AsyncWrite},
  sync::watch,
  task::{AbortHandle, JoinSet},
};

use super::{
  credentials::{Grants, RemotePeer},
  transport::{StreamScope, serve_scoped},
};
use crate::{approval::Registry, mcp::McpState};

pub(super) type LiveGrants = HashMap<PeerKey, Arc<Grant>>;

pub(super) struct Grant {
  state: Arc<McpState>,
  /// `None` once retired, so a late accept cannot attach.
  streams: Mutex<Option<Vec<ActiveStream>>>,
  /// This epoch's peer was sent a complete general guide.
  guide_written: Arc<AtomicBool>,
}

struct ActiveStream {
  approvals: Weak<Registry>,
  task: AbortHandle,
}

impl Grant {
  fn new(state: Arc<McpState>) -> Self {
    Self {
      state,
      streams: Mutex::new(Some(Vec::new())),
      guide_written: Arc::default(),
    }
  }

  fn streams(&self) -> MutexGuard<'_, Option<Vec<ActiveStream>>> {
    self.streams.lock().unwrap_or_else(PoisonError::into_inner)
  }

  fn attach(&self, stream: impl AsyncRead + AsyncWrite + Unpin + Send + 'static, tasks: &mut JoinSet<io::Result<()>>) {
    let mut streams = self.streams();
    let Some(active) = streams.as_mut() else { return };
    active.retain(|stream| !stream.task.is_finished());
    let scope = StreamScope::default();
    let approvals = scope.downgrade();
    let task = tasks.spawn(serve_scoped(
      stream,
      Arc::clone(&self.state),
      scope,
      Arc::clone(&self.guide_written),
    ));
    active.push(ActiveStream { approvals, task });
  }

  fn retire(&self) {
    let streams = self.streams().take();
    for stream in streams.into_iter().flatten() {
      if let Some(approvals) = stream.approvals.upgrade() {
        approvals.retire();
      }
      stream.task.abort();
    }
  }
}

fn contains(grants: &LiveGrants, peer: &PeerKey, grant: &Arc<Grant>) -> bool {
  grants.get(peer).is_some_and(|other| Arc::ptr_eq(other, grant))
}

/// Whether the peer's current grant, for this same bot, has delivered a general guide.
pub(super) fn guide_verified(grants: &LiveGrants, peer: &RemotePeer) -> bool {
  let mut raw = [0; 32];
  if hex::decode_to_slice(&peer.peer_key, &mut raw).is_err() {
    return false;
  }
  let Ok(key) = PeerKey::from_bytes(raw) else {
    return false;
  };
  grants.get(&key).is_some_and(|grant| {
    grant.state.bot_id() == peer.bot_id && grant.streams().is_some() && grant.guide_written.load(Ordering::Relaxed)
  })
}

/// Peers whose grant in `left` is absent from or different in `right`.
fn difference(left: &LiveGrants, right: &LiveGrants) -> Vec<PeerKey> {
  left
    .iter()
    .filter(|(peer, grant)| !contains(right, peer, grant))
    .map(|(peer, _)| *peer)
    .collect()
}

/// Reuse a grant only for the same key and the same immutable session.
fn retain(previous: &LiveGrants, next: Grants) -> LiveGrants {
  next
    .into_iter()
    .map(|(peer, state)| {
      let grant = match previous.get(&peer) {
        Some(grant) if Arc::ptr_eq(&grant.state, &state) => Arc::clone(grant),
        _ => Arc::new(Grant::new(state)),
      };
      (peer, grant)
    })
    .collect()
}

pub(super) fn channel(grants: Grants) -> (watch::Sender<Arc<LiveGrants>>, Admission) {
  let applied = Arc::new(retain(&LiveGrants::new(), grants));
  let (live, current) = watch::channel(Arc::clone(&applied));
  (live, Admission { current, applied })
}

/// Replace the snapshot, then retire every dropped grant before returning. No network I/O.
pub(super) fn publish(live: &watch::Sender<Arc<LiveGrants>>, grants: Grants) {
  let next = Arc::new(retain(&live.borrow(), grants));
  let previous = live.send_replace(Arc::clone(&next));
  for (peer, grant) in previous.iter() {
    if !contains(&next, peer, grant) {
      grant.retire();
    }
  }
}

/// The listener's view. Dropping it, for any reason, retires everything it could still serve.
pub(super) struct Admission {
  current: watch::Receiver<Arc<LiveGrants>>,
  /// The snapshot already enforced by the network endpoint.
  applied: Arc<LiveGrants>,
}

pub(super) struct Change {
  pub revoked: Vec<PeerKey>,
  pub allowed: Vec<PeerKey>,
  next: Arc<LiveGrants>,
}

impl Admission {
  pub async fn changed(&mut self) -> Result<(), watch::error::RecvError> {
    self.current.changed().await
  }

  pub fn pending(&mut self) -> Change {
    let next = Arc::clone(&self.current.borrow_and_update());
    Change {
      revoked: difference(&self.applied, &next),
      allowed: difference(&next, &self.applied),
      next,
    }
  }

  pub fn commit(&mut self, change: Change) {
    self.applied = change.next;
  }

  /// A replaced grant is revoked first, which also discards streams queued under the old epoch.
  pub async fn apply(&mut self, server: &Server) -> tailcat_rust::Result<()> {
    let change = self.pending();
    for peer in &change.revoked {
      server.revoke(*peer).await?;
    }
    for peer in &change.allowed {
      server.allow(*peer).await?;
    }
    self.commit(change);
    Ok(())
  }

  /// Serve only a peer whose current grant is the one the endpoint enforced. The borrow keeps
  /// `publish` from replacing the snapshot between this check and the registration.
  pub fn admit(
    &self,
    peer: PeerKey,
    stream: impl AsyncRead + AsyncWrite + Unpin + Send + 'static,
    tasks: &mut JoinSet<io::Result<()>>,
  ) {
    let current = self.current.borrow();
    if let Some(grant) = current.get(&peer)
      && contains(&self.applied, &peer, grant)
    {
      grant.attach(stream, tasks);
    }
  }
}

impl Drop for Admission {
  fn drop(&mut self) {
    for grant in self.current.borrow().values() {
      grant.retire();
    }
  }
}
