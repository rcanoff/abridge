use super::*;

#[test]
fn expiry_beats_late_or_unclaimed_approval() {
  for phase in [State::Waiting, State::Approved, State::Ready] {
    let mut ticket = ActionApproval::new(
      "bot",
      "test",
      Value::from(1),
      Registry::default(),
      None,
      Deadline::new(),
    );
    *ticket.state.get_mut().unwrap() = phase;
    ticket.deadline.monotonic = Instant::now();
    ticket.decide(true);
    assert!(!ticket.wait_for_decision());
    assert!(!ticket.begin_execution());
    assert_eq!(ticket.refusal(), Refusal::Expired);
  }
}

#[test]
fn closing_either_scope_disarms_approved_calls_and_blocks_late_registrations() {
  for close_transport in [false, true] {
    let server = Registry::default();
    let connection = Registry::default();
    let register = || server.register("bot", "test", &Value::from(1), Some(&connection), Deadline::new());
    let pending = register();
    pending.0.decide(true);
    assert!(pending.0.wait_for_decision());
    if close_transport {
      connection.close();
    } else {
      server.close();
    }
    assert!(!pending.0.begin_execution());
    let late = register();
    assert!(!late.0.is_pending());
    late.0.decide(true);
    assert!(!late.0.begin_execution());
  }
}

#[test]
fn a_retired_stream_cannot_reopen_after_backpressure() {
  let bot = Registry::default();
  let stream = Registry::default();
  let register = || bot.register("test", "tool", &Value::from(1), Some(&stream), Deadline::new());
  stream.close();
  stream.activate();
  let live = register();
  assert!(live.0.is_pending());
  stream.retire();
  assert!(!live.0.is_pending());
  stream.activate();
  assert!(!register().0.is_pending());
}

fn isolated_registry() -> Registry {
  Registry::with_budget(true, Arc::new(Semaphore::new(PER_MAC)))
}

#[test]
fn a_shared_mac_budget_caps_independent_bots_and_frees_a_dismissed_slot() {
  let budget = Arc::new(Semaphore::new(PER_MAC));
  let pending: Vec<_> = (0..=PER_MAC)
    .map(|id| {
      Registry::with_budget(true, budget.clone()).register(
        &format!("bot-{id}"),
        "test",
        &json!(id),
        None,
        Deadline::new(),
      )
    })
    .collect();
  let mut slots: Vec<_> = pending[..PER_MAC]
    .iter()
    .map(|pending| pending.0.admit().unwrap())
    .collect();
  assert_eq!(pending[PER_MAC].0.admit().unwrap_err(), Refusal::Busy);
  slots.pop();
  assert!(pending[PER_MAC].0.admit().is_ok());
}

#[test]
fn dropping_a_task_or_filling_the_queue_never_grants_access() {
  let registry = isolated_registry();
  let register = || registry.register("bot", "test", &Value::from(1), None, Deadline::new());
  let unreviewed: Vec<_> = (0..10).map(|_| register()).collect();
  let pending = register();
  let stale = pending.0.clone();
  let slots: Vec<_> = (0..PER_BOT).map(|_| stale.admit().unwrap()).collect();
  assert_eq!(unreviewed[0].0.admit().unwrap_err(), Refusal::Busy);
  drop(slots);
  drop(pending);
  stale.decide(true);
  assert!(!stale.begin_execution());
  assert!(unreviewed[1].0.admit().is_ok());
}

#[test]
fn queued_frames_expire_from_receipt_not_dispatch() {
  let mut deadline = Deadline::new();
  deadline.wall = SystemTime::now();
  let pending = Registry::default().register("bot", "test", &json!(3), None, deadline);
  assert_eq!(pending.0.admit().unwrap_err(), Refusal::Expired);
}

struct FakeOwner<F>(F);

impl<F: Fn(Value) -> bool + Send + Sync> ApprovalBridge for FakeOwner<F> {
  fn call_with_approval(&self, _: crate::ProviderRequest, _: Arc<ActionApproval>) -> ProviderResponse {
    panic!("a Rust-native approval must not invoke an Apple provider")
  }

  fn request_approval(&self, ticket: Arc<ActionApproval>, preview_json: String) {
    ticket.decide(self.0(serde_json::from_str(&preview_json).unwrap()));
  }
}

pub(crate) fn with_review<T>(
  tool: &'static str,
  accounts: &[&str],
  owner: impl Fn(Value) -> bool + Send + Sync,
  action: impl FnOnce(Review<'_>) -> T,
) -> T {
  let pending = isolated_registry().register("bot", tool, &json!(1), None, Deadline::new());
  let policy = BotApprovals {
    tool_names: vec![tool.into()],
    mail_account_tools: accounts
      .iter()
      .map(|account| ((*account).into(), vec![tool.into()]))
      .collect(),
  };
  // Mirror the host's final handoff, including withdrawal during target checks.
  let ticket = pending.0.clone();
  let host = std::thread::spawn(move || {
    let state = ticket
      .changed
      .wait_while(ticket.state(), |state| {
        matches!(*state, State::Waiting | State::Approved)
      })
      .unwrap();
    drop(state);
    if ticket.is_ready_for_execution() {
      ticket.begin_execution();
    }
  });
  let result = action(Review {
    ticket: &pending.0,
    policy: &policy,
    bridge: &FakeOwner(owner),
  });
  drop(pending);
  host.join().unwrap();
  result
}

#[test]
fn cancelled_while_waiting_for_a_session_cannot_claim_the_first_write() {
  with_review(
    "mail_delete_messages",
    &["work"],
    |_| true,
    |review| {
      review.present(json!({"example":"remove"})).unwrap();
      let execution = review.execution().unwrap();
      review.ticket.cancel();
      assert_eq!(execution.start(), Err(Refusal::Cancelled));
      assert_eq!(execution.start(), Err(Refusal::Cancelled));
    },
  );
}

#[test]
fn a_ready_action_still_needs_the_current_owners_claim() {
  for allow in [true, false] {
    let pending = Registry::default().register("bot", "test", &json!(1), None, Deadline::new());
    pending.0.decide(true);
    let ticket = pending.0.clone();
    let worker = std::thread::spawn(move || ticket.await_claim());
    let (state, _) = pending
      .0
      .changed
      .wait_timeout_while(pending.0.state(), Duration::from_secs(3), |s| *s == State::Approved)
      .unwrap();
    drop(state);
    assert!(pending.0.is_ready_for_execution());
    if allow {
      assert!(pending.0.begin_execution());
    } else {
      pending.0.target_changed();
    }
    assert_eq!(worker.join().unwrap(), allow);
    assert!(!pending.0.begin_execution());
  }
}
