//! The only SMTP and IMAP endpoints here are the in-process fake servers.
use super::*;
use crate::approval::tests::with_review;

fn reviewed(
  mail: &MailRuntime,
  operation: &str,
  args: Value,
  decide: impl Fn(Value) -> bool + Sync + Send,
) -> Result<Value, MailError> {
  let name = match operation {
    "send_message" => "mail_send_message",
    "create_draft" => "mail_create_draft",
    "send_draft" => "mail_send_draft",
    "delete_draft" => "mail_delete_draft",
    "move_messages" => "mail_move_messages",
    "update_messages" => "mail_update_messages",
    "delete_messages" => "mail_delete_messages",
    "export_messages" => "mail_export_messages",
    _ => panic!("expected a write"),
  };
  with_review(name, &["acct0001"], decide, |review| {
    crate::mail::tools::call(mail, operation, &args, &NoProvider, false, Some(review)).map(|output| output.payload)
  })
}

#[test]
fn identical_names_do_not_hide_file_message_or_forward_provenance() {
  let env = Env::new(|_| {});
  let tmp = tempfile::tempdir().unwrap();
  let a = tmp.path().join("work/notes.txt");
  let b = tmp.path().join("home/notes.txt");
  for path in [&a, &b] {
    std::fs::create_dir(path.parent().unwrap()).unwrap();
    std::fs::write(path, b"identical").unwrap();
  }
  let message = env.inbox_id(2);
  let original = env.call("get_message", json!({"message_identifier":message})).unwrap();
  let file = original["attachments"][0]["attachment_identifier"].as_str().unwrap();
  let attached = env.inbox_id(1);
  let args = json!({"to":[RILEY], "body":"See attached", "forward_message_identifier":message,
    "attachment_paths":[a,b], "attach_message_identifiers":[attached], "attach_attachment_identifiers":[file]});
  let result = reviewed(&env.mail, "send_message", args, |preview| {
    let files = &preview["files"];
    assert_eq!(files[0]["source"]["resolved_path"], json!(a.canonicalize().unwrap()));
    assert_eq!(files[1]["source"]["resolved_path"], json!(b.canonicalize().unwrap()));
    assert_eq!(files[2]["source"]["attached_message"], attached);
    assert_eq!(files[3]["source"]["attachment"], file);
    assert_eq!(files[3]["source"]["message"], message);
    assert_eq!(files[4]["source"]["forwarded_message"], message);
    false
  });
  assert_eq!(result.unwrap_err().code, "approval_denied");
  assert!(env.server.state().sent.is_empty());
}

#[test]
fn composed_send_uses_reviewed_envelope_files_and_bytes() {
  let env = Env::new(|_| {});
  let tmp = tempfile::tempdir().unwrap();
  let path = tmp.path().join("invite.txt");
  std::fs::write(&path, "original").unwrap();
  let args =
    json!({"to":[RILEY], "bcc":[JORDAN], "body":"Friday at noon", "subject":"Plans", "attachment_paths":[path]});
  for op in ["send_message", "create_draft"] {
    let error = reviewed(&env.mail, op, args.clone(), |preview| {
      assert_eq!(preview["subject"], "Plans");
      assert_eq!(preview["files"][0]["name"], "invite.txt");
      assert_eq!(preview["files"][0]["source"]["requested_path"], json!(path));
      assert_eq!(
        preview["files"][0]["source"]["resolved_path"],
        json!(path.canonicalize().unwrap())
      );
      assert!(preview["body"].as_str().unwrap().contains("Friday at noon"));
      assert_eq!(preview["bcc"][0], JORDAN);
      assert!(!preview.to_string().contains(PASSWORD));
      assert!(!preview.to_string().contains(KEY_HEX));
      false
    })
    .unwrap_err();
    assert_eq!(error.code, "approval_denied");
  }
  assert!(env.server.state().mailbox_mut("Drafts").is_none());
  let sent = reviewed(&env.mail, "send_message", args, |preview| {
    assert_eq!(preview["envelope"], json!(["rbrooks@example.com", "jpark@example.com"]));
    assert!(env.server.state().sent.is_empty());
    std::fs::write(&path, "different").unwrap();
    true
  })
  .unwrap();
  assert_eq!(sent["status"], "sent");
  let state = env.server.state();
  assert_eq!(state.sent.len(), 1);
  let parsed = abridge_mail_content::parse(&state.sent[0].bytes, &Default::default()).unwrap();
  assert_eq!(parsed.attachments[0].bytes, b"original");
  assert!(parsed.headers.bcc.is_empty());
}

#[test]
fn changed_live_draft_is_neither_claimed_nor_deleted() {
  let env = Env::new(|_| {});
  for op in ["send_draft", "delete_draft"] {
    let saved = env
      .call(
        "create_draft",
        json!({"to":[RILEY],"subject":"Plans","body":"Meet at noon"}),
      )
      .unwrap();
    let args = json!({"message_identifier":saved["message_identifier"]});
    let raw = env.raw("Drafts", 0);
    let error = reviewed(&env.mail, op, args.clone(), |preview| {
      assert_eq!(preview["subject"], "Plans");
      assert!(preview["body"].as_str().unwrap().contains("Meet at noon"));
      assert!(raw.contains("noon"));
      env.server.state().mailbox_mut("Drafts").unwrap().messages[0].raw = raw.replace("noon", "dusk").into_bytes();
      true
    })
    .unwrap_err();
    assert_eq!(error.code, "approval_target_changed");
    assert!(env.server.state().sent.is_empty());
    assert_eq!(env.count("Drafts"), 1);
    env.server.state().mailbox_mut("Drafts").unwrap().messages[0].raw = raw.into_bytes();
    reviewed(&env.mail, "delete_draft", args, |_| true).unwrap();
    assert_eq!(env.count("Drafts"), 0);
  }
}

#[test]
fn draft_send_decline_does_not_reserve_and_redirected_sent_role_refuses() {
  let env = Env::new(|_| {});
  let saved = reviewed(
    &env.mail,
    "create_draft",
    json!({"to":[RILEY],"bcc":[JORDAN],"subject":"Plans","body":"Friday"}),
    |_| true,
  )
  .unwrap();
  let args = json!({"message_identifier":saved["message_identifier"]});
  assert_eq!(
    reviewed(&env.mail, "send_draft", args.clone(), |_| false)
      .unwrap_err()
      .code,
    "approval_denied"
  );
  let result = reviewed(&env.mail, "send_draft", args.clone(), |preview| {
    assert_eq!(preview["bcc"][0], JORDAN);
    env.server.state().mailbox_mut("Sent").unwrap().name = "Redirected".into();
    true
  });
  assert_eq!(result.unwrap_err().code, "approval_target_changed");
  assert!(env.server.state().sent.is_empty());
  env.server.state().mailbox_mut("Redirected").unwrap().name = "Sent".into();
  let sent = reviewed(&env.mail, "send_draft", args, |_| true).unwrap();
  assert_eq!(sent["status"], "sent");
  assert_eq!(sent["draft_removed"], true);
  assert_eq!(env.count("Drafts"), 0);
  assert_eq!(env.count("Sent"), 1);
  assert_eq!(env.server.state().sent.len(), 1);
}

#[test]
fn batch_review_binds_all_accounts_but_not_unrelated_tools_or_dry_runs() {
  let first = Env::new(|_| {});
  let second = Env::new(|config| {
    config.identifier = "acct0002".into();
    config.address = "other@example.com".into();
  });
  let both = MailRuntime::without_sync(vec![
    first.mail.accounts()[0].clone(),
    second.mail.accounts()[0].clone(),
  ]);
  let one = first.inbox_id(1);
  let two = second.inbox_id(1).replace("acct0001", "acct0002");
  let args = json!({"message_identifiers":[one,two], "flagged":true});
  let mut dry = args.clone();
  dry["dry_run"] = json!(true);
  reviewed(&both, "update_messages", dry, |_| panic!("dry run")).unwrap();
  let error = reviewed(&both, "update_messages", args, |preview| {
    assert!(preview.to_string().contains(&one));
    assert!(preview.to_string().contains(&two));
    false
  })
  .unwrap_err();
  assert_eq!(error.code, "approval_denied");
  for env in [&first, &second] {
    assert!(!env.server.flags_of("INBOX", 1).unwrap().contains(&"\\Flagged".into()));
  }
  let direct = reviewed(
    &both,
    "update_messages",
    json!({"message_identifiers":[two],"read":true}),
    |_| panic!("Allow account"),
  )
  .unwrap();
  assert_eq!(direct["updated"], json!([two]));
  let result = reviewed(
    &first.mail,
    "update_messages",
    json!({"message_identifiers":[one], "read":true}),
    |_| true,
  )
  .unwrap();
  assert_eq!(result["updated"], json!([one]));
}

#[test]
fn changed_copies_and_changed_trash_cannot_redirect_a_review() {
  let env = Env::new(|_| {});
  let id = env.inbox_id(1);
  let args = json!({"message_identifiers":[id]});
  let changed = reviewed(&env.mail, "delete_messages", args.clone(), |preview| {
    assert!(preview.to_string().contains("Trash"));
    env.server.state().mailbox_mut("Trash").unwrap().uidvalidity += 1;
    true
  })
  .unwrap_err();
  assert_eq!(changed.code, "approval_target_changed");
  assert_eq!(env.count("Trash"), 0);
  let args = json!({"message_identifiers":[id],"mailbox":"NewFolder","create_mailbox":true});
  let result = reviewed(&env.mail, "move_messages", args, |_| {
    env
      .call("move_messages", json!({"message_identifiers":[id],"mailbox":"Archive"}))
      .unwrap();
    true
  });
  assert_eq!(result.unwrap_err().code, "approval_target_changed");
  assert!(env.server.state().mailbox_mut("NewFolder").is_none());
  assert_eq!(env.count("Archive"), 1);
}

#[test]
fn cancelled_export_produces_no_files() {
  let env = Env::new(|_| {});
  let id = env.inbox_id(1);
  let denied = reviewed(
    &env.mail,
    "export_messages",
    json!({"message_identifiers":[id], "title":"Friday"}),
    |preview| {
      assert!(preview.to_string().contains(&id));
      assert!(preview.to_string().contains("Friday"));
      false
    },
  );
  assert_eq!(denied.unwrap_err().code, "approval_denied");
}

#[test]
fn reviewed_export_checks_live_sources_before_creating_the_destination() {
  let env = Env::new(|_| {});
  let destination = std::sync::OnceLock::new();
  let args = json!({"message_identifiers":[env.inbox_id(1),env.inbox_id(2)], "title":"Stale export", "format":"eml"});
  let result = reviewed(&env.mail, "export_messages", args, |preview| {
    destination
      .set(std::path::PathBuf::from(preview["destination"].as_str().unwrap()))
      .unwrap();
    env.server.expunge("INBOX", 2);
    true
  });
  assert_eq!(result.unwrap_err().code, "approval_target_changed");
  assert!(!destination.get().unwrap().parent().unwrap().exists());
}

#[test]
fn an_expunged_source_cannot_create_a_new_folder() {
  let env = Env::new(|_| {});
  let args = json!({"message_identifiers":[env.inbox_id(1)], "mailbox":"Unwanted", "create_mailbox":true});
  let result = reviewed(&env.mail, "move_messages", args, |_| {
    env.server.expunge("INBOX", 1);
    true
  });
  assert!(result.is_err());
  assert!(env.server.state().mailbox_mut("Unwanted").is_none());
}

#[test]
fn changing_sent_after_submission_does_not_redirect_or_retry() {
  let env = Env::new(|_| {});
  let (reply, receive) = tokio::sync::oneshot::channel();
  env.server.state().smtp_reply = Some(receive);
  let result = std::thread::scope(|scope| {
    let sending = scope.spawn(|| {
      reviewed(
        &env.mail,
        "send_message",
        json!({"to":[RILEY], "subject":"Example", "body":"Test"}),
        |_| true,
      )
    });
    assert!(eventually(Duration::from_secs(5), || !env
      .server
      .state()
      .sent
      .is_empty()));
    env.server.state().mailbox_mut("Sent").unwrap().uidvalidity += 1;
    reply.send(Ok(())).unwrap();
    sending.join().unwrap().unwrap()
  });
  assert_eq!(result["status"], "sent");
  assert_eq!(result["sent_copy"], "failed");
  assert!(result["sent_copy_error"].to_string().contains("do not resend"));
  assert_eq!(env.count("Sent"), 0);
  assert_eq!(env.server.state().sent.len(), 1);
}

#[test]
fn trash_never_displays_an_ignored_source() {
  let env = Env::new(|_| {});
  let args = json!({"message_identifiers":[env.inbox_id(1)], "source_mailbox":"Archive"});
  let error = reviewed(&env.mail, "delete_messages", args, |_| panic!("ignored source")).unwrap_err();
  assert_eq!(error.code, "invalid_arguments");
  assert_eq!(env.count("Trash"), 0);
}

#[test]
fn cancelled_reserved_draft_can_be_reviewed_again_without_a_duplicate_send() {
  let env = Env::new(|_| {});
  let saved = env
    .call(
      "create_draft",
      json!({"to":[RILEY], "subject":"Example", "body":"Test"}),
    )
    .unwrap();
  let account = &env.mail.accounts()[0];
  let row: i64 = saved["message_identifier"]
    .as_str()
    .unwrap()
    .split_once(".m")
    .unwrap()
    .1
    .parse()
    .unwrap();
  let detail = account.message_detail(row).unwrap();
  let draft = detail
    .locations
    .iter()
    .find(|l| l.mailbox_role == Some(MailboxRole::Drafts))
    .unwrap();
  let raw = env.raw("Drafts", 0);
  with_review(
    "mail_send_draft",
    &["acct0001"],
    |_| true,
    |review| {
      review.present(json!({"draft": row})).unwrap();
      let execution = review.execution().unwrap();
      let reservation = account
        .cache
        .write(|s| s.claim_draft(row, draft, raw.as_bytes()))
        .unwrap();
      review.ticket.cancel();
      let refused = account
        .submit_reserved(reservation, || {
          execution.start()?;
          panic!("a cancelled draft must not reach SMTP")
        })
        .unwrap_err();
      assert_eq!(refused.code, "approval_cancelled");
    },
  );
  assert!(env.server.state().sent.is_empty());
  let args = json!({"message_identifier":saved["message_identifier"]});
  let outcome = reviewed(&env.mail, "send_draft", args, |_| true).unwrap();
  assert_eq!(outcome["status"], "sent");
  assert_eq!(env.server.state().sent.len(), 1);
}
