//! A bot must not be able to use an unlisted account by guessing its address or an item identifier.

use super::*;

fn accounts() -> (Env, Env, Arc<MailRuntime>) {
  let hidden = Env::seeded(
    with_alias,
    &[(
      "INBOX",
      message("private", "private@example.com", "Private", "Hidden", 11),
    )],
  );
  let visible = Env::new(|config| {
    config.identifier = "acct0002".into();
    config.address = "work@example.com".into();
    config.aliases = vec!["alias@example.com".into()];
  });
  let mail = MailRuntime::without_sync(vec![
    hidden.mail.accounts()[0].clone(),
    visible.mail.accounts()[0].clone(),
  ]);
  (hidden, visible, mail)
}

fn call(mail: &MailRuntime, operation: &str, arguments: Value) -> Result<Value, MailError> {
  crate::mail::tools::call(mail, operation, &arguments, &NoProvider, false, None).map(|output| output.payload)
}

#[test]
fn bot_scope_is_an_exact_identifier_intersection() {
  let (_hidden, _visible, mail) = accounts();
  assert!(MailRuntime::without_sync(vec![]).scoped(|_| true).is_none());
  assert!(mail.scoped(|_| false).is_none());
  for invalid in ["missing1", "ACCT0001", "jpark@example.com", ALIAS] {
    assert!(mail.scoped(|id| id == invalid).is_none());
  }
  let all = mail.scoped(|_| true).unwrap();
  let both = call(&all, "list_accounts", json!({})).unwrap();
  assert_eq!(both["accounts"].as_array().unwrap().len(), 2);
  let bot = mail.scoped(|id| id == "acct0002").unwrap();
  assert!(bot.scoped(|id| id == "acct0001").is_none());
  let listed = call(&bot, "list_accounts", json!({})).unwrap();
  assert_eq!(listed["accounts"].as_array().unwrap().len(), 1);
  assert_eq!(listed["accounts"][0]["account_identifier"], "acct0002");
  let text = listed.to_string();
  assert!(!text.contains(PASSWORD));
  assert!(!text.contains(KEY_HEX));
  let statuses = bot.statuses();
  assert_eq!(statuses.len(), 1);
  assert_eq!(statuses[0].identifier, "acct0002");
  for reference in ["acct0001", "JPARK@example.com", ALIAS] {
    let error = call(&bot, "list_mailboxes", json!({ "account": reference })).unwrap_err();
    assert_eq!(error.code, "account_not_found");
  }
  let mailbox = call(&bot, "list_mailboxes", json!({ "account": "ALIAS@example.com" })).unwrap();
  assert_eq!(mailbox["mailboxes"][0]["account"], "acct0002");
}

#[test]
fn bot_defaults_search_and_bulk_writes_use_only_visible_mail() {
  let (hidden, visible, mail) = accounts();
  let bot = mail.scoped(|id| id == "acct0002").unwrap();
  for operation in ["list_threads", "search_messages"] {
    let page = call(&bot, operation, json!({ "mailbox": "inbox" })).unwrap();
    assert_eq!(page["total"], 2);
    assert!(!page.to_string().contains("acct0001"));
  }
  let empty = call(&bot, "search_messages", json!({ "from": "nobody@example.com" })).unwrap();
  assert_eq!(empty["total"], 0);
  assert!(empty["senders_in_scope"].is_array());
  assert!(!empty.to_string().contains("private@example.com"));
  let draft = call(
    &bot,
    "create_draft",
    json!({ "to": [RILEY], "subject": "Scope", "body": "Only in Work." }),
  )
  .unwrap();
  assert!(draft["message_identifier"].as_str().unwrap().starts_with("acct0002.m"));
  assert_eq!(visible.count("Drafts"), 1);
  assert_eq!(hidden.count("Drafts"), 0);
  let moved = call(
    &bot,
    "move_messages",
    json!({ "search": { "mailbox": "inbox", "from": "rbrooks@example.com" }, "mailbox": "archive" }),
  )
  .unwrap();
  assert_eq!(moved["moved"], 2);
  assert_eq!(visible.count("INBOX"), 0);
  assert_eq!(hidden.count("INBOX"), 3);
}

#[test]
fn bot_scope_covers_indirect_reads_and_mixed_target_writes() {
  let (hidden, visible, mail) = accounts();
  let bot = mail.scoped(|id| id == "acct0002").unwrap();
  let id = hidden.inbox_id(2);
  let original = hidden.call("get_message", json!({ "message_identifier": id })).unwrap();
  let thread = original["thread_identifier"].as_str().unwrap();
  let file = original["attachments"][0]["attachment_identifier"].as_str().unwrap();
  for (operation, args) in [
    ("get_message", json!({ "message_identifier": id })),
    ("get_message", json!({ "thread_identifier": thread })),
    ("get_thread", json!({ "message_identifier": id })),
    ("get_attachment", json!({ "attachment_identifier": file })),
    ("send_draft", json!({ "message_identifier": id })),
    ("delete_draft", json!({ "message_identifier": id })),
    (
      "create_draft",
      json!({ "reply_to_message_identifier": id, "body": "Reply" }),
    ),
    (
      "send_message",
      json!({ "reply_to_thread_identifier": thread, "body": "Reply" }),
    ),
    (
      "create_draft",
      json!({ "forward_message_identifier": id, "to": [RILEY], "body": "Forward" }),
    ),
    ("export_messages", json!({ "thread_identifiers": [thread] })),
    (
      "delete_messages",
      json!({ "search": { "account": ALIAS, "unread": true } }),
    ),
    (
      "move_messages",
      json!({ "message_identifiers": ["acct0002.m1", id], "mailbox": "archive" }),
    ),
  ] {
    assert_eq!(
      call(&bot, operation, args).unwrap_err().code,
      "account_not_found",
      "{operation}"
    );
  }
  for (key, value, code) in [
    ("attach_message_identifiers", json!([id]), "account_not_found"),
    ("attach_attachment_identifiers", json!([file]), "account_not_found"),
    ("account", json!(ALIAS), "account_not_found"),
    ("from", json!(ALIAS), "from_not_allowed"),
  ] {
    let mut args = json!({ "to": [RILEY], "subject": "Trip", "body": "Plans" });
    args[key] = value;
    let error = call(&bot, "send_message", args).unwrap_err();
    assert_eq!(error.code, code, "{key}");
    assert!(!error.message.contains("jpark@example.com"));
  }
  assert_eq!(hidden.count("INBOX"), 3);
  assert_eq!(visible.count("INBOX"), 2);
  for env in [&visible, &hidden] {
    assert_eq!(env.count("Drafts"), 0);
    assert!(env.server.state().sent.is_empty());
  }
}

#[test]
fn bot_cannot_reattach_hidden_private_exports_or_credentials_as_files() {
  let (hidden, visible, mail) = accounts();
  let bot = mail.scoped(|id| id == "acct0002").unwrap();
  let id = hidden.inbox_id(2);
  let item = hidden
    .call("get_message", json!({"message_identifier": id, "format": "eml"}))
    .unwrap();
  let bulk = hidden
    .call(
      "export_messages",
      json!({"message_identifiers": [id], "archive": "zip"}),
    )
    .unwrap();
  let dir = tempfile::tempdir().unwrap();
  let key = dir.path().join("Library/Application Support/ABridge/api-key");
  std::fs::create_dir_all(key.parent().unwrap()).unwrap();
  std::fs::write(&key, b"fixture-only").unwrap();
  let link = dir.path().join("alias.txt");
  std::os::unix::fs::symlink(&key, &link).unwrap();
  let draft = |path: &str| {
    call(
      &bot,
      "create_draft",
      json!({"to": [RILEY], "subject":"Trip", "body":"Plans", "attachment_paths":[path]}),
    )
  };
  // A Notes identifier can look exactly like a Mail item this agent can read.
  use crate::attachment::export::{FileOrigin, export_file_in, export_root};
  let same_id = visible.inbox_id(2);
  let original = dir.path().canonicalize().unwrap().join("private.txt");
  std::fs::write(&original, b"Notes only").unwrap();
  let note = export_file_in(&export_root(), FileOrigin::Notes, &same_id, "private.txt", &original).unwrap();
  let own_item = visible
    .call("get_message", json!({"message_identifier": same_id, "format": "eml"}))
    .unwrap();
  let own_path = std::path::Path::new(own_item["file_path"].as_str().unwrap());
  let legacy = own_path.parent().unwrap().parent().unwrap().join("private.txt");
  std::fs::write(&legacy, b"Untyped export from a previous version").unwrap();
  for path in [
    legacy.to_str().unwrap(),
    note.to_str().unwrap(),
    item["file_path"].as_str().unwrap(),
    bulk["archive_path"].as_str().unwrap(),
    key.to_str().unwrap(),
    link.to_str().unwrap(),
  ] {
    assert_eq!(draft(path).unwrap_err().code, "attachment_unreadable");
  }
  let other_name = dir.path().join("another.txt");
  std::fs::hard_link(&key, &other_name).unwrap();
  assert_eq!(
    draft(other_name.to_str().unwrap()).unwrap_err().code,
    "attachment_unreadable"
  );
  assert_eq!(visible.count("Drafts"), 0);
  let own = call(
    &bot,
    "export_messages",
    json!({"search":{"from":"rbrooks@example.com"}}),
  )
  .unwrap();
  draft(own["files"][0]["path"].as_str().unwrap()).unwrap();
  draft(own_path.to_str().unwrap()).unwrap();
  assert_eq!(visible.count("Drafts"), 2);
}

#[test]
fn dropping_or_shutting_down_a_view_does_not_stop_its_owner() {
  let env = Env::new(|_| {});
  let view = env.mail.scoped(|id| id == "acct0001").unwrap();
  env.rt.block_on(view.shutdown());
  drop(view);
  assert!(!env.mail.accounts()[0].is_cancelled());
  let page = env.call("list_threads", json!({})).unwrap();
  assert_eq!(page["total"], 2);
}
