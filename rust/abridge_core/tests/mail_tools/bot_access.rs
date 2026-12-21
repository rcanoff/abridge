//! One listener, distinct credentials and different operations on each account.

use super::*;

const OTHER: &str = "other-mail-token";
const EMPTY: &str = "no-mail-token";

fn mixed() -> Mail {
  let personal = account("acct0001", "jpark@example.com", true);
  let mut work = account("acct0002", "work@example.com", true);
  work.aliases.push("alias@example.com".into());
  let accounts = vec![personal, work];
  let mut bots = support::mail_bots(OTHER, &accounts);
  let mut bot = bots[0].clone();
  bot.bot_id = "mixed".into();
  bot.bearer_token = TOKEN.into();
  bot.tool_names.retain(|name| name != "mail_delete_messages");
  bot.mail_account_tools = [
    (
      "acct0001",
      vec![
        "mail_list_accounts",
        "mail_list_threads",
        "mail_get_message",
        "mail_create_draft",
        "mail_send_message",
        "mail_update_messages",
        "mail_export_messages",
        "mail_delete_messages",
      ],
    ),
    (
      "acct0002",
      vec![
        "mail_list_accounts",
        "mail_get_thread",
        "mail_get_attachment",
        "mail_search_messages",
        "mail_create_draft",
        "mail_update_messages",
        "mail_export_messages",
        "mail_move_messages",
      ],
    ),
    ("alias@example.com", vec!["mail_delete_draft"]),
    ("ACCT0001", vec!["mail_send_draft"]),
    ("missing1", vec!["mail_list_mailboxes"]),
  ]
  .into_iter()
  .map(|(id, tools)| (id.into(), tools.into_iter().map(str::to_owned).collect()))
  .collect();
  bots.push(bot);
  let mut empty = support::bots(EMPTY).remove(0);
  empty.bot_id = "empty".into();
  bots.push(empty);
  let mail = Mail::start_with_bots(accounts, &ALL_MAIL, bots, |fake| {
    fake.add_message("INBOX", &with_attachment(), &[]);
  });
  mail.synced(1);
  mail
}

#[test]
fn discovery_and_search_are_per_tool_and_per_bot() {
  let mut mail = mixed();
  let names = mail.tool_names();
  for hidden in [
    "mail_delete_messages",
    "mail_delete_draft",
    "mail_send_draft",
    "mail_list_mailboxes",
  ] {
    assert!(!names.iter().any(|name| name == hidden));
    assert_eq!(mail.error(hidden, json!({}))["code"], "capability_disabled");
  }
  let tools = mail.rpc("tools/list", json!({}));
  let send = tools["result"]["tools"]
    .as_array()
    .unwrap()
    .iter()
    .find(|t| t["name"] == "mail_send_message")
    .unwrap();
  let fields = &send["inputSchema"]["properties"];
  assert!(fields.get("reply_to_thread_identifier").is_none());
  assert!(fields.get("attach_attachment_identifiers").is_none());
  assert!(fields.get("forward_message_identifier").is_some());
  let accounts = mail.ok("mail_list_accounts", json!({}));
  assert_eq!(accounts["accounts"][0]["can_send"], true);
  assert!(accounts["accounts"][1].get("can_send").is_none());
  let list = mail.ok("mail_list_threads", json!({}));
  assert_eq!(list["total"], 1);
  let personal = &list["threads"][0]["latest_message_identifier"];
  assert!(personal.as_str().unwrap().starts_with("acct0001."));
  for reference in ["acct0002", "WORK@example.com", "alias@example.com"] {
    assert_eq!(
      mail.error("mail_list_threads", json!({"account": reference}))["code"],
      "account_not_found"
    );
  }
  let found = mail.ok("mail_search_messages", json!({"query":"budget"}));
  assert_eq!(found["total"], 1);
  let work = &found["messages"][0]["message_identifier"];
  assert!(work.as_str().unwrap().starts_with("acct0002."));
  let across = mail.ok("abridge_search_items", json!({"query":"budget"}));
  assert_eq!(across["items"].as_array().unwrap().len(), 1);
  assert_eq!(across["items"][0]["message_identifier"], *work);
  assert_eq!(
    mail.error("mail_get_message", json!({"message_identifier":work}))["code"],
    "account_not_found"
  );
  assert_eq!(
    mail.error("mail_get_thread", json!({"message_identifier":personal}))["code"],
    "account_not_found"
  );
  mail.token = OTHER;
  assert_eq!(
    mail.ok("mail_get_message", json!({"message_identifier":work}))["subject"],
    "Budget figures"
  );
  assert_eq!(mail.ok("mail_search_messages", json!({"query":"budget"}))["total"], 2);
  mail.token = EMPTY;
  assert_eq!(mail.tool_names(), ["abridge_get_skill_guide"]);
  assert_eq!(
    mail.error("abridge_search_items", json!({"query":"budget"}))["code"],
    "capability_disabled"
  );
  mail.assert_no_secrets();
}

#[test]
fn nested_reads_must_be_granted_on_the_target_account() {
  let mut mail = mixed();
  let list = mail.ok("mail_list_threads", json!({}));
  let personal = &list["threads"][0]["latest_message_identifier"];
  let file = &list["threads"][0]["attachments"][0]["attachment_identifier"];
  let found = mail.ok("mail_search_messages", json!({"query":"budget"}));
  let work = &found["messages"][0]["message_identifier"];
  let work_file = &found["messages"][0]["attachments"][0]["attachment_identifier"];
  let search = json!({"subject":"Budget"});
  let preview = mail.ok(
    "mail_update_messages",
    json!({"search":search,"flagged":true,"dry_run":true}),
  );
  assert_eq!(preview["message_identifiers"], json!([work]));
  let exported = mail.ok(
    "mail_export_messages",
    json!({"search":search,"include_attachments":true}),
  );
  assert_eq!(exported["matched"], 1);
  assert_eq!(exported["files"][0]["message_identifier"], *work);
  mail.error(
    "mail_export_messages",
    json!({"message_identifiers":[personal],"include_attachments":"true"}),
  );
  mail.error(
    "mail_update_messages",
    json!({"search":{"account":"jpark@example.com","subject":"Budget"},"read":true}),
  );
  mail.error(
    "mail_move_messages",
    json!({"message_identifiers":[work,personal],"mailbox":"archive"}),
  );
  assert!(mail.fake.uids("Archive").is_empty());
  let mut compose = json!({"to":["rbrooks@example.com"],"body":"Review","subject":"Plans"});
  for (key, value) in [("account", "alias@example.com"), ("from", "work@example.com")] {
    compose[key] = json!(value);
    mail.error("mail_send_message", compose.clone());
    compose.as_object_mut().unwrap().remove(key);
  }
  let mut forward = json!({"to":["rbrooks@example.com"],"body":"Review","forward_message_identifier":personal});
  mail.error("mail_send_message", forward.clone());
  mail.error("mail_create_draft", forward.clone());
  mail.error(
    "mail_create_draft",
    json!({"reply_to_message_identifier":work,"body":"Review"}),
  );
  mail.error(
    "mail_create_draft",
    json!({"reply_to_thread_identifier":list["threads"][0]["thread_identifier"],"body":"Review"}),
  );
  compose["account"] = json!("acct0001");
  compose["attach_attachment_identifiers"] = json!([file]);
  mail.error("mail_create_draft", compose.clone());
  compose.as_object_mut().unwrap().remove("attach_attachment_identifiers");
  compose["attach_message_identifiers"] = json!([work]);
  mail.error("mail_create_draft", compose.clone());
  compose.as_object_mut().unwrap().remove("attach_message_identifiers");
  mail.token = OTHER;
  let original = mail.ok(
    "mail_get_attachment",
    json!({"attachment_identifier":file,"format":"original"}),
  );
  let archive = mail.ok(
    "mail_export_messages",
    json!({"message_identifiers":[personal],"include_attachments":true,"archive":"zip"}),
  );
  mail.token = TOKEN;
  for path in [&original["file_path"], &archive["archive_path"]] {
    compose["attachment_paths"] = json!([path]);
    assert_eq!(
      mail.error("mail_create_draft", compose.clone())["code"],
      "attachment_unreadable"
    );
  }
  assert!(mail.fake.sent().is_empty());
  assert!(mail.fake.uids("Drafts").is_empty());
  compose.as_object_mut().unwrap().remove("attachment_paths");
  compose["account"] = json!("alias@example.com");
  compose["attach_attachment_identifiers"] = json!([work_file]);
  let draft = mail.ok("mail_create_draft", compose);
  assert!(draft["message_identifier"].as_str().unwrap().starts_with("acct0002."));
  forward["include_attachments"] = json!("false");
  assert_eq!(mail.ok("mail_send_message", forward)["status"], "sent");
  assert_eq!(mail.fake.sent().len(), 1);
  mail.assert_no_secrets();
}
