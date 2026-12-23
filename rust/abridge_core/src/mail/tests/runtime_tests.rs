//! The supervised account task: IDLE wake-ups, auth failure, and shutdown.

use std::sync::Arc;
use std::time::Duration;

use abridge_mail_store::MailboxRole;

use super::fixture::{KEY_HEX, RILEY, account_config, eventually, message, runtime, tuning};
use crate::mail::fake::{FakeServer, FakeTransport, PASSWORD};
use crate::mail::runtime::MailRuntime;
use crate::mail::status::MailAccountState;

fn start(
  server: &Arc<FakeServer>,
  password: &str,
  rt: &tokio::runtime::Runtime,
  dir: &tempfile::TempDir,
) -> Arc<MailRuntime> {
  MailRuntime::start_with(
    vec![account_config("acct0001", password, KEY_HEX)],
    dir.path().to_str().unwrap(),
    rt.handle(),
    Arc::new(FakeTransport { server: server.clone() }),
    tuning(),
  )
  .unwrap()
}

#[test]
fn idle_wakeup_syncs_new_mail_and_shuts_down() {
  let server = FakeServer::new(true);
  server.add("INBOX", &message("m1", RILEY, "Lunch on Friday", "Noodles?", 9), &[]);
  let rt = runtime();
  let dir = tempfile::tempdir().unwrap();
  let mail = start(&server, PASSWORD, &rt, &dir);
  let account = mail.account("JPark@Example.com").unwrap();
  assert_eq!(account.identifier(), "acct0001");
  assert!(eventually(Duration::from_secs(10), || {
    let status = account.status();
    status.state == MailAccountState::Idle && status.message_count == 1 && status.indexed_count == 1
  }));
  assert!(eventually(Duration::from_secs(5), || server.commands_matching("IDLE") >= 1));

  server.add(
    "INBOX",
    &message("m2", RILEY, "Train times", "The 8:15 is cancelled.", 10),
    &[],
  );
  assert!(eventually(Duration::from_secs(10), || {
    let status = account.status();
    status.message_count == 2 && status.indexed_count == 2 && status.state == MailAccountState::Idle
  }));
  let inbox = account
    .read(|s| s.mailbox_by_role(MailboxRole::Inbox))
    .unwrap()
    .unwrap();
  assert_eq!(inbox.total, 2);

  let stopped = rt.block_on(async { tokio::time::timeout(Duration::from_secs(5), mail.shutdown()).await });
  assert!(stopped.is_ok(), "shutdown hung");
  assert_eq!(mail.statuses()[0].state, MailAccountState::Offline);
  assert!(account.ensure_body(1).is_err());
}

#[test]
fn auth_failure_stops_retrying() {
  let server = FakeServer::new(true);
  let rt = runtime();
  let dir = tempfile::tempdir().unwrap();
  let mail = start(&server, "wrong-password", &rt, &dir);
  let account = mail.account("acct0001").unwrap();
  assert!(eventually(Duration::from_secs(10), || account.status().state
    == MailAccountState::AuthFailed));
  std::thread::sleep(Duration::from_millis(300));
  assert_eq!(server.login_attempts(), 1);
  let status = account.status();
  assert!(status.last_error.is_some_and(|error| !error.contains("wrong-password")));

  let error = account
    .block_on(async { account.connected_session().await.map(|_| ()) })
    .unwrap_err();
  assert_eq!(error.code, "auth_failed");
  assert_eq!(server.login_attempts(), 1);
  rt.block_on(mail.shutdown());
  assert_eq!(mail.statuses()[0].state, MailAccountState::AuthFailed);
}

#[test]
fn shutdown_interrupts_backoff() {
  let server = FakeServer::new(true);
  let rt = runtime();
  let dir = tempfile::tempdir().unwrap();
  let mut slow = tuning();
  slow.backoff_min = Duration::from_secs(600);
  server.change(|state| state.fail_list = true);
  let mail = MailRuntime::start_with(
    vec![account_config("acct0001", PASSWORD, KEY_HEX)],
    dir.path().to_str().unwrap(),
    rt.handle(),
    Arc::new(FakeTransport { server: server.clone() }),
    slow,
  )
  .unwrap();
  assert!(eventually(Duration::from_secs(10), || mail.statuses()[0].state
    == MailAccountState::Error));
  let failure = mail.statuses().remove(0).last_error.unwrap();
  assert!(failure.contains("refused a sync request"), "{failure}");
  assert!(failure.contains("Check account access"), "{failure}");
  assert!(!failure.contains("List is unavailable"), "{failure}");
  let stopped = rt.block_on(async { tokio::time::timeout(Duration::from_secs(5), mail.shutdown()).await });
  assert!(stopped.is_ok(), "shutdown hung");
}
