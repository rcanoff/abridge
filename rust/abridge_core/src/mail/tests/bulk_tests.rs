//! Bulk management and compose additions against the fake server with iCloud's mailbox names (`Deleted Messages`,
//! `Junk`): search selections, dry runs, the narrowing rule, the cap, undo, `create_mailbox`, attached messages
//! and files, replying to a thread, and the attachment size limit.

use std::sync::Arc;

use abridge_mail_store::MailboxRole;
use serde_json::{Value, json};

use super::fixture::{Harness, JORDAN, RILEY, message, tuning};
use crate::config::{ProviderRequest, ProviderResponse};
use crate::mail::error::MailError;
use crate::mail::fake::{FakeMailbox, FakeServer};
use crate::mail::runtime::MailRuntime;
use crate::providers::ProviderBridge;

struct NoProvider;

impl ProviderBridge for NoProvider {
  fn call_provider(&self, _request: ProviderRequest) -> ProviderResponse {
    ProviderResponse {
      ok: false,
      payload_json: "{}".into(),
      error_json: None,
    }
  }
}

const VERIZON: &str = "Verizon Wireless <bill@verizon.example.com>";
const PRIZE: &str = "Prize Desk <winner@prize.example.net>";

struct Env {
  h: Harness,
  mail: Arc<MailRuntime>,
}

impl Env {
  fn call(&self, operation: &str, arguments: Value) -> Result<Value, MailError> {
    crate::mail::tools::call(&self.mail, operation, &arguments, &NoProvider, false, None).map(|output| output.payload)
  }

  fn ok(&self, operation: &str, arguments: Value) -> Value {
    self.call(operation, arguments).unwrap()
  }

  fn count(&self, mailbox: &str) -> usize {
    self.h.server.uids(mailbox).len()
  }

  fn inbox_id(&self, uid: u32) -> String {
    format!("acct0001.m{}", self.h.row(MailboxRole::Inbox, uid).unwrap())
  }

  fn undo(&self, result: &Value) {
    let undo = &result["undo"];
    let calls = undo["calls"]
      .as_array()
      .map_or_else(|| std::slice::from_ref(undo), Vec::as_slice);
    for call in calls {
      let operation = call["tool"].as_str().unwrap().strip_prefix("mail_").unwrap();
      assert!(call["arguments"].get("search").is_none());
      let restored = self.ok(operation, call["arguments"].clone());
      assert!(restored.get("failed").is_none(), "{restored}");
    }
  }
}

/// iCloud's names: Trash is `Deleted Messages`, spam is `Junk`.
fn env(seed: impl FnOnce(&FakeServer)) -> Env {
  let server = FakeServer::new(true);
  server.change(|state| {
    if let Some(trash) = state.mailbox_mut("Trash") {
      trash.name = "Deleted Messages".to_owned();
    }
    state.mailboxes.push(FakeMailbox {
      name: "Junk".to_owned(),
      attributes: vec!["\\HasNoChildren".to_owned(), "\\Junk".to_owned()],
      uidvalidity: 600,
      uidnext: 1,
      highestmodseq: 1,
      messages: Vec::new(),
      expunged: Vec::new(),
    });
  });
  seed(&server);
  let h = Harness::new(server, tuning());
  let mut session = h.session();
  h.full_pass(&mut session);
  let mail = MailRuntime::without_sync(vec![h.account.clone()]);
  Env { h, mail }
}

fn inbox(server: &FakeServer) {
  server.add(
    "INBOX",
    &message("v1", VERIZON, "Your bill is ready", "Amount due: 80.", 3),
    &[],
  );
  server.add(
    "INBOX",
    &message("v2", VERIZON, "Autopay scheduled", "We will charge 80.", 5),
    &[],
  );
  server.add("INBOX", &message("p1", PRIZE, "You won a cruise", "Claim now.", 6), &[]);
  server.add("INBOX", &message("lunch", RILEY, "Lunch on Friday", "Noodles?", 7), &[]);
}

#[test]
fn delete_all_from_a_sender_then_recover_from_trash() {
  let env = env(inbox);
  let ids = json!([env.inbox_id(2), env.inbox_id(1)]);
  let dry = env.ok(
    "delete_messages",
    json!({ "search": { "from": "verizon" }, "dry_run": true }),
  );
  assert_eq!(dry["dry_run"], true);
  assert_eq!(dry["matched"], 2);
  assert_eq!(dry["would_be_deleted"], 2);
  assert_eq!(dry["message_identifiers"], ids);
  assert_eq!(dry["by_sender"][0]["count"], 2);
  assert_eq!(env.count("INBOX"), 4, "a dry run changes nothing");

  let deleted = env.ok("delete_messages", json!({ "search": { "from": "verizon" } }));
  assert_eq!(deleted["deleted"], 2, "{deleted}");
  assert_eq!(deleted["deletion"], "trash");
  assert_eq!(deleted["sample"].as_array().unwrap().len(), 2);
  assert_eq!(deleted["date_range"]["oldest"], "2026-11-03T10:00:00Z");
  assert_eq!(env.count("Deleted Messages"), 2);
  let undo = &deleted["undo"];
  assert_eq!(undo["tool"], "mail_move_messages");
  assert_eq!(undo["arguments"]["message_identifiers"], ids);
  assert_eq!(undo["arguments"]["mailbox"], "INBOX");

  env.undo(&deleted);
  assert_eq!(env.count("Deleted Messages"), 0);
  assert_eq!(env.count("INBOX"), 4);
}

#[test]
fn preview_and_undo_skip_earlier_trash_and_restore_each_source() {
  let env = env(|server| {
    server.add(
      "Deleted Messages",
      &message("old", VERIZON, "Weekly digest", "Old", 7),
      &["\\Seen"],
    );
    server.add(
      "INBOX",
      &message("new", VERIZON, "Weekly digest", "New", 6),
      &["\\Flagged"],
    );
    server.add(
      "Archive",
      &message("filed", VERIZON, "Weekly digest", "Filed", 5),
      &["\\Seen"],
    );
  });
  let inbox = env.inbox_id(1);
  let archive = format!("acct0001.m{}", env.h.row(MailboxRole::Archive, 1).unwrap());
  let search = json!({"mailbox":"everywhere", "subject":"Weekly digest"});
  let preview = env.ok("delete_messages", json!({"search":search, "dry_run":true}));
  assert_eq!(preview["matched"], 3);
  assert_eq!(preview["would_be_unchanged"], 1);
  assert_eq!(preview["message_identifiers"], json!([inbox, archive]));
  assert_eq!(preview["sample"].as_array().unwrap().len(), 2);
  assert_eq!(env.count("Deleted Messages"), 1);

  let result = env.ok("delete_messages", json!({"search":search}));
  assert_eq!(result["deleted"], 2);
  assert_eq!(result["unchanged"], 1);
  assert_eq!(env.h.server.uids("Deleted Messages"), [1, 2, 3]);
  env.undo(&result);
  assert_eq!(env.h.server.uids("Deleted Messages"), [1]);
  assert_eq!(env.inbox_id(2), inbox);
  assert_eq!(env.h.server.flags_of("INBOX", 2).unwrap(), ["\\Flagged"]);
  assert_eq!(env.h.server.flags_of("Archive", 2).unwrap(), ["\\Seen"]);
}

#[test]
fn partial_move_only_undoes_confirmed_destination_uids() {
  let env = env(|server| {
    inbox(server);
    server.add(
      "Deleted Messages",
      &message("old", VERIZON, "Your bill is ready", "Old", 4),
      &[],
    );
  });
  let missing = env.inbox_id(2);
  let moved = env.inbox_id(1);
  env.h.server.expunge("INBOX", 2);
  let result = env.ok("delete_messages", json!({"search":{"from":"verizon"}}));
  assert_eq!(result["deleted"], 1, "{result}");
  assert_eq!(result["failed"][0]["identifier"], missing);
  assert_eq!(result["undo"]["arguments"]["message_identifiers"], json!([moved]));
  assert_eq!(env.h.server.uids("Deleted Messages"), [1, 2]);
  env.undo(&result);
  assert_eq!(env.h.server.uids("Deleted Messages"), [1]);
  assert_eq!(env.inbox_id(5), moved);
}

#[test]
fn live_deleted_uids_are_excluded_from_both_preview_and_move() {
  let env = env(inbox);
  let one = env.inbox_id(1);
  let two = env.inbox_id(2);
  env.h.server.set_flags("INBOX", 2, &["\\Deleted"]);
  for dry_run in [true, false] {
    let result = env.ok(
      "delete_messages",
      json!({"search":{"from":"verizon"}, "dry_run":dry_run}),
    );
    assert_eq!(result["failed"][0]["identifier"], two);
    if dry_run {
      assert_eq!(result["message_identifiers"], json!([one]));
    } else {
      assert_eq!(result["undo"]["arguments"]["message_identifiers"], json!([one]));
    }
  }
  assert_eq!(env.h.server.uids("INBOX"), [2, 3, 4]);
}

#[test]
fn partial_copy_failure_keeps_the_live_target_in_preview() {
  let env = env(|server| {
    let raw = message("duplicate", RILEY, "Shared", "Two copies", 3);
    server.add("Archive", &raw, &[]);
    server.add("INBOX", &raw, &[]);
  });
  let id = env.inbox_id(1);
  env.h.server.expunge("Archive", 1);
  for dry_run in [true, false] {
    let result = env.ok(
      "update_messages",
      json!({"message_identifiers":[id], "read":true, "dry_run":dry_run}),
    );
    assert_eq!(result["failed"][0]["identifier"], id);
    let targets = if dry_run { "message_identifiers" } else { "updated" };
    assert_eq!(result[targets], json!([id]));
  }
  assert_eq!(env.h.server.flags_of("INBOX", 1).unwrap(), ["\\Seen"]);
}

#[test]
fn undo_targets_the_changed_uid_even_with_identical_copies() {
  let env = env(|server| {
    let raw = message("duplicate", RILEY, "Shared", "Three copies", 3);
    server.add("INBOX", &raw, &["\\Seen"]);
    server.add("INBOX", &raw, &[]);
    server.add("INBOX", &raw, &[]);
  });
  let id = env.inbox_id(1);
  let result = env.ok("update_messages", json!({"message_identifiers":[id], "read":true}));
  env.undo(&result);
  assert_eq!(env.h.server.flags_of("INBOX", 1).unwrap(), ["\\Seen"]);
  for uid in [2, 3] {
    assert!(env.h.server.flags_of("INBOX", uid).unwrap().is_empty());
  }
}

#[test]
fn move_undo_restores_the_original_copy_alongside_its_twin() {
  let env = env(|server| {
    let raw = message("duplicate", RILEY, "Duplicates", "Two copies", 3);
    server.add("INBOX", &raw, &["\\Seen"]);
    server.add("INBOX", &raw, &[]);
  });
  let id = env.inbox_id(1);
  let result = env.ok("delete_messages", json!({"message_identifiers":[id]}));
  assert_eq!(env.count("Deleted Messages"), 1);
  env.undo(&result);
  assert_eq!(env.count("Deleted Messages"), 0);
  let restored = env.h.server.uids("INBOX");
  assert_eq!(restored.len(), 2);
  assert_eq!(
    restored
      .iter()
      .filter(|&&uid| env.h.server.flags_of("INBOX", uid).unwrap() == ["\\Seen"])
      .count(),
    1
  );
}

#[test]
fn stale_move_undo_rejects_replaced_uid_and_generation() {
  for reset in [true, false] {
    let env = env(|server| {
      inbox(server);
      server.add(
        "Archive",
        &message("v1", VERIZON, "Your bill is ready", "Amount due: 80.", 3),
        &[],
      );
    });
    let id = env.inbox_id(1);
    let result = env.ok("delete_messages", json!({"message_identifiers":[id]}));
    if reset {
      env.h.server.reset_uidvalidity("Deleted Messages", 888, 1);
    } else {
      env.h.server.expunge("Deleted Messages", 1);
      env.h.server.add(
        "Deleted Messages",
        &message("v1", VERIZON, "Your bill is ready", "Amount due: 80.", 3),
        &[],
      );
    }
    env.h.sync(&mut env.h.session(), MailboxRole::Trash);
    let error = env
      .call("move_messages", result["undo"]["arguments"].clone())
      .unwrap_err();
    assert_eq!(error.code, "source_mailbox_changed");
    assert_eq!(env.count("Deleted Messages"), 1);
  }
}

#[test]
fn rejected_second_store_keeps_the_first_flag_change_reversible() {
  let env = env(|server| {
    inbox(server);
    server.set_flags("INBOX", 1, &["\\Flagged"]);
  });
  env.h.server.state().fail_write = Some((2, crate::mail::fake::WriteFailure::Reject));
  let id = env.inbox_id(1);
  let result = env.ok(
    "update_messages",
    json!({"message_identifiers":[id], "read":true, "flagged":false}),
  );
  assert_eq!(result["updated"], json!([id]));
  assert_eq!(result["failed"][0]["identifier"], id);
  assert!(
    !result["failed"][0]["message"]
      .as_str()
      .unwrap()
      .contains("nothing was changed")
  );
  assert_eq!(result["undo"]["arguments"]["read"], false);
  assert!(result["undo"]["arguments"].get("flagged").is_none());
  env.undo(&result);
  assert_eq!(env.h.server.flags_of("INBOX", 1).unwrap(), ["\\Flagged"]);
}

#[test]
fn interrupted_store_only_marks_pending_copies_unconfirmed() {
  let env = env(|server| {
    inbox(server);
    server.set_flags("INBOX", 1, &["\\Flagged"]);
  });
  let one = env.inbox_id(1);
  let two = env.inbox_id(2);
  env.h.server.state().fail_write = Some((2, crate::mail::fake::WriteFailure::Stop(env.h.cancel_signal())));
  let result = env.ok(
    "update_messages",
    json!({"message_identifiers":[one,two], "read":true, "flagged":false}),
  );
  let updated = result["updated"].as_array().unwrap();
  assert!(updated.contains(&json!(one)) && updated.contains(&json!(two)));
  assert_eq!(result["failed"].as_array().unwrap().len(), 1);
  assert_eq!(result["failed"][0]["identifier"], one);
  assert_eq!(result["failed"][0]["code"], "flags_unconfirmed");
  assert_eq!(result["undo"]["arguments"]["message_identifiers"], result["updated"]);
}

#[test]
fn rejected_move_chunk_does_not_hide_earlier_copyuids() {
  let env = env(|server| {
    for n in 0..400 {
      server.change(|state| state.mailbox_mut("INBOX").unwrap().uidnext = 1_000_000_000 + 2 * n);
      server.add(
        "INBOX",
        &message(&format!("v{n}"), VERIZON, "Digest", "Summary", 3),
        &[],
      );
    }
  });
  env.h.server.state().fail_write = Some((2, crate::mail::fake::WriteFailure::Reject));
  let result = env.ok("delete_messages", json!({"search":{"subject":"Digest"}}));
  let changed = env.count("Deleted Messages");
  assert!((1..400).contains(&changed));
  assert_eq!(result["deleted"], changed);
  assert_eq!(result["failed"].as_array().unwrap().len(), 400 - changed);
  env.undo(&result);
  assert_eq!(env.count("INBOX"), 400);
}

#[test]
fn cancellation_keeps_completed_mailbox_undo_and_marks_interrupted_write() {
  let env = env(|server| {
    server.add("INBOX", &message("one", VERIZON, "Digest", "Inbox", 6), &[]);
    server.add("Archive", &message("two", VERIZON, "Digest", "Archived", 5), &[]);
  });
  env.h.server.state().fail_write = Some((2, crate::mail::fake::WriteFailure::Stop(env.h.cancel_signal())));
  let result = env.ok(
    "delete_messages",
    json!({"search":{"mailbox":"everywhere","subject":"Digest"}}),
  );
  assert_eq!(result["deleted"], 1);
  assert_eq!(result["failed"][0]["code"], "move_unconfirmed");
  assert_eq!(
    result["undo"]["arguments"]["message_identifiers"],
    json!([result["sample"][0]["message_identifier"]])
  );
}

#[test]
fn ineffective_filters_never_widen_a_write() {
  let env = env(inbox);
  for key in ["subject", "query", "from", "to"] {
    for text in ["  ", "!!!", "\"\" @ —"] {
      let error = env
        .call("delete_messages", json!({"search":{(key):text, "unread":true}}))
        .unwrap_err();
      assert_eq!(error.code, "invalid_arguments", "{key}: {text}");
    }
  }
  for key in ["after", "before", "attachment_kind", "account", "mailbox"] {
    assert_eq!(
      env
        .call("delete_messages", json!({"search":{(key):" ", "flagged":false}}))
        .unwrap_err()
        .code,
      "invalid_arguments"
    );
  }
  assert_eq!(env.count("INBOX"), 4);
  let preview = env.ok("delete_messages", json!({"search":{"flagged":false}, "dry_run":true}));
  assert_eq!(preview["would_be_deleted"], 4);
}

#[test]
fn update_undo_restores_only_changed_flags_from_each_message() {
  let env = env(|server| {
    inbox(server);
    server.set_flags("INBOX", 1, &["\\Seen"]);
    server.set_flags("INBOX", 2, &["\\Flagged"]);
    server.set_flags("INBOX", 3, &["\\Seen", "\\Flagged"]);
  });
  let mut args =
    json!({"search":{"mailbox":"inbox", "has_attachment":false}, "read":true, "flagged":true, "dry_run":true});
  let preview = env.ok("update_messages", args.clone());
  assert_eq!(preview["would_be_unchanged"], 1);
  assert_eq!(
    preview["message_identifiers"],
    json!([env.inbox_id(4), env.inbox_id(2), env.inbox_id(1)])
  );
  assert_eq!(env.h.server.commands_matching("UID STORE"), 0);
  env.h.server.expunge("INBOX", 4);
  args["dry_run"] = json!(false);
  let result = env.ok("update_messages", args);
  assert_eq!(result["updated"], 2, "{result}");
  assert_eq!(result["unchanged"], 1);
  assert_eq!(result["failed"][0]["identifier"], env.inbox_id(4));
  env.undo(&result);
  assert_eq!(env.h.server.flags_of("INBOX", 1).unwrap(), ["\\Seen"]);
  assert_eq!(env.h.server.flags_of("INBOX", 2).unwrap(), ["\\Flagged"]);
  assert_eq!(env.h.server.flags_of("INBOX", 3).unwrap(), ["\\Seen", "\\Flagged"]);
}

#[test]
fn flag_undo_uses_server_state_not_stale_cache() {
  let env = env(inbox);
  env.h.server.set_flags("INBOX", 1, &["\\Seen"]);
  let result = env.ok("update_messages", json!({"search":{"from":"verizon"}, "read":true}));
  assert_eq!(result["updated"], 1);
  assert_eq!(result["unchanged"], 1);
  env.undo(&result);
  assert_eq!(env.h.server.flags_of("INBOX", 1).unwrap(), ["\\Seen"]);
  assert!(env.h.server.flags_of("INBOX", 2).unwrap().is_empty());
}

#[test]
fn undo_preserves_distinct_flags_on_copies_and_never_chases_a_moved_message() {
  let env = env(|server| {
    let raw = message("shared", VERIZON, "Weekly digest", "Copies", 6);
    server.add("INBOX", &raw, &["\\Seen"]);
    server.add("Archive", &raw, &["\\Flagged"]);
  });
  let id = env.inbox_id(1);
  let update = env.ok(
    "update_messages",
    json!({"message_identifiers":[id], "read":true, "flagged":true}),
  );
  env.undo(&update);
  assert_eq!(env.h.server.flags_of("INBOX", 1).unwrap(), ["\\Seen"]);
  assert_eq!(env.h.server.flags_of("Archive", 1).unwrap(), ["\\Flagged"]);

  let deleted = env.ok("delete_messages", json!({"message_identifiers":[id]}));
  env.undo(&deleted);
  assert_eq!(env.h.server.flags_of("INBOX", 2).unwrap(), ["\\Seen"]);
  assert_eq!(env.h.server.flags_of("Archive", 1).unwrap(), ["\\Flagged"]);
  assert_eq!(env.count("Deleted Messages"), 0);
}

#[test]
fn undo_refuses_a_message_already_moved_elsewhere() {
  let env = env(inbox);
  let id = env.inbox_id(1);
  let deleted = env.ok("delete_messages", json!({"message_identifiers":[id]}));
  env.ok(
    "move_messages",
    json!({"message_identifiers":[id], "mailbox":"archive"}),
  );
  let stale = env
    .call("move_messages", deleted["undo"]["arguments"].clone())
    .unwrap_err();
  assert_eq!(stale.code, "source_mailbox_changed");
  assert_eq!(env.count("Archive"), 1);
}

#[test]
fn destination_reset_never_returns_a_guessed_undo() {
  let env = env(inbox);
  env.h.server.reset_uidvalidity("Deleted Messages", 901, 71);
  let error = env
    .call("delete_messages", json!({"message_identifiers":[env.inbox_id(1)]}))
    .unwrap_err();
  assert_eq!(error.code, "move_unconfirmed");
  assert_eq!(env.h.server.uids("Deleted Messages"), [71]);
}

#[test]
fn spam_review_moves_threads_both_ways() {
  let env = env(inbox);
  let cards = env.ok("list_threads", json!({}));
  let prize = cards["threads"]
    .as_array()
    .unwrap()
    .iter()
    .find(|card| card["subject"] == "You won a cruise")
    .unwrap()
    .clone();
  assert_eq!(prize["from"], PRIZE);
  let moved = env.ok(
    "move_messages",
    json!({ "thread_identifiers": [prize["thread_identifier"]], "mailbox": "junk" }),
  );
  assert_eq!(moved["moved"].as_array().unwrap().len(), 1, "{moved}");
  assert!(
    moved["junk_note"]
      .as_str()
      .unwrap()
      .contains("tells the mail provider it is spam")
  );
  assert_eq!(env.count("Junk"), 1);
  let back = env.ok(
    "move_messages",
    json!({ "search": { "mailbox": "junk", "query": "cruise" }, "mailbox": "inbox" }),
  );
  assert_eq!(back["moved"], 1, "{back}");
  assert_eq!(env.count("Junk"), 0);
  assert!(back.get("junk_note").is_none(), "moving out of junk is not into it");
}

#[test]
fn search_selection_must_narrow_and_one_way_only() {
  let env = env(inbox);
  let unbounded = env
    .call("delete_messages", json!({ "search": { "mailbox": "inbox" } }))
    .unwrap_err();
  assert_eq!(unbounded.code, "invalid_arguments");
  assert!(unbounded.message.contains("narrow") && unbounded.message.contains("nothing was changed"));
  let both = env
    .call(
      "delete_messages",
      json!({ "search": { "from": "verizon" }, "message_identifiers": [env.inbox_id(1)] }),
    )
    .unwrap_err();
  assert_eq!(both.code, "invalid_arguments");
  assert_eq!(env.count("INBOX"), 4);
  let none = env
    .call("delete_messages", json!({ "search": { "from": "nobody-here" } }))
    .unwrap_err();
  assert_eq!(none.code, "nothing_matched");
}

#[test]
fn updates_by_search_report_counts_and_undo() {
  let env = env(inbox);
  let updated = env.ok(
    "update_messages",
    json!({ "search": { "from": "verizon" }, "read": true }),
  );
  assert_eq!(updated["updated"], 2);
  assert_eq!(updated["undo"]["tool"], "mail_update_messages");
  assert_eq!(updated["undo"]["arguments"]["read"], false);
  assert!(
    env
      .h
      .server
      .flags_of("INBOX", 1)
      .unwrap()
      .contains(&"\\Seen".to_owned())
  );
}

#[test]
fn move_creates_a_missing_mailbox_on_request() {
  let env = env(inbox);
  let missing = env
    .call(
      "move_messages",
      json!({ "message_identifiers": [env.inbox_id(4)], "mailbox": "Friends/Lunch" }),
    )
    .unwrap_err();
  assert_eq!(missing.code, "mailbox_not_found");
  let dry = env.ok(
    "move_messages",
    json!({ "message_identifiers": [env.inbox_id(4)], "mailbox": "Friends/Lunch", "create_mailbox": true, "dry_run": true }),
  );
  assert_eq!(dry["would_be_moved"], 1);
  assert_eq!(env.h.server.commands_matching("CREATE "), 0);
  let created = env.ok(
    "move_messages",
    json!({ "message_identifiers": [env.inbox_id(4)], "mailbox": "Friends/Lunch", "create_mailbox": true }),
  );
  assert_eq!(created["moved"].as_array().unwrap().len(), 1, "{created}");
  assert_eq!(env.count("Friends/Lunch"), 1);
  env.undo(&created);
  assert_eq!(env.count("INBOX"), 4);
}

#[test]
fn large_selections_are_capped_with_remaining() {
  let selection = crate::mail::tools::selection::SELECTION_CAP;
  let env = env(|server| {
    for n in 0..(selection + 3) {
      server.add(
        "INBOX",
        &message(
          &format!("n{n}"),
          VERIZON,
          &format!("Notice {n}"),
          "x",
          1 + (n % 28) as u32,
        ),
        &[],
      );
    }
  });
  let dry = env.ok(
    "delete_messages",
    json!({ "search": { "from": "verizon" }, "dry_run": true }),
  );
  assert_eq!(dry["matched"], selection + 3);
  assert_eq!(dry["would_be_deleted"], selection);
  assert_eq!(dry["selection_capped"], true);
  assert_eq!(dry["remaining"], 3);
  assert_eq!(dry["message_identifiers"].as_array().unwrap().len(), 1000);
}

#[test]
fn compose_attaches_messages_and_files_and_replies_to_threads() {
  let with_file = format!(
    "Message-ID: <files@example.com>\r\nDate: 08 Nov 2026 10:00:00 +0000\r\nFrom: {RILEY}\r\nTo: {JORDAN}\r\nSubject: Trip notes\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b1\"\r\n\r\n--b1\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nAttached.\r\n--b1\r\nContent-Type: text/plain; name=\"packing-list.txt\"\r\nContent-Disposition: attachment; filename=\"packing-list.txt\"\r\n\r\nTent, stove, map.\r\n--b1--\r\n"
  );
  let mine = format!(
    "Message-ID: <mine@example.com>\r\nIn-Reply-To: <lunch@example.com>\r\nReferences: <lunch@example.com>\r\nDate: 08 Nov 2026 12:00:00 +0000\r\nFrom: {JORDAN}\r\nTo: {RILEY}\r\nSubject: Re: Lunch on Friday\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nSure.\r\n"
  );
  let env = env(|server| {
    inbox(server);
    server.add("INBOX", &with_file, &[]);
    server.add("Sent", &mine, &["\\Seen"]);
  });
  let file = {
    let row = env.h.row(MailboxRole::Inbox, 5).unwrap();
    let detail = env.h.read(|s| s.message(row)).unwrap();
    format!("acct0001.f{}", detail.attachments[0].id)
  };
  let draft = env.ok(
    "create_draft",
    json!({
      "to": ["Lawyer <counsel@example.com>"],
      "subject": "Records",
      "body": "Attached as requested.",
      "attach_message_identifiers": [env.inbox_id(1)],
      "attach_attachment_identifiers": [file],
    }),
  );
  assert!(draft["review_hint"].as_str().unwrap().contains("mail_send_draft"));
  let raw = {
    let state = env.h.server.state();
    let drafts = state.mailboxes.iter().find(|m| m.name == "Drafts").unwrap();
    String::from_utf8_lossy(&drafts.messages[0].raw).into_owned()
  };
  assert!(
    raw.contains("message/rfc822") && raw.contains("Your bill is ready.eml"),
    "{raw}"
  );
  assert!(raw.contains("packing-list.txt"));

  let lunch_row = env.h.row(MailboxRole::Inbox, 4).unwrap();
  let thread = env.h.read(|s| s.message(lunch_row)).unwrap().thread_id;
  env.ok(
    "create_draft",
    json!({ "reply_to_thread_identifier": format!("acct0001.t{thread}"), "body": "Friday at noon." }),
  );
  let reply = {
    let state = env.h.server.state();
    let drafts = state.mailboxes.iter().find(|m| m.name == "Drafts").unwrap();
    String::from_utf8_lossy(&drafts.messages[1].raw).into_owned()
  };
  assert!(
    reply.contains("In-Reply-To: <lunch@example.com>"),
    "answers Riley, not my own reply: {reply}"
  );
  assert!(reply.contains("rbrooks@example.com"));
}

#[test]
fn oversized_attachments_name_sizes_and_the_limit() {
  let env = env(inbox);
  let dir = tempfile::tempdir().unwrap();
  let paths: Vec<String> = (0..2)
    .map(|n| {
      let path = dir.path().join(format!("scan{n}.bin"));
      std::fs::write(&path, vec![7_u8; 10 * 1024 * 1024]).unwrap();
      path.to_str().unwrap().to_owned()
    })
    .collect();
  let error = env
    .call(
      "create_draft",
      json!({ "to": [RILEY], "subject": "Scans", "body": "x", "attachment_paths": paths }),
    )
    .unwrap_err();
  assert_eq!(error.code, "attachments_too_large");
  assert!(
    error.message.contains("20.0 MiB") && error.message.contains("18.0 MiB"),
    "{}",
    error.message
  );
  assert!(error.message.contains("several messages"));
  assert_eq!(env.count("Drafts"), 0);
}
