//! A Mac decision belongs to one invocation. No token, request ID or tool argument can authorize an effect.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant, SystemTime};

use serde_json::{Value, json};
use tokio::sync::{Semaphore, SemaphorePermit};

use crate::{ApprovalBridge, BotApprovals, ProviderResponse};

const WAIT: Duration = Duration::from_secs(60);
const PER_BOT: usize = 4;
const PER_MAC: usize = 8;
static MAC: std::sync::LazyLock<Arc<Semaphore>> = std::sync::LazyLock::new(|| Arc::new(Semaphore::new(PER_MAC)));
const MAX_PREVIEW_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Refusal {
  Denied,
  Cancelled,
  Expired,
  Changed,
  Busy,
  TooLarge,
}

impl Refusal {
  pub(crate) fn code(self) -> &'static str {
    match self {
      Self::Denied => "approval_denied",
      Self::Cancelled => "approval_cancelled",
      Self::Expired => "approval_expired",
      Self::Changed => "approval_target_changed",
      Self::Busy => "approval_busy",
      Self::TooLarge => "approval_too_large",
    }
  }

  pub(crate) fn message(self) -> &'static str {
    match self {
      Self::Denied => "Approval was denied on the server Mac. Nothing was changed or sent.",
      Self::Cancelled => "The approval request was cancelled. Nothing was changed or sent.",
      Self::Expired => "Approval on the server Mac timed out. Nothing was changed or sent.",
      Self::Changed => "The target or access changed. Nothing was changed or sent.",
      Self::Busy => "Too many requests are awaiting approval on the server Mac. Nothing was changed or sent.",
      Self::TooLarge => "The server Mac cannot show this request in full. Narrow it. Nothing was changed or sent.",
    }
  }

  pub(crate) fn json(self) -> String {
    json!({"code":self.code(),"message":self.message()}).to_string()
  }
}

impl From<Refusal> for crate::mail::MailError {
  fn from(error: Refusal) -> Self {
    Self::new(error.code(), error.message())
  }
}

impl From<Refusal> for crate::notes::NotesError {
  fn from(error: Refusal) -> Self {
    Self::new(error.code(), error.message())
  }
}

impl From<Refusal> for crate::messages::MessagesError {
  fn from(error: Refusal) -> Self {
    Self::new(error.code(), error.message())
  }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum State {
  Waiting,
  Approved,
  Ready,
  Executing,
  Refused(Refusal),
}

impl State {
  fn live(self) -> bool {
    matches!(self, Self::Waiting | Self::Approved | Self::Ready)
  }
}

#[derive(Clone, Copy)]
pub(crate) struct Deadline {
  monotonic: Instant,
  wall: SystemTime,
}

impl Deadline {
  pub fn new() -> Self {
    Self {
      monotonic: Instant::now() + WAIT,
      wall: SystemTime::now() + WAIT,
    }
  }
}

/// The prepared effect stays on its original worker. This opaque handle contains no payload or credential.
#[derive(uniffi::Object)]
pub struct ActionApproval {
  bot: String,
  tool: &'static str,
  request_id: Value,
  server: Registry,
  transport: Option<Registry>,
  state: Mutex<State>,
  changed: Condvar,
  deadline: Deadline,
}

impl ActionApproval {
  fn new(
    bot: &str,
    tool: &'static str,
    request_id: Value,
    server: Registry,
    transport: Option<Registry>,
    deadline: Deadline,
  ) -> Self {
    Self {
      bot: bot.to_owned(),
      tool,
      request_id,
      server,
      transport,
      state: Mutex::new(State::Waiting),
      changed: Condvar::new(),
      deadline,
    }
  }

  fn state(&self) -> MutexGuard<'_, State> {
    let mut state = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // On macOS the monotonic timer may pause while the computer sleeps.
    if state.live() && (Instant::now() >= self.deadline.monotonic || SystemTime::now() >= self.deadline.wall) {
      *state = State::Refused(Refusal::Expired);
      self.changed.notify_all();
    }
    state
  }

  fn refuse(&self, reason: Refusal) {
    let mut state = self.state();
    if state.live() {
      *state = State::Refused(reason);
      self.changed.notify_all();
    }
  }

  fn wait_for_transition(&self, state: MutexGuard<'_, State>, from: State, to: State) -> bool {
    let remaining = self.deadline.monotonic.saturating_duration_since(Instant::now());
    let Ok((state, _)) = self
      .changed
      .wait_timeout_while(state, remaining, |state| *state == from)
    else {
      return false;
    };
    drop(state);
    *self.state() == to
  }

  /// The app's outstanding-ticket monitor checks current access and claims on MainActor.
  /// Signal it only at the first effect, after any provider wait. No Swift callback under a lock.
  fn await_claim(&self) -> bool {
    let mut state = self.state();
    if *state != State::Approved {
      return false;
    }
    *state = State::Ready;
    self.changed.notify_all();
    self.wait_for_transition(state, State::Ready, State::Executing)
  }

  /// Admission happens after resolving the actual accounts and excluding dry runs and unrelated reads.
  pub(crate) fn admit(&self) -> Result<(SemaphorePermit<'_>, SemaphorePermit<'_>), Refusal> {
    if !self.is_pending() {
      return Err(self.refusal());
    }
    let bot = self.server.0.prompts.try_acquire().map_err(|_| Refusal::Busy)?;
    let mac = self.server.0.mac.try_acquire().map_err(|_| Refusal::Busy)?;
    Ok((bot, mac))
  }

  fn refusal(&self) -> Refusal {
    match *self.state() {
      State::Refused(reason) => reason,
      _ => Refusal::Denied,
    }
  }
}

#[uniffi::export]
impl ActionApproval {
  pub fn bot_id(&self) -> String {
    self.bot.clone()
  }

  pub fn tool_name(&self) -> String {
    self.tool.to_owned()
  }

  pub fn is_pending(&self) -> bool {
    *self.state() == State::Waiting
  }

  /// Remains revocable while an approved worker waits for a guarded execution slot.
  pub fn is_live(&self) -> bool {
    self.state().live()
  }

  /// Rust has revalidated the actual targets. Recheck live access now, then begin or refuse.
  pub fn is_ready_for_execution(&self) -> bool {
    *self.state() == State::Ready
  }

  pub fn decide(&self, allow: bool) {
    let mut state = self.state();
    if *state == State::Waiting {
      *state = if allow {
        State::Approved
      } else {
        State::Refused(Refusal::Denied)
      };
      self.changed.notify_all();
    }
  }

  pub fn cancel(&self) {
    self.refuse(Refusal::Cancelled);
  }

  pub fn target_changed(&self) {
    self.refuse(Refusal::Changed);
  }

  pub fn too_large(&self) {
    self.refuse(Refusal::TooLarge);
  }

  /// Only the originating blocking worker may wait. Never call this on the main actor.
  pub fn wait_for_decision(&self) -> bool {
    self.wait_for_transition(self.state(), State::Waiting, State::Approved)
  }

  /// Linearization point: after checking the actual targets and live access, immediately before dispatch.
  pub fn begin_execution(&self) -> bool {
    // Same lock order as registration. Never hold a registry or ticket lock across a callback.
    let server = self.server.slots();
    let transport = self.transport.as_ref().map(Registry::slots);
    if server.is_none() || transport.as_ref().is_some_and(|scope| scope.is_none()) {
      self.cancel();
      return false;
    }
    let mut state = self.state();
    if !matches!(*state, State::Approved | State::Ready) {
      return false;
    }
    *state = State::Executing;
    self.changed.notify_all();
    true
  }

  pub fn failure(&self) -> ProviderResponse {
    ProviderResponse {
      ok: false,
      payload_json: "{}".into(),
      error_json: Some(self.refusal().json()),
    }
  }
}

/// The HTTP or paired-stream future owns this guard, not its detached `spawn_blocking` worker.
pub(crate) struct Pending(pub Arc<ActionApproval>);

impl Drop for Pending {
  fn drop(&mut self) {
    self.0.cancel();
  }
}

/// One registry per bot/server generation. Tunnel leases and paired streams additionally have their own.
#[derive(Clone)]
pub(crate) struct Registry(Arc<Scope>);

struct Scope {
  slots: Mutex<Option<Vec<Weak<ActionApproval>>>>,
  retired: AtomicBool,
  prompts: Semaphore,
  mac: Arc<Semaphore>,
}

impl Default for Registry {
  fn default() -> Self {
    Self::with_budget(true, MAC.clone())
  }
}

impl Registry {
  pub fn inactive() -> Self {
    Self::with_budget(false, MAC.clone())
  }

  fn with_budget(active: bool, mac: Arc<Semaphore>) -> Self {
    Self(Arc::new(Scope {
      slots: Mutex::new(active.then(Vec::new)),
      retired: AtomicBool::new(false),
      prompts: Semaphore::new(PER_BOT),
      mac,
    }))
  }

  pub fn activate(&self) {
    let mut slots = self.slots();
    if !self.is_retired() {
      slots.get_or_insert_with(Vec::new);
    }
  }

  /// Unlike a temporary close for stream backpressure, retirement also rejects queued work.
  pub fn retire(&self) {
    self.0.retired.store(true, Ordering::Release);
    self.close();
  }

  pub fn is_retired(&self) -> bool {
    self.0.retired.load(Ordering::Acquire)
  }

  fn slots(&self) -> MutexGuard<'_, Option<Vec<Weak<ActionApproval>>>> {
    self.0.slots.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
  }

  pub fn register(
    &self,
    bot: &str,
    tool: &'static str,
    id: &Value,
    transport: Option<&Self>,
    deadline: Deadline,
  ) -> Pending {
    let ticket = Arc::new(ActionApproval::new(
      bot,
      tool,
      id.clone(),
      self.clone(),
      transport.cloned(),
      deadline,
    ));
    self.track(&ticket);
    if let Some(transport) = transport {
      transport.track(&ticket);
    }
    Pending(ticket)
  }

  fn track(&self, ticket: &Arc<ActionApproval>) {
    let mut slots = self.slots();
    let Some(active) = slots.as_mut() else {
      return ticket.cancel();
    };
    active.retain(|entry| entry.strong_count() > 0);
    active.push(Arc::downgrade(ticket));
  }

  /// Stateless HTTP cannot distinguish callers sharing an ID and a bot key. Cancel all such candidates, never grant.
  pub fn cancel(&self, id: &Value, local: bool) {
    if let Some(slots) = self.slots().as_ref() {
      for ticket in slots.iter().filter_map(Weak::upgrade) {
        if ticket.transport.is_none() == local && ticket.request_id == *id {
          ticket.cancel();
        }
      }
    }
  }

  pub fn close(&self) {
    let mut scope = self.slots();
    let slots = scope.take();
    for ticket in slots.iter().flatten().filter_map(Weak::upgrade) {
      ticket.cancel();
    }
  }
}

/// Borrowed only for the lifetime of the current immutable request on the blocking worker.
#[derive(Clone, Copy)]
pub(crate) struct Review<'a> {
  pub ticket: &'a Arc<ActionApproval>,
  pub bridge: &'a dyn ApprovalBridge,
  pub policy: &'a BotApprovals,
}

impl Review<'_> {
  pub fn for_account(self, account: &str) -> bool {
    self
      .policy
      .mail_account_tools
      .get(account)
      .is_some_and(|names| names.iter().any(|name| name == self.ticket.tool))
  }

  pub fn present(self, preview: Value) -> Result<(), Refusal> {
    let _slot = self.ticket.admit()?;
    let preview = preview.to_string();
    if preview.len() > MAX_PREVIEW_BYTES {
      return Err(Refusal::TooLarge);
    }
    self.bridge.request_approval(self.ticket.clone(), preview);
    if self.ticket.wait_for_decision() {
      Ok(())
    } else {
      Err(self.ticket.refusal())
    }
  }

  pub fn execution(self) -> Result<Execution, Refusal> {
    if *self.ticket.state() != State::Approved {
      return Err(self.ticket.refusal());
    }
    Ok(Execution {
      ticket: self.ticket.clone(),
      result: std::sync::OnceLock::new(),
    })
  }

  pub fn commit(self) -> Result<(), Refusal> {
    self.execution()?.start()
  }
}

/// A batch can have several wire commands. Claim once at the first one, not when entering a
/// lock queue. The execution object is private to the original prepared operation.
pub(crate) struct Execution {
  ticket: Arc<ActionApproval>,
  result: std::sync::OnceLock<Result<(), Refusal>>,
}

impl Execution {
  pub(crate) fn start(&self) -> Result<(), Refusal> {
    *self.result.get_or_init(|| {
      if self.ticket.await_claim() {
        Ok(())
      } else {
        Err(self.ticket.refusal())
      }
    })
  }
}

#[cfg(test)]
pub(crate) mod tests;
