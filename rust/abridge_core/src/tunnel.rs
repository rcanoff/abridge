//! A local helper receives a revocable credential, never the bot's long-lived key.

use std::sync::{
  Arc, Mutex, Weak,
  atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::{SystemTime, UNIX_EPOCH};

use zeroize::Zeroizing;

use crate::{auth::constant_time_eq, error::CoreError};

pub(crate) const PREFIX: &str = "abt_";

#[derive(Default)]
pub(crate) struct TunnelSlot(Mutex<Weak<TunnelSession>>);

impl TunnelSlot {
  pub(crate) fn open(&self) -> Result<Arc<TunnelSession>, CoreError> {
    let mut secret = Zeroizing::new([0u8; 32]);
    getrandom::fill(&mut *secret).map_err(|_| CoreError::StateUnavailable)?;
    let mut encoded = Zeroizing::new([0u8; 64]);
    hex::encode_to_slice(&secret[..], &mut *encoded).map_err(|_| CoreError::StateUnavailable)?;
    let hex = str::from_utf8(&*encoded).map_err(|_| CoreError::StateUnavailable)?;
    let token = Zeroizing::new(format!("{PREFIX}{hex}"));
    let session = Arc::new(TunnelSession {
      token,
      cancelled: AtomicBool::new(false),
      traffic: Arc::default(),
    });
    let mut slot = self.0.lock().map_err(|_| CoreError::StateUnavailable)?;
    if let Some(previous) = slot.upgrade() {
      previous.cancel();
    }
    *slot = Arc::downgrade(&session);
    Ok(session)
  }

  /// Holds the slot lock throughout, so a concurrent `open` is ordered before or after it.
  pub(crate) fn cancel(&self) {
    let slot = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(session) = slot.upgrade() {
      session.cancel();
    }
  }

  pub(crate) fn authenticate(&self, provided: &str) -> Option<Arc<TunnelTraffic>> {
    // Drop our temporary Arc before unlocking. Otherwise overlapping requests could
    // keep upgrading one another's references after the app drops its lease.
    let slot = self.0.lock().ok()?;
    let session = slot.upgrade()?;
    (constant_time_eq(provided.as_bytes(), session.token.as_bytes()) && !session.cancelled.load(Ordering::Acquire))
      .then(|| Arc::clone(&session.traffic))
  }
}

/// The app owns the only lasting strong reference. In-flight requests can update observations,
/// but cannot keep a credential valid after the app releases this handle.
#[derive(uniffi::Object)]
pub struct TunnelSession {
  token: Zeroizing<String>,
  cancelled: AtomicBool,
  traffic: Arc<TunnelTraffic>,
}

impl Drop for TunnelSession {
  fn drop(&mut self) {
    self.cancel();
  }
}

#[uniffi::export]
impl TunnelSession {
  pub fn bearer_token(&self) -> String {
    self.token.to_string()
  }

  pub fn cancel(&self) {
    self.cancelled.store(true, Ordering::Release);
    self.traffic.approvals.retire();
  }

  pub fn last_list_micros(&self) -> u64 {
    self.traffic.last_list.load(Ordering::Relaxed)
  }

  pub fn last_guide_micros(&self) -> u64 {
    self.traffic.last_guide.load(Ordering::Relaxed)
  }
}

/// No request data or activity log is needed to verify the two setup operations.
#[derive(Default)]
pub(crate) struct TunnelTraffic {
  pub approvals: crate::approval::Registry,
  last_list: AtomicU64,
  last_guide: AtomicU64,
}

impl TunnelTraffic {
  pub(crate) fn listed(&self) {
    Self::record(&self.last_list);
  }

  pub(crate) fn verified(&self) {
    Self::record(&self.last_guide);
  }

  fn record(marker: &AtomicU64) {
    if let Ok(elapsed) = SystemTime::now().duration_since(UNIX_EPOCH) {
      marker.fetch_max(elapsed.as_micros() as u64, Ordering::Relaxed);
    }
  }
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  use super::TunnelSlot;
  use crate::approval::Deadline;

  #[test]
  fn an_unfinished_request_cannot_authorize_another_after_drop() {
    let slot = TunnelSlot::default();
    let lease = slot.open().unwrap();
    let token = lease.bearer_token();
    let request = slot.authenticate(&token).unwrap();
    drop(lease);
    assert!(slot.authenticate(&token).is_none());
    request.verified();
    let replacement = slot.open().unwrap();
    assert_eq!(replacement.last_guide_micros(), 0);
  }

  #[test]
  fn cancelling_one_slot_leaves_another_usable() {
    let (revoked, kept) = (TunnelSlot::default(), TunnelSlot::default());
    let (revoked_lease, kept_lease) = (revoked.open().unwrap(), kept.open().unwrap());
    let (old_token, kept_token) = (revoked_lease.bearer_token(), kept_lease.bearer_token());
    let old_traffic = revoked.authenticate(&old_token).unwrap();
    let kept_traffic = kept.authenticate(&kept_token).unwrap();
    let old_pending = old_traffic
      .approvals
      .register("a", "tool", &json!(1), None, Deadline::new());
    let kept_pending = kept_traffic
      .approvals
      .register("b", "tool", &json!(1), None, Deadline::new());

    revoked.cancel();

    assert!(revoked.authenticate(&old_token).is_none());
    assert!(!old_pending.0.is_live());
    // A request authenticated before the cancellation cannot queue a new approval.
    let late = old_traffic
      .approvals
      .register("a", "tool", &json!(2), None, Deadline::new());
    assert!(!late.0.is_live());

    assert!(kept.authenticate(&kept_token).is_some());
    assert!(kept_pending.0.is_live());
    kept_traffic.verified();
    assert!(kept_lease.last_guide_micros() > 0);

    let replacement = revoked.open().unwrap();
    assert!(revoked.authenticate(&old_token).is_none());
    // Releasing the cancelled lease late must not touch its replacement.
    drop(revoked_lease);
    assert!(revoked.authenticate(&replacement.bearer_token()).is_some());
  }
}
