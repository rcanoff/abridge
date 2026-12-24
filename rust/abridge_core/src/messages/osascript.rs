//! Runs the fixed send script. Tests replace the runner on their thread; they never start osascript.

use serde_json::Value;
use std::time::Duration;

use super::error::MessagesError;
use crate::osascript::{RunError, run_jxa};

const SEND_SCRIPT: &str = include_str!("send.js");

/// Messages can take a while to hand a file over; the child is always bounded.
const OSASCRIPT_TIMEOUT: Duration = Duration::from_secs(60);

/// What the script reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ScriptOutcome {
  /// Every send was accepted by Messages.
  Accepted { sent: u64 },
  /// Nothing was handed to Messages.
  NotStarted { number: i64, no_account: bool },
  /// A send was handed to Messages and then the script failed; `sent` were accepted before.
  DispatchFailed { number: i64, sent: u64 },
  /// The scripting API returned a different set of people, not a lookup or service error.
  ParticipantsChanged { started: bool, sent: u64 },
  /// osascript was killed at the deadline; a send may or may not have happened (often a pending consent prompt).
  TimedOut,
}

pub(crate) fn run(request: &Value) -> Result<ScriptOutcome, MessagesError> {
  #[cfg(test)]
  if let Some(result) = invoke_test_runner(request) {
    return result;
  }
  let json = serde_json::to_string(request)
    .map_err(|_| MessagesError::new("send_failed", "could not encode the send request; nothing was sent"))?;
  let finished = match run_jxa(SEND_SCRIPT, json, OSASCRIPT_TIMEOUT) {
    Ok(finished) => finished,
    Err(RunError::TimedOut) => return Ok(ScriptOutcome::TimedOut),
    Err(RunError::Spawn(_)) => {
      return Err(MessagesError::new(
        "send_failed",
        "osascript could not be started; nothing was sent",
      ));
    }
    Err(RunError::Wait(_)) => return Err(unknown_outcome()),
  };
  if finished.stderr.contains("-1743") {
    return Err(automation_denied());
  }
  if !finished.success {
    return Err(unknown_outcome());
  }
  parse_outcome(finished.stdout.trim())
}

/// Only classify errors from `run` here, before confirmation can report a failed delivery.
pub(super) fn refused_before_dispatch(outcome: &Result<ScriptOutcome, MessagesError>) -> bool {
  match outcome {
    Ok(ScriptOutcome::NotStarted { .. } | ScriptOutcome::ParticipantsChanged { started: false, .. }) => true,
    Err(error) => {
      matches!(error.code, "send_failed" | "automation_denied")
        || error.code == crate::approval::Refusal::Changed.code()
    }
    _ => false,
  }
}

pub(crate) fn parse_outcome(stdout: &str) -> Result<ScriptOutcome, MessagesError> {
  let value: Value = serde_json::from_str(stdout).map_err(|_| unknown_outcome())?;
  let sent = value.get("sent").and_then(Value::as_u64).unwrap_or(0);
  if value.get("ok").and_then(Value::as_bool) == Some(true) {
    return Ok(ScriptOutcome::Accepted { sent });
  }
  let number = value.get("number").and_then(Value::as_i64).unwrap_or(0);
  match value.get("phase").and_then(Value::as_str) {
    Some(phase @ ("not_started" | "dispatch_started")) if value["reason"] == "participants_changed" => {
      Ok(ScriptOutcome::ParticipantsChanged {
        started: phase == "dispatch_started",
        sent,
      })
    }
    Some("not_started") if value["reason"] == "target_changed" => Err(crate::approval::Refusal::Changed.into()),
    Some("not_started") => Ok(ScriptOutcome::NotStarted {
      number,
      no_account: value.get("reason").and_then(Value::as_str) == Some("no_account"),
    }),
    _ => Ok(ScriptOutcome::DispatchFailed { number, sent }),
  }
}

pub(crate) fn automation_denied() -> MessagesError {
  MessagesError::new(
    "automation_denied",
    "ABridge is not allowed to control Messages: allow it in System Settings > Privacy & Security > Automation > \
     ABridge > Messages. Nothing was sent",
  )
}

fn unknown_outcome() -> MessagesError {
  MessagesError::new(
    "send_unconfirmed",
    "osascript ended without a result; the message may have been sent. Check with messages_list_messages before \
     retrying",
  )
}

#[cfg(test)]
type TestRunner = Box<dyn Fn(&Value) -> Result<ScriptOutcome, MessagesError> + Send>;

#[cfg(test)]
thread_local! {
  static RUNNER: std::cell::RefCell<Option<TestRunner>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn invoke_test_runner(request: &Value) -> Option<Result<ScriptOutcome, MessagesError>> {
  RUNNER.with(|slot| slot.borrow().as_ref().map(|runner| runner(request)))
}

/// Replaces `run` on this thread until dropped. Tests must never reach the real Messages app.
#[cfg(test)]
pub(crate) struct RunnerGuard;

#[cfg(test)]
impl Drop for RunnerGuard {
  fn drop(&mut self) {
    RUNNER.with(|slot| *slot.borrow_mut() = None);
  }
}

#[cfg(test)]
pub(crate) fn set_runner_for_test(
  runner: impl Fn(&Value) -> Result<ScriptOutcome, MessagesError> + Send + 'static,
) -> RunnerGuard {
  RUNNER.with(|slot| *slot.borrow_mut() = Some(Box::new(runner)));
  RunnerGuard
}

#[cfg(test)]
mod tests {
  use super::{ScriptOutcome, parse_outcome};

  #[test]
  fn parses_script_results() {
    assert_eq!(
      parse_outcome(r#"{"ok":true,"sent":2}"#),
      Ok(ScriptOutcome::Accepted { sent: 2 })
    );
    assert_eq!(
      parse_outcome(r#"{"ok":false,"phase":"not_started","number":-1743,"sent":0}"#),
      Ok(ScriptOutcome::NotStarted {
        number: -1743,
        no_account: false
      })
    );
    assert_eq!(
      parse_outcome(r#"{"ok":false,"phase":"not_started","number":0,"reason":"no_account","sent":0}"#),
      Ok(ScriptOutcome::NotStarted {
        number: 0,
        no_account: true
      })
    );
    assert_eq!(
      parse_outcome(r#"{"ok":false,"phase":"dispatch_started","number":-1708,"sent":1}"#),
      Ok(ScriptOutcome::DispatchFailed { number: -1708, sent: 1 })
    );
    assert_eq!(
      parse_outcome("garbage").map_err(|error| error.code),
      Err("send_unconfirmed")
    );
  }
}
