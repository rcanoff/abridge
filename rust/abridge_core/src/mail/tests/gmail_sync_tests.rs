//! Gmail sync against the fake's Gmail mode: All Mail first and labels mapped by `X-GM-MSGID` without refetching
//! headers or structure, `X-GM-THRID` threads, containers and views not listed, flags shared across labels, Trash
//! leaving every label, no Sent APPEND, drafts removed everywhere, bodies starting before every label is loaded, the
//! generic known-Message-ID safeguard, and a load-time measurement (`-- --nocapture`).

use std::sync::Arc;
use std::time::{Duration, Instant};

use abridge_mail_store::{MailboxRole, Store};

use super::fixture::{Harness, JORDAN, RILEY, eventually, message, tuning};
use crate::mail::fake::FakeServer;
use crate::mail::fake::gmail::{ALL_MAIL, DRAFTS, SENT, SPAM, TRASH};
use crate::mail::ops::write::FlagWrite;
use crate::mail::sync::SyncTuning;

/// Every command line with the mailbox selected on its connection at the time (best effort across connections:
/// commands are logged in arrival order, and each SELECT names its mailbox).
fn commands_in(server: &FakeServer) -> Vec<(String, String)> {
  let mut selected = String::new();
  let mut out = Vec::new();
  for command in server.state().commands.clone() {
    if let Some(rest) = command.strip_prefix("SELECT \"") {
      selected = rest.split('"').next().unwrap_or_default().to_owned();
    }
    out.push((selected.clone(), command));
  }
  out
}

fn raw(id: &str, subject: &str, day: u32) -> String {
  message(id, RILEY, subject, &format!("Body of {subject}."), day)
}

fn gmail_server() -> Arc<FakeServer> {
  let server = FakeServer::gmail();
  server.add_label_mailbox("Work");
  server.add_label_mailbox("Receipts");
  for n in 0..10u32 {
    server.gmail_add(
      &["INBOX", "Work"],
      &raw(&format!("w{n}"), &format!("Work item {n}"), 10),
      &[],
    );
  }
  for n in 0..25u32 {
    server.gmail_add(&[], &raw(&format!("a{n}"), &format!("Archived {n}"), 3), &["\\Seen"]);
  }
  for n in 0..5u32 {
    server.gmail_add(
      &["Receipts"],
      &raw(&format!("r{n}"), &format!("Receipt {n}"), 4),
      &["\\Seen"],
    );
  }
  server.gmail_add(
    &[SENT],
    &message("s1", JORDAN, "Re: Work item 1", "Done.", 11),
    &["\\Seen"],
  );
  server.gmail_add(&[SPAM], &raw("spam1", "Bluetooth tracker deal", 9), &[]);
  server.gmail_add(&[TRASH], &raw("trash1", "Old newsletter", 2), &["\\Seen"]);
  server
}

#[test]
fn gmail_labels_map_onto_all_mail_without_refetching() {
  let server = gmail_server();
  let single = SyncTuning {
    body_connections: 1,
    ..tuning()
  };
  let h = Harness::new(server.clone(), single);
  let mut session = h.session();
  h.full_pass(&mut session);
  assert!(h.account.is_gmail());

  let boxes = h.read(|s| s.mailboxes());
  let paths: Vec<&str> = boxes.iter().map(|m| m.path.as_str()).collect();
  for hidden in ["[Gmail]", "[Gmail]/Starred", "[Gmail]/Important"] {
    assert!(!paths.contains(&hidden), "{hidden} listed: {paths:?}");
  }
  let role = |path: &str| boxes.iter().find(|m| m.path == path).and_then(|m| m.role);
  assert_eq!(role(ALL_MAIL), Some(MailboxRole::AllMail));
  assert!(!boxes.iter().any(|m| m.role == Some(MailboxRole::Archive)));

  // 10 + 25 + 5 + 1 sent + spam + trash: each message once, however many labels it has.
  assert_eq!(h.read(Store::stats).message_count, 43);
  let all_mail = h.mailbox(MailboxRole::AllMail);
  assert_eq!(all_mail.total, 41);

  // Labels after All Mail only ran the light fetch: no headers, no BODYSTRUCTURE.
  for (mailbox, command) in commands_in(&server) {
    if ["Work", "Receipts", SENT].contains(&mailbox.as_str()) && command.starts_with("UID FETCH") {
      assert!(!command.contains("BODYSTRUCTURE"), "{mailbox}: {command}");
      assert!(!command.contains("HEADER.FIELDS"), "{mailbox}: {command}");
    }
  }
  // A labelled inbox message is one row with three locations.
  let inbox = h.mailbox(MailboxRole::Inbox);
  let row = h.read(|s| s.message_at(inbox.id, 1)).unwrap();
  let detail = h.read(|s| s.message(row)).unwrap();
  let mut located: Vec<&str> = detail.locations.iter().map(|l| l.mailbox_path.as_str()).collect();
  located.sort_unstable();
  assert_eq!(located, vec!["INBOX", "Work", ALL_MAIL]);
}

#[test]
fn gmail_conversations_come_from_thread_ids() {
  let server = FakeServer::gmail();
  let first = server.gmail_add(&["INBOX"], &raw("t1", "Quarterly numbers", 9), &[]);
  let thread = server.gmail_thread_of(first);
  // No References and an unrelated subject: only Gmail's X-GM-THRID puts them together.
  server.gmail_add_in_thread(&[], &raw("t2", "Spreadsheet attached", 10), &[], thread);
  server.gmail_add(&[], &raw("t3", "Quarterly numbers", 11), &[]);
  let h = Harness::new(server, tuning());
  let mut session = h.session();
  h.full_pass(&mut session);
  let all_mail = h.mailbox(MailboxRole::AllMail);
  let thread_of = |uid: u32| {
    let row = h.read(|s| s.message_at(all_mail.id, uid)).unwrap();
    h.read(|s| s.message(row)).unwrap().thread_id
  };
  assert_eq!(thread_of(1), thread_of(2));
  assert_ne!(thread_of(1), thread_of(3));
}

#[test]
fn reviewed_gmail_trash_and_junk_bind_all_labels_including_uncached_additions() {
  use crate::approval::tests::with_review;
  use crate::mail::ops::approval::{BatchScope, CheckedBatch, Destination};

  for (role, mailbox) in [(MailboxRole::Trash, TRASH), (MailboxRole::Junk, SPAM)] {
    for changed in [false, true] {
      let server = FakeServer::gmail();
      server.add_label_mailbox("Work");
      server.add_label_mailbox("Team files");
      let message = server.gmail_add(&["INBOX", "Work"], &raw("checked", "Project", 8), &[]);
      let h = Harness::new(server.clone(), tuning());
      h.full_pass(&mut h.session());
      let row = h.row(MailboxRole::Inbox, 1).unwrap();
      let destination = Destination::existing(&h.mailbox(role));
      let (scope, display) = BatchScope::capture(&h.account, &[row], Some(destination), None).unwrap();
      let tool = if role == MailboxRole::Trash {
        "mail_delete_messages"
      } else {
        "mail_move_messages"
      };
      let result = with_review(
        tool,
        &[h.account.identifier()],
        |preview| {
          let target = &preview["messages"][0];
          assert_eq!(target["gmail_labels_before_move"], serde_json::json!(["INBOX", "Work"]));
          assert_eq!(target["removes_from_all_mailboxes"], true);
          let copies = target["copies"].as_array().unwrap();
          assert_eq!(copies.len(), 3);
          assert!(copies.iter().all(|copy| copy["selected"] == true));
          if changed {
            let mut state = server.state();
            let extra = state.mailbox_mut("INBOX").unwrap().messages[0].clone();
            state.mailbox_mut("Team files").unwrap().messages.push(extra);
          }
          true
        },
        |review| {
          review.present(display).unwrap();
          let execution = review.execution().unwrap();
          let checked = Some(CheckedBatch {
            scope: &scope,
            execution: &execution,
          });
          if role == MailboxRole::Trash {
            h.account.trash_messages(&[row], false, checked)
          } else {
            h.account.move_messages(&[row], mailbox, None, false, false, checked)
          }
        },
      );
      if changed {
        assert_eq!(result.err().unwrap().code, "approval_target_changed");
        assert_eq!(server.commands_matching("UID MOVE"), 0);
        assert!(
          server
            .gmail_labels_of(message)
            .iter()
            .any(|label| label == "Team files")
        );
      } else {
        assert!(result.unwrap()[0].error.is_none());
        assert_eq!(server.gmail_labels_of(message), [mailbox]);
      }
    }
  }
}

#[test]
fn gmail_flags_apply_once_and_trash_leaves_every_label() {
  let server = gmail_server();
  let h = Harness::new(server.clone(), tuning());
  let mut session = h.session();
  h.full_pass(&mut session);
  let inbox = h.mailbox(MailboxRole::Inbox);
  let row = h.read(|s| s.message_at(inbox.id, 2)).unwrap();

  server.state().commands.clear();
  let write = FlagWrite {
    seen: Some(true),
    flagged: Some(true),
  };
  let outcome = h.account.set_flags(&[row], write, None, false, None).unwrap();
  assert_eq!(outcome[0].changes.len(), 1);
  assert_eq!(server.commands_matching("UID STORE"), 1, "one STORE for all labels");
  let detail = h.read(|s| s.message(row)).unwrap();
  assert_eq!(detail.locations.len(), 3);
  assert!(detail.locations.iter().all(|l| l.flags.seen && l.flags.flagged));

  let gm_msgid = {
    let state = server.state();
    let inbox = state.mailboxes.iter().find(|m| m.name == "INBOX").unwrap();
    inbox.messages.iter().find(|m| m.uid == 2).unwrap().gm_msgid
  };
  h.account.trash_messages(&[row], false, None).unwrap();
  let detail = h.read(|s| s.message(row)).unwrap();
  let located: Vec<&str> = detail.locations.iter().map(|l| l.mailbox_path.as_str()).collect();
  assert_eq!(located, vec![TRASH]);
  assert_eq!(server.gmail_labels_of(gm_msgid), vec![TRASH.to_owned()]);
}

#[test]
fn gmail_send_relies_on_the_server_copy_and_drafts_leave_everywhere() {
  let server = gmail_server();
  let h = Harness::new(server.clone(), tuning());
  let mut session = h.session();
  h.full_pass(&mut session);
  server.state().commands.clear();
  let outgoing = message("out1", JORDAN, "Invoice sent", "Attached.", 12).replace('\n', "\r\n");
  let sent = h
    .account
    .send_message(outgoing.as_bytes(), &["rbrooks@example.com".to_owned()], None)
    .unwrap();
  assert_eq!(
    server.commands_matching("APPEND"),
    0,
    "Gmail files the Sent copy itself"
  );
  match sent.sent_copy {
    crate::mail::ops::send::Filed::ByServer(saved) => assert!(saved.message_id.is_some(), "{saved:?}"),
    other => panic!("expected the server's copy, got {other:?}"),
  }

  let draft = message("d1", JORDAN, "Draft reply", "Will do.", 12).replace('\n', "\r\n");
  let saved = h.account.save_draft(draft.as_bytes(), None).unwrap();
  let draft_row = saved.message_id.unwrap();
  assert_eq!(server.uids(DRAFTS).len(), 1);
  let (outcome, _) = h.account.send_draft(draft_row, None).unwrap();
  assert_eq!(outcome.draft_removed, Some(Ok(())));
  let crate::mail::ops::send::Filed::ByServer(copy) = outcome.sent_copy else {
    panic!("expected a distinct Gmail Sent copy");
  };
  assert_ne!(copy.message_id.unwrap(), draft_row);
  assert!(server.uids(SENT).contains(&copy.uid.unwrap()));
  assert!(server.uids(DRAFTS).is_empty(), "the draft is gone from Drafts");
  let left = h.read(|s| s.message(draft_row));
  assert!(
    left.as_ref().is_none_or(|detail| detail.locations.is_empty()),
    "{left:?}"
  );
}

#[test]
fn gmail_unconfirmed_sent_copy_keeps_the_draft_but_blocks_resubmission() {
  let server = gmail_server();
  let h = Harness::new(server.clone(), tuning());
  h.full_pass(&mut h.session());
  let draft = message("delayed", JORDAN, "Delayed copy", "Once.", 12).replace('\n', "\r\n");
  let saved = h.account.save_draft(draft.as_bytes(), None).unwrap();
  let row = saved.message_id.unwrap();
  server.state().delay_sent_copy = true;
  server.state().commands.clear();
  let (outcome, _) = h.account.send_draft(row, None).unwrap();
  let crate::mail::ops::send::Filed::Failed(error) = outcome.sent_copy else {
    panic!("an unobserved copy must not be reported as filed");
  };
  assert_eq!(error.code, "sent_copy_unconfirmed");
  assert!(error.message.contains("do not resend"));
  assert!(matches!(outcome.draft_removed, Some(Err(_))));
  assert_eq!(server.uids(DRAFTS), vec![saved.uid.unwrap()]);
  assert_eq!(server.commands_matching("APPEND"), 0);
  assert_eq!(h.account.send_draft(row, None).unwrap_err().code, "draft_already_sent");
  assert_eq!(server.state().sent.len(), 1);
}

#[test]
fn known_message_ids_skip_structure_on_other_servers() {
  let server = FakeServer::new(true);
  for n in 0..30u32 {
    let copy = raw(&format!("k{n}"), &format!("Filed {n}"), 5);
    server.add("INBOX", &copy, &[]);
    server.add("Archive", &copy, &["\\Seen"]);
  }
  server.add("Archive", &raw("only", "Only archived", 4), &[]);
  // One connection, so the command log reads mailbox by mailbox.
  let single = SyncTuning {
    body_connections: 1,
    ..tuning()
  };
  let h = Harness::new(server.clone(), single);
  let mut session = h.session();
  h.full_pass(&mut session);
  assert_eq!(h.read(Store::stats).message_count, 31);
  let archive: Vec<String> = commands_in(&server)
    .into_iter()
    .filter(|(mailbox, command)| mailbox == "Archive" && command.contains("BODYSTRUCTURE"))
    .map(|(_, command)| command)
    .collect();
  assert_eq!(archive.len(), 1, "{archive:?}");
  assert!(
    archive[0].starts_with("UID FETCH 31 (UID BODYSTRUCTURE)"),
    "{archive:?}"
  );
}

/// All Mail with `all` messages, `labels` label mailboxes each holding `per_label` of them, 30 in INBOX.
fn shaped(all: u32, labels: u32, per_label: u32) -> Arc<FakeServer> {
  let server = FakeServer::gmail();
  let names: Vec<String> = (0..labels).map(|n| format!("Label {n:02}")).collect();
  for name in &names {
    server.add_label_mailbox(name);
  }
  for n in 0..all {
    let mut tags: Vec<&str> = names
      .iter()
      .enumerate()
      .filter(|(index, _)| (n + *index as u32).is_multiple_of((all / per_label).max(1)))
      .map(|(_, name)| name.as_str())
      .collect();
    if n >= all - 30 {
      tags.push("INBOX");
    }
    let body = format!("Message {n}. {}", "Lorem ipsum dolor sit amet. ".repeat(10));
    let raw = message(&format!("m{n}"), RILEY, &format!("Update {n}"), &body, 1)
      .replace("10:00:00", &format!("{:02}:{:02}:00", n / 60 % 24, n % 60));
    server.gmail_add(&tags, &raw, &["\\Seen"]);
  }
  server
}

#[test]
fn bodies_start_before_every_label_is_loaded() {
  let server = shaped(400, 10, 40);
  server.state().command_delay = Duration::from_millis(5);
  let h = Harness::new(server.clone(), tuning());
  let mut session = h.session();
  h.full_pass(&mut session);
  let commands = server.state().commands.clone();
  let first_body = commands.iter().position(|c| c.contains("BODY.PEEK[]")).unwrap();
  let last_label = commands.iter().rposition(|c| c.starts_with("SELECT \"Label")).unwrap();
  assert!(
    first_body < last_label,
    "bodies waited for every label ({first_body} vs {last_label})"
  );
  assert!(h.account.headers_loaded());
  assert_eq!(h.read(Store::stats).indexed_count, 400);
}

/// Prints how long a Gmail-shaped account takes over a fake with 20 ms per command: until every message list is
/// loaded, until 100 bodies are cached, and until all are.
#[test]
fn gmail_shaped_load_time() {
  let server = shaped(1_500, 30, 150);
  server.state().command_delay = Duration::from_millis(20);
  let tuning = SyncTuning { ..tuning() };
  let h = Harness::new(server, tuning);
  let start = Instant::now();
  let task = h.rt.spawn(crate::mail::sync::run_account(h.account.clone()));
  let mut headers = None;
  let mut hundred = None;
  let done = eventually(Duration::from_secs(120), || {
    let bodies = h.read(Store::stats).indexed_count;
    if headers.is_none() && h.account.headers_loaded() {
      headers = Some(start.elapsed());
    }
    if hundred.is_none() && bodies >= 100 {
      hundred = Some(start.elapsed());
    }
    bodies == 1_500 && headers.is_some()
  });
  let all = start.elapsed();
  task.abort();
  assert!(done);
  println!(
    "gmail-shaped (1500 in All Mail, 30 labels x ~150, 20 ms/command): message lists loaded {:.1}s, 100 bodies {:.1}s, all bodies {:.1}s",
    headers.unwrap_or_default().as_secs_f64(),
    hundred.unwrap_or_default().as_secs_f64(),
    all.as_secs_f64()
  );
}

fn listed_paths(h: &Harness) -> Vec<String> {
  h.read(|s| s.mailboxes()).into_iter().map(|m| m.path).collect()
}

/// Gmail answers `LIST ... RETURN (STATUS ...)` without special-use attributes unless `SPECIAL-USE` is asked for;
/// the 2-minute probe must not bring Starred and Important back, and rows a broken probe left behind go away.
#[test]
fn probe_keeps_gmail_views_out_and_removes_stale_rows() {
  let server = gmail_server();
  let h = Harness::new(server.clone(), tuning());
  let mut session = h.session();
  h.full_pass(&mut session);
  let views = ["[Gmail]/Starred", "[Gmail]/Important"];

  server.state().commands.clear();
  let outcome = h
    .rt
    .block_on(crate::mail::sync::probe_pass(&h.account, &mut session))
    .unwrap();
  assert!(!outcome.list_changed, "{outcome:?}");
  assert_eq!(server.commands_matching("RETURN (SPECIAL-USE STATUS ("), 1);
  assert!(views.iter().all(|view| !listed_paths(&h).iter().any(|p| p == view)));

  // Rows an earlier probe stored (views listed as plain mailboxes, roles lost) are removed by the next one.
  h.account
    .cache
    .write(|s| {
      let mut inputs: Vec<_> = s
        .mailboxes()?
        .into_iter()
        .map(|m| abridge_mail_store::MailboxInput {
          path: m.path,
          delimiter: m.delimiter,
          role: m.role,
          attributes: m.attributes,
        })
        .collect();
      for view in views {
        inputs.push(abridge_mail_store::MailboxInput {
          path: view.to_owned(),
          delimiter: Some("/".to_owned()),
          role: None,
          attributes: vec!["\\HasNoChildren".to_owned()],
        });
      }
      s.sync_mailboxes(&inputs)
    })
    .unwrap();
  let outcome = h
    .rt
    .block_on(crate::mail::sync::probe_pass(&h.account, &mut session))
    .unwrap();
  assert!(outcome.list_changed);
  let paths = listed_paths(&h);
  assert!(views.iter().all(|view| !paths.iter().any(|p| p == view)), "{paths:?}");
  assert_eq!(h.mailbox(MailboxRole::AllMail).path, ALL_MAIL);
}

/// Without `SPECIAL-USE` the probe's extended LIST carries no attributes at all: Gmail's views are still recognized
/// by path, and roles still come from a plain LIST.
#[test]
fn gmail_views_are_recognized_by_path_without_attributes() {
  let server = gmail_server();
  server.state().special_use = false;
  let h = Harness::new(server.clone(), tuning());
  let mut session = h.session();
  h.full_pass(&mut session);
  for _ in 0..2 {
    h.rt
      .block_on(crate::mail::sync::probe_pass(&h.account, &mut session))
      .unwrap();
  }
  let paths = listed_paths(&h);
  for view in ["[Gmail]/Starred", "[Gmail]/Important"] {
    assert!(!paths.iter().any(|p| p == view), "{view} listed: {paths:?}");
  }
  assert_eq!(h.mailbox(MailboxRole::AllMail).path, ALL_MAIL);
  assert_eq!(h.mailbox(MailboxRole::Sent).path, SENT);
}
