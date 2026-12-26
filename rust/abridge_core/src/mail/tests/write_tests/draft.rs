//! A draft identifier is not permission to submit a stale copy, or to submit the same draft twice.

use abridge_mail_net::MailNetError;
use serde_json::{Value, json};
use tokio::sync::oneshot;

use super::{Duration, Env, KEY_HEX, PASSWORD, RILEY, account_config, eventually, tuning};
use crate::mail::account::{AccountSettings, MailAccount};

fn draft(env: &Env) -> Value {
  let saved = env
    .call(
      "create_draft",
      json!({ "to": [RILEY], "subject": "Friday", "body": "See you then." }),
    )
    .unwrap();
  json!({ "message_identifier": saved["message_identifier"] })
}

fn hold_smtp(env: &Env) -> oneshot::Sender<Result<(), MailNetError>> {
  let (reply, receive) = oneshot::channel();
  env.server.state().smtp_reply = Some(receive);
  reply
}

fn wait_for_submission(env: &Env) {
  assert!(eventually(Duration::from_secs(5), || !env
    .server
    .state()
    .sent
    .is_empty()));
}

#[test]
fn discarded_or_moved_draft_cannot_be_submitted() {
  let env = Env::new(|_| {});
  let discarded = draft(&env);
  env.call("delete_draft", discarded.clone()).unwrap();
  assert!(env.call("send_draft", discarded).is_err());

  let moved = draft(&env);
  env
    .call(
      "delete_messages",
      json!({ "message_identifiers": [moved["message_identifier"]] }),
    )
    .unwrap();
  assert_eq!(env.call("send_draft", moved.clone()).unwrap_err().code, "not_a_draft");
  assert_eq!(env.call("delete_draft", moved).unwrap_err().code, "not_a_draft");
  assert_eq!(env.count("Trash"), 1);
  assert!(env.server.state().sent.is_empty());
}

#[test]
fn live_deleted_flag_overrides_cached_draft() {
  let env = Env::new(|_| {});
  let args = draft(&env);
  env.server.set_flags("Drafts", 1, &["\\Draft", "\\Deleted"]);
  assert!(env.call("send_draft", args.clone()).is_err());
  assert!(env.call("delete_draft", args).is_err());
  assert_eq!(env.server.uids("Drafts"), [1]);
  assert!(env.server.state().sent.is_empty());
}

#[test]
fn in_flight_draft_blocks_send_and_discard() {
  let env = Env::new(|_| {});
  let args = draft(&env);
  let reply = hold_smtp(&env);
  std::thread::scope(|scope| {
    let first = scope.spawn(|| env.call("send_draft", args.clone()));
    wait_for_submission(&env);
    for op in ["send_draft", "delete_draft"] {
      assert_eq!(env.call(op, args.clone()).unwrap_err().code, "draft_in_progress");
    }
    let ids = [&args["message_identifier"]];
    for (op, request) in [
      (
        "update_messages",
        json!({ "message_identifiers": ids, "flagged": true }),
      ),
      (
        "move_messages",
        json!({ "message_identifiers": ids, "mailbox": "Archive" }),
      ),
      ("delete_messages", json!({ "message_identifiers": ids })),
    ] {
      assert_eq!(env.call(op, request).unwrap_err().code, "draft_in_progress");
    }
    reply.send(Ok(())).unwrap();
    assert_eq!(first.join().unwrap().unwrap()["draft_removed"], true);
  });
  assert!(env.call("send_draft", args).is_err());
  assert_eq!(env.server.state().sent.len(), 1);
  assert_eq!(env.count("Sent"), 1);
  assert_eq!(env.count("Trash"), 0);
  assert_eq!(env.count("Archive"), 0);
}

#[test]
fn accepted_draft_stays_sent_when_cleanup_fails() {
  let env = Env::new(|_| {});
  let args = draft(&env);
  let reply = hold_smtp(&env);
  let sent = std::thread::scope(|scope| {
    let first = scope.spawn(|| env.call("send_draft", args.clone()));
    wait_for_submission(&env);
    env.server.state().mailbox_mut("Drafts").unwrap().name = "Offline".into();
    reply.send(Ok(())).unwrap();
    first.join().unwrap().unwrap()
  });
  assert_eq!(sent["status"], "sent");
  assert_eq!(sent["draft_removed"], false);
  assert!(sent["draft_removal_error"]["code"].is_string());
  assert!(
    sent["draft_removal_error"]["message"]
      .as_str()
      .unwrap()
      .contains("was sent")
  );
  env.server.state().mailbox_mut("Offline").unwrap().name = "Drafts".into();
  assert_eq!(
    env.call("send_draft", args.clone()).unwrap_err().code,
    "draft_already_sent"
  );
  assert_eq!(env.server.state().sent.len(), 1);
  env.call("delete_draft", args).unwrap();
  assert_eq!(env.count("Drafts"), 0);
}

#[test]
fn uncertain_draft_is_not_resubmitted() {
  let env = Env::new(|_| {});
  let args = draft(&env);
  hold_smtp(&env)
    .send(Err(MailNetError::SendUnconfirmed {
      reason: "lost reply".into(),
    }))
    .unwrap();
  for _ in 0..2 {
    let error = env.call("send_draft", args.clone()).unwrap_err();
    assert_eq!(error.code, "send_unconfirmed");
    assert!(error.message.contains("Sent"));
  }
  assert_eq!(env.server.state().sent.len(), 1);
  assert_eq!(env.count("Drafts"), 1);
}

#[test]
fn definite_smtp_rejection_does_not_consume_draft() {
  let env = Env::new(|_| {});
  let args = draft(&env);
  hold_smtp(&env)
    .send(Err(MailNetError::MessageRejected {
      code: 550,
      reason: "refused".into(),
    }))
    .unwrap();
  assert_eq!(
    env.call("send_draft", args.clone()).unwrap_err().code,
    "message_rejected"
  );
  assert_eq!(env.count("Drafts"), 1);
  assert_eq!(env.call("send_draft", args).unwrap()["status"], "sent");
}

#[test]
fn cancelled_submission_stays_uncertain_after_restart() {
  let env = Env::new(|_| {});
  let args = draft(&env);
  let _reply = hold_smtp(&env);
  std::thread::scope(|scope| {
    let first = scope.spawn(|| env.call("send_draft", args.clone()));
    wait_for_submission(&env);
    env.rt.block_on(env.mail.shutdown());
    assert_eq!(first.join().unwrap().unwrap_err().code, "send_unconfirmed");
  });
  let config = account_config("acct0001", PASSWORD, KEY_HEX);
  let settings = AccountSettings::from_config(config, env._dir.path()).unwrap();
  let (_cancel, receiver) = tokio::sync::watch::channel(false);
  let reopened = std::sync::Arc::new(MailAccount::new(
    settings,
    env.mail.accounts()[0].transport.clone(),
    env.rt.handle().clone(),
    receiver,
    tuning(),
  ));
  reopened.cache.open().unwrap();
  let row = args["message_identifier"]
    .as_str()
    .unwrap()
    .split_once(".m")
    .unwrap()
    .1
    .parse()
    .unwrap();
  assert_eq!(reopened.send_draft(row, None).unwrap_err().code, "send_unconfirmed");
  assert_eq!(env.server.state().sent.len(), 1);
}

#[test]
fn replacement_draft_does_not_inherit_review() {
  let env = Env::new(|_| {});
  let args = draft(&env);
  let revised = env
    .raw("Drafts", 0)
    .replace("rbrooks@example.com", "another@example.com");
  env.server.expunge("Drafts", 1);
  env.server.add("Drafts", &revised, &["\\Draft"]);
  sync_drafts(&env);
  assert_eq!(env.call("send_draft", args).unwrap_err().code, "draft_changed");
  assert!(env.server.state().sent.is_empty());
}

#[test]
fn draft_stored_with_an_extra_blank_line_is_still_the_reviewed_draft() {
  let env = Env::new(|_| {});
  env.server.state().append_blank_line = true;
  let sent = env.call("send_draft", draft(&env)).unwrap();
  assert_eq!(sent["draft_removed"], json!(true));
  assert_eq!(env.server.state().sent.len(), 1);
  assert_eq!(env.count("Drafts"), 0);

  let args = draft(&env);
  let edited = env.raw("Drafts", 0).replace("See you then.", "See you soon.");
  env.server.state().mailbox_mut("Drafts").unwrap().messages[0].raw = edited.into_bytes();
  assert_eq!(env.call("send_draft", args).unwrap_err().code, "draft_changed");
  assert_eq!(env.server.state().sent.len(), 1);
}

fn sync_drafts(env: &Env) {
  let account = &env.mail.accounts()[0];
  let mailbox = account
    .read(|s| s.mailbox_by_role(super::MailboxRole::Drafts))
    .unwrap()
    .unwrap();
  env.rt.block_on(async {
    let mut session = account.transport.connect(&account.settings).await.unwrap();
    crate::mail::sync::sync_mailbox(account, &mut session, &mailbox)
      .await
      .unwrap();
  });
}

fn external_draft(env: &Env) -> (Value, u32, String) {
  // Create the server's Drafts mailbox through the same path a real account uses.
  env.call("delete_draft", draft(env)).unwrap();
  let raw = super::message("outside", super::JORDAN, "Tuesday", "Hello", 14).replace(
    &format!("To: {}", super::JORDAN),
    &format!("To: {RILEY}\nBcc: audit@example.com"),
  );
  let uid = env.server.add("Drafts", &raw, &["\\Draft"]);
  sync_drafts(env);
  let id = super::role_id(env, super::MailboxRole::Drafts, uid);
  (json!({ "message_identifier": id }), uid, raw)
}

#[test]
fn unchanged_external_draft_reports_submitted_envelope() {
  let env = Env::new(|_| {});
  let (args, _, _) = external_draft(&env);
  let sent = env.call("send_draft", args).unwrap();
  assert_eq!(
    sent["recipients"],
    json!({ "to": [RILEY], "bcc": ["audit@example.com"] })
  );
  assert_eq!(
    env.server.state().sent[0].recipients,
    ["rbrooks@example.com", "audit@example.com"]
  );
}

#[test]
fn external_draft_replacement_does_not_inherit_review() {
  for (old, new) in [("rbrooks@example.com", "another@example.com"), ("Hello", "Later")] {
    let env = Env::new(|_| {});
    let (args, uid, raw) = external_draft(&env);
    env.server.expunge("Drafts", uid);
    env.server.add("Drafts", &raw.replace(old, new), &["\\Draft"]);
    sync_drafts(&env);
    assert_eq!(env.call("send_draft", args).unwrap_err().code, "draft_changed");
    assert!(env.server.state().sent.is_empty());
    assert_eq!(env.count("Drafts"), 1);
  }
}

#[test]
fn external_draft_of_another_size_is_refused_even_with_same_uid() {
  let env = Env::new(|_| {});
  let (args, uid, _) = external_draft(&env);
  let longer = format!("{}One more line.\r\n", env.raw("Drafts", 0));
  env.server.state().mailbox_mut("Drafts").unwrap().messages[0].raw = longer.into_bytes();
  assert_eq!(env.call("send_draft", args).unwrap_err().code, "draft_changed");
  assert!(env.server.state().sent.is_empty());
  assert_eq!(env.server.uids("Drafts"), [uid]);
}

#[test]
fn live_recipient_must_match_reviewed_draft_even_with_same_uid() {
  let env = Env::new(|_| {});
  let (args, uid, _) = external_draft(&env);
  let changed = env
    .raw("Drafts", 0)
    .replace("rbrooks@example.com", "another@example.com");
  env.server.state().mailbox_mut("Drafts").unwrap().messages[0].raw = changed.into_bytes();
  assert_eq!(env.call("send_draft", args).unwrap_err().code, "draft_changed");
  assert!(env.server.state().sent.is_empty());
  assert_eq!(env.server.uids("Drafts"), [uid]);
}

#[test]
fn reassigned_drafts_role_blocks_access_to_old_mailbox() {
  let env = Env::new(|_| {});
  let args = draft(&env);
  env.server.state().mailbox_mut("Archive").unwrap().attributes = vec!["\\Drafts".into()];
  assert_eq!(env.call("send_draft", args.clone()).unwrap_err().code, "not_a_draft");
  assert_eq!(env.call("delete_draft", args).unwrap_err().code, "not_a_draft");
  assert!(
    env
      .call("create_draft", json!({ "to": [RILEY], "body": "Private" }))
      .is_err()
  );
  assert_eq!(env.server.uids("Drafts"), [1]);
  assert!(env.server.state().sent.is_empty());
}
