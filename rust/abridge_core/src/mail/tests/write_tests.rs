//! The mail write tools end to end against the fake IMAP/SMTP server: drafts, replies, forwards, sending, batch
//! writes, argument rules, and account permissions.

mod approvals;
mod bot_scope;
mod draft;

use std::sync::Arc;
use std::time::Duration;

use abridge_mail_store::MailboxRole;
use serde_json::{Value, json};

use super::fixture::{JORDAN, KEY_HEX, RILEY, account_config, eventually, message, runtime, tuning};
use crate::config::{ProviderRequest, ProviderResponse};
use crate::mail::config::MailAccountConfig;
use crate::mail::error::MailError;
use crate::mail::fake::{FakeServer, FakeTransport, PASSWORD};
use crate::mail::runtime::MailRuntime;
use crate::mail::status::MailAccountState;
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

const WITH_ATTACHMENT: &str = "Message-ID: <m2@example.com>\r\nDate: 10 Nov 2026 10:00:00 +0000\r\nFrom: Riley Brooks <rbrooks@example.com>\r\nTo: Jordan Park <jpark@example.com>\r\nSubject: Trip notes\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b1\"\r\n\r\n--b1\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nNotes from the trip are attached.\r\n--b1\r\nContent-Type: text/plain; name=\"packing-list.txt\"\r\nContent-Disposition: attachment; filename=\"packing-list.txt\"\r\n\r\nTent, stove, map.\r\n--b1--\r\n";

struct Env {
  rt: tokio::runtime::Runtime,
  _dir: tempfile::TempDir,
  server: Arc<FakeServer>,
  mail: Arc<MailRuntime>,
}

impl Env {
  fn new(configure: impl FnOnce(&mut MailAccountConfig)) -> Self {
    Self::seeded(configure, &[])
  }

  /// INBOX with two messages from Riley Brooks, plus `extra` as `(mailbox, raw message)`.
  fn seeded(configure: impl FnOnce(&mut MailAccountConfig), extra: &[(&str, String)]) -> Self {
    let server = FakeServer::new(true);
    server.add(
      "INBOX",
      &message("m1", RILEY, "Lunch on Friday", "Shall we try the new noodle place?", 9),
      &[],
    );
    server.add("INBOX", WITH_ATTACHMENT, &[]);
    for (mailbox, raw) in extra {
      server.add(mailbox, raw, &["\\Seen"]);
    }
    let expected = 2 + extra.len() as u64;
    let rt = runtime();
    let dir = tempfile::tempdir().unwrap();
    let mut config = account_config("acct0001", PASSWORD, KEY_HEX);
    configure(&mut config);
    let mail = MailRuntime::start_with(
      vec![config],
      dir.path().to_str().unwrap(),
      rt.handle(),
      Arc::new(FakeTransport { server: server.clone() }),
      tuning(),
    )
    .unwrap();
    let account = mail.accounts()[0].clone();
    assert!(eventually(Duration::from_secs(10), || {
      let status = account.status();
      status.state == MailAccountState::Idle && status.message_count == expected
    }));
    Self {
      rt,
      _dir: dir,
      server,
      mail,
    }
  }

  fn call(&self, operation: &str, arguments: Value) -> Result<Value, MailError> {
    crate::mail::tools::call(&self.mail, operation, &arguments, &NoProvider, false, None).map(|output| output.payload)
  }

  /// `acct0001.m<row>` of the INBOX message at `uid`.
  fn inbox_id(&self, uid: u32) -> String {
    let account = &self.mail.accounts()[0];
    let row = account
      .read(|s| {
        let inbox = s.mailbox_by_role(MailboxRole::Inbox)?.unwrap();
        s.message_at(inbox.id, uid)
      })
      .unwrap()
      .unwrap();
    format!("{}.m{row}", account.identifier())
  }

  fn raw(&self, mailbox: &str, index: usize) -> String {
    let state = self.server.state();
    let mailbox = state.mailboxes.iter().find(|m| m.name == mailbox).unwrap();
    String::from_utf8_lossy(&mailbox.messages[index].raw).into_owned()
  }

  fn count(&self, mailbox: &str) -> usize {
    self.server.uids(mailbox).len()
  }
}

impl Drop for Env {
  fn drop(&mut self) {
    let mail = self.mail.clone();
    self.rt.block_on(async move { mail.shutdown().await });
  }
}

#[test]
fn new_draft_is_saved_and_readable() {
  let env = Env::new(|_| {});
  let dir = tempfile::tempdir().unwrap();
  let agenda = dir.path().join("agenda.txt");
  std::fs::write(&agenda, "1. Route\n2. Food\n").unwrap();
  let draft = env
    .call(
      "create_draft",
      json!({
        "to": [RILEY],
        "subject": "Friday plans",
        "body": "See you **Friday**.",
        "attachment_paths": [agenda.to_str().unwrap()],
      }),
    )
    .unwrap();
  assert_eq!(draft["recipients"], json!({ "to": [RILEY] }));
  assert_eq!(env.count("Drafts"), 1);
  let raw = env.raw("Drafts", 0);
  assert!(raw.contains("Subject: Friday plans"));
  assert!(raw.contains("rbrooks@example.com"));
  assert!(raw.contains("agenda.txt"));
  assert!(raw.contains("jpark@example.com"));
  let identifier = draft["message_identifier"].as_str().unwrap();
  let row: i64 = identifier.rsplit_once(".m").unwrap().1.parse().unwrap();
  let detail = env.mail.accounts()[0].message_detail(row).unwrap();
  assert!(detail.flags.draft);
  assert_eq!(detail.envelope.subject, "Friday plans");

  let deleted = env
    .call("delete_draft", json!({ "message_identifier": identifier }))
    .unwrap();
  assert_eq!(deleted, json!({ "deleted": identifier }));
  assert_eq!(env.count("Drafts"), 0);
}

#[test]
fn attached_files_get_types_from_their_extension() {
  let env = Env::new(|_| {});
  let dir = tempfile::tempdir().unwrap();
  let docx = dir.path().join("itinerary.docx");
  std::fs::write(&docx, b"PK\x03\x04\x14\x00\x06\x00word/document.xml").unwrap();
  let csv = dir.path().join("budget.csv");
  std::fs::write(&csv, "item,cost\ntent,120\n").unwrap();
  env
    .call(
      "create_draft",
      json!({
        "to": [RILEY],
        "subject": "Trip files",
        "body": "Both attached.",
        "attachment_paths": [docx.to_str().unwrap(), csv.to_str().unwrap()],
      }),
    )
    .unwrap();
  let raw = env.raw("Drafts", 0);
  assert!(
    raw.contains("application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
    "{raw}"
  );
  assert!(raw.contains("text/csv"), "{raw}");
  assert!(!raw.contains("application/octet-stream"), "{raw}");
}

#[test]
fn reply_draft_takes_recipients_and_threading_from_the_original() {
  let env = Env::new(|_| {});
  let draft = env
    .call(
      "create_draft",
      json!({ "reply_to_message_identifier": env.inbox_id(1), "body": "Noodles it is." }),
    )
    .unwrap();
  assert_eq!(draft["recipients"], json!({ "to": [RILEY] }));
  let raw = env.raw("Drafts", 0);
  assert!(raw.contains("In-Reply-To: <m1@example.com>"), "{raw}");
  assert!(raw.contains("References: <m1@example.com>"));
  assert!(raw.contains("Subject: Re: Lunch on Friday"));
  assert!(!raw.contains("Re: Re:"));
  assert!(raw.contains("> Shall we try the new noodle place?"));
  assert!(raw.contains("Noodles it is."));
}

#[test]
fn forward_carries_attachments_unless_asked_not_to() {
  let env = Env::new(|_| {});
  let original = env.inbox_id(2);
  env
    .call(
      "create_draft",
      json!({ "forward_message_identifier": original, "to": [JORDAN], "body": "For the next trip." }),
    )
    .unwrap();
  let with = env.raw("Drafts", 0);
  assert!(with.contains("Subject: Fwd: Trip notes"));
  assert!(with.contains("Notes from the trip are attached."));
  assert!(with.contains("packing-list.txt"));

  env
    .call(
      "create_draft",
      json!({
        "forward_message_identifier": original,
        "to": [JORDAN],
        "body": "Text only.",
        "include_attachments": false,
      }),
    )
    .unwrap();
  let without = env.raw("Drafts", 1);
  assert!(without.contains("Notes from the trip are attached."));
  assert!(!without.contains("packing-list.txt"));
}

#[test]
fn private_apple_data_cannot_be_attached_by_path_or_by_alias() {
  let env = Env::new(|_| {});
  let root = tempfile::tempdir().unwrap();
  let exports = crate::attachment::export::export_root();
  crate::private_dir::OpenDir::establish(&exports).unwrap();
  let export = tempfile::tempdir_in(&exports).unwrap();
  let attach = |path: &std::path::Path| {
    env.call(
      "create_draft",
      json!({
        "to": [RILEY], "subject": "Photo", "body": "Hello", "attachment_paths": [path]
      }),
    )
  };
  for folder in [
    root.path().join("Library/Messages/Attachments"),
    root.path().join("Library/Group Containers/group.com.apple.notes/Media"),
    root.path().join("Library/Application Support/AddressBook"),
    export.path().to_path_buf(),
  ] {
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("private.png");
    std::fs::write(&file, b"private").unwrap();
    let link = root.path().join("photo.png");
    std::os::unix::fs::symlink(&file, &link).unwrap();
    let missing = attach(&root.path().join("absent.png")).unwrap_err();
    assert_eq!(missing.code, "attachment_unreadable");
    for path in [&file, &link] {
      let error = attach(path).unwrap_err();
      assert_eq!((error.code, &error.message), (missing.code, &missing.message));
    }
    std::fs::remove_file(file).unwrap();
    assert_eq!(attach(&link).unwrap_err().message, missing.message);
    std::fs::remove_file(link).unwrap();
  }
  assert_eq!(env.count("Drafts"), 0);
  for directory in ["abridge-attachments", "abridge-attachments-test-plans"] {
    let folder = root.path().join(directory);
    std::fs::create_dir(&folder).unwrap();
    let ordinary = folder.join("brief.txt");
    std::fs::write(&ordinary, b"brief").unwrap();
    attach(&ordinary).unwrap();
  }
  assert_eq!(env.count("Drafts"), 2);
}

#[test]
fn argument_rules_refuse_before_anything_is_saved() {
  let env = Env::new(|_| {});
  let original = env.inbox_id(1);
  let cases = [
    json!({ "reply_to_message_identifier": original, "forward_message_identifier": original, "to": [RILEY], "body": "x" }),
    json!({ "reply_to_message_identifier": original, "to": [RILEY], "body": "x" }),
    json!({ "reply_to_message_identifier": original, "subject": "Other", "body": "x" }),
    json!({ "forward_message_identifier": original, "body": "x" }),
    json!({ "forward_message_identifier": original, "to": [RILEY], "subject": "Other", "body": "x" }),
    json!({ "subject": "No one", "body": "x" }),
    json!({ "to": [RILEY], "body": "x" }),
    json!({ "to": [RILEY], "subject": "Hi", "body": "x", "reply_all": true }),
    json!({ "to": [RILEY], "subject": "Hi", "body": "x", "include_attachments": true }),
    json!({ "to": [RILEY], "subject": "Hi" }),
    json!({ "to": [RILEY], "subject": "Hi", "body": "x", "attachment_paths": ["relative/file.txt"] }),
  ];
  for case in cases {
    for operation in ["create_draft", "send_message"] {
      let error = env.call(operation, case.clone()).unwrap_err();
      assert!(
        matches!(error.code, "invalid_arguments" | "attachment_unreadable"),
        "{case}: {error:?}"
      );
      assert!(error.message.contains("Nothing was saved or sent"), "{}", error.message);
    }
  }
  assert_eq!(env.count("Drafts"), 0);
  assert!(env.server.state().sent.is_empty());
}

#[test]
fn header_injection_is_refused() {
  let env = Env::new(|_| {});
  let address = env
    .call(
      "send_message",
      json!({ "to": ["Riley Brooks <rbrooks@example.com>\r\nBcc: jpark@example.com"], "subject": "Hi", "body": "x" }),
    )
    .unwrap_err();
  assert_eq!(address.code, "header_injection");
  assert!(address.message.contains("nothing was sent"));
  let subject = env
    .call(
      "send_message",
      json!({ "to": [RILEY], "subject": "Hi\r\nBcc: jpark@example.com", "body": "x" }),
    )
    .unwrap_err();
  assert_eq!(subject.code, "header_injection");
  assert!(env.server.state().sent.is_empty());
}

#[test]
fn send_message_files_a_sent_copy() {
  let env = Env::new(|_| {});
  let sent = env
    .call(
      "send_message",
      json!({ "to": [RILEY], "subject": "Train times", "body": "The 8:15 is cancelled." }),
    )
    .unwrap();
  assert_eq!(sent["status"], "sent");
  assert_eq!(sent["sent_copy"], "appended");
  assert_eq!(sent["recipients"], json!({ "to": [RILEY] }));
  assert!(sent.get("refused").is_none());
  let state = env.server.state();
  assert_eq!(state.sent.len(), 1);
  assert_eq!(state.sent[0].recipients, vec!["rbrooks@example.com".to_owned()]);
  drop(state);
  assert_eq!(env.count("Sent"), 1);
  assert!(env.raw("Sent", 0).contains("Subject: Train times"));
}

#[test]
fn send_draft_sends_as_saved_without_bcc_header() {
  let env = Env::new(|_| {});
  let draft = env
    .call(
      "create_draft",
      json!({ "to": [RILEY], "bcc": [JORDAN], "subject": "Friday", "body": "Friday works for me." }),
    )
    .unwrap();
  assert!(env.raw("Drafts", 0).contains("Bcc:"));
  let identifier = draft["message_identifier"].as_str().unwrap();
  let sent = env
    .call("send_draft", json!({ "message_identifier": identifier }))
    .unwrap();
  assert_eq!(sent["status"], "sent");
  assert_eq!(sent["draft_removed"], true);
  assert_eq!(sent["recipients"], json!({ "to": [RILEY], "bcc": [JORDAN] }));
  let state = env.server.state();
  assert_eq!(state.sent.len(), 1);
  let bytes = String::from_utf8_lossy(&state.sent[0].bytes).into_owned();
  assert!(!bytes.contains("Bcc:"));
  assert!(bytes.contains("Friday works for me."));
  assert!(state.sent[0].recipients.contains(&"jpark@example.com".to_owned()));
  assert!(state.sent[0].recipients.contains(&"rbrooks@example.com".to_owned()));
  drop(state);
  assert_eq!(env.count("Drafts"), 0);
  assert_eq!(env.count("Sent"), 1);

  let not_draft = env
    .call("send_draft", json!({ "message_identifier": env.inbox_id(1) }))
    .unwrap_err();
  assert_eq!(not_draft.code, "not_a_draft");
}

#[test]
fn batch_writes_report_each_message() {
  let env = Env::new(|_| {});
  let good = env.inbox_id(1);
  let bad = "acct0001.m9999";
  let updated = env
    .call(
      "update_messages",
      json!({ "message_identifiers": [good, bad], "read": true, "flagged": true }),
    )
    .unwrap();
  assert_eq!(updated["updated"], json!([good]));
  assert_eq!(updated["failed"][0]["identifier"], bad);
  assert_eq!(updated["failed"][0]["code"], "message_not_found");
  assert!(updated.get("unchanged").is_none());
  assert!(
    env
      .server
      .flags_of("INBOX", 1)
      .unwrap()
      .contains(&"\\Flagged".to_owned())
  );

  let moved = env
    .call(
      "move_messages",
      json!({ "message_identifiers": [good, bad], "mailbox": "archive" }),
    )
    .unwrap();
  assert_eq!(moved["moved"], json!([good]));
  assert_eq!(moved["failed"][0]["identifier"], bad);
  assert_eq!(env.count("Archive"), 1);
  let again = env
    .call(
      "move_messages",
      json!({ "message_identifiers": [good], "mailbox": "Archive" }),
    )
    .unwrap();
  assert_eq!(again, json!({ "unchanged": [good] }));

  let deleted = env
    .call("delete_messages", json!({ "message_identifiers": [good, bad] }))
    .unwrap();
  assert_eq!(deleted["deleted"], json!([good]));
  assert_eq!(deleted["deletion"], "trash");
  assert_eq!(env.count("Trash"), 1);

  let none = env
    .call("delete_messages", json!({ "message_identifiers": [bad] }))
    .unwrap_err();
  assert_eq!(none.code, "message_not_found");
  let no_flags = env
    .call("update_messages", json!({ "message_identifiers": [good] }))
    .unwrap_err();
  assert_eq!(no_flags.code, "invalid_arguments");
}

#[test]
fn permissions_refuse_with_nothing_sent() {
  let env = Env::new(|config| {
    config.allow_send = false;
    config.allow_write = false;
  });
  let send = env
    .call("send_message", json!({ "to": [RILEY], "subject": "Hi", "body": "x" }))
    .unwrap_err();
  assert_eq!(send.code, "account_send_disabled");
  assert!(send.message.contains("Nothing was sent"));
  let draft = env
    .call("create_draft", json!({ "to": [RILEY], "subject": "Hi", "body": "x" }))
    .unwrap_err();
  assert_eq!(draft.code, "account_write_disabled");
  assert!(draft.message.contains("Nothing was changed"));
  let flags = env
    .call(
      "update_messages",
      json!({ "message_identifiers": [env.inbox_id(1)], "read": true }),
    )
    .unwrap_err();
  assert_eq!(flags.code, "account_write_disabled");
  assert!(env.server.state().sent.is_empty());
  assert_eq!(env.count("Drafts"), 0);
}

/// The `From:` header line of a raw message.
fn from_line(raw: &str) -> String {
  raw
    .lines()
    .find(|line| line.starts_with("From:"))
    .unwrap()
    .trim_end()
    .to_owned()
}

/// From lines of a new draft and a sent message, and the account as `mail_list_accounts` reports it.
fn compose_both(env: &Env) -> (String, String, Value) {
  env
    .call(
      "create_draft",
      json!({ "to": [RILEY], "subject": "Hi", "body": "Hello." }),
    )
    .unwrap();
  env
    .call(
      "send_message",
      json!({ "to": [RILEY], "subject": "Hi", "body": "Hello." }),
    )
    .unwrap();
  let draft = from_line(&env.raw("Drafts", 0));
  let sent = from_line(&String::from_utf8_lossy(&env.server.state().sent[0].bytes));
  let account = env.call("list_accounts", json!({})).unwrap()["accounts"][0].clone();
  (draft, sent, account)
}

#[test]
fn sender_name_overrides_the_from_name() {
  let env = Env::new(|config| {
    config.display_name = "Work".into();
    config.sender_name = "Jordan Q Park".into();
  });
  let (draft, sent, account) = compose_both(&env);
  assert_eq!(draft, "From: \"Jordan Q Park\" <jpark@example.com>");
  assert_eq!(sent, draft);
  assert_eq!(account["display_name"], "Work");
  assert_eq!(account["sender_name"], "Jordan Q Park");
}

#[test]
fn sender_name_inherits_the_newest_own_name_in_sent() {
  let env = Env::seeded(
    |config| config.display_name = "Work".into(),
    &[
      ("Sent", message("s1", JORDAN, "Older", "Old.", 5)),
      (
        "Sent",
        message("s2", "Jordan A Park <JPark@example.com>", "Newer", "New.", 7),
      ),
      ("Sent", message("s3", "jpark@example.com", "Unnamed", "Bare.", 8)),
      (
        "Sent",
        message("s4", "Riley Q Brooks <rbrooks@example.com>", "Not mine", "Other.", 9),
      ),
      (
        "INBOX",
        message("i1", "Jordan Inbox <jpark@example.com>", "Inbox", "In.", 10),
      ),
    ],
  );
  let (draft, sent, account) = compose_both(&env);
  assert_eq!(draft, "From: \"Jordan A Park\" <jpark@example.com>");
  assert_eq!(sent, draft);
  assert_eq!(account["display_name"], "Work");
  assert_eq!(account["sender_name"], "Jordan A Park");
}

#[test]
fn sender_name_absent_leaves_a_bare_address() {
  let env = Env::new(|config| config.display_name = "Work".into());
  let (draft, sent, account) = compose_both(&env);
  assert_eq!(draft, "From: <jpark@example.com>");
  assert_eq!(sent, draft);
  assert_eq!(account["display_name"], "Work");
  assert!(account.get("sender_name").is_none());
  assert!(account.get("aliases").is_none());
}

const ALIAS: &str = "jordan@park.example";

/// `acct0001.m<row>` of the message at `uid` in the mailbox with `role`.
fn role_id(env: &Env, role: MailboxRole, uid: u32) -> String {
  let account = &env.mail.accounts()[0];
  let row = account
    .read(|s| {
      let mailbox = s.mailbox_by_role(role)?.unwrap();
      s.message_at(mailbox.id, uid)
    })
    .unwrap()
    .unwrap();
  format!("acct0001.m{row}")
}

fn with_alias(config: &mut MailAccountConfig) {
  config.aliases = vec![ALIAS.into()];
}

#[test]
fn draft_from_alias_carries_it() {
  let env = Env::new(with_alias);
  let draft = env
    .call(
      "create_draft",
      json!({ "to": [RILEY], "subject": "Hi", "body": "Hello.", "from": "Jordan@Park.example" }),
    )
    .unwrap();
  let raw = env.raw("Drafts", 0);
  assert_eq!(from_line(&raw), format!("From: <{ALIAS}>"));
  let message_id = raw.lines().find(|line| line.starts_with("Message-ID:")).unwrap();
  assert!(message_id.trim_end().ends_with("@park.example>"), "{message_id}");
  let shown = draft["from"].to_string();
  assert!(shown.contains(ALIAS), "{draft}");
  let sent = env
    .call(
      "send_message",
      json!({ "to": [RILEY], "subject": "Hi", "body": "Hello.", "from": ALIAS }),
    )
    .unwrap();
  assert!(sent["from"].to_string().contains(ALIAS), "{sent}");
  let bytes = String::from_utf8_lossy(&env.server.state().sent[0].bytes).into_owned();
  assert_eq!(from_line(&bytes), format!("From: <{ALIAS}>"));
}

#[test]
fn from_outside_the_account_is_refused() {
  let env = Env::new(with_alias);
  for operation in ["create_draft", "send_message"] {
    let error = env
      .call(
        operation,
        json!({ "to": [RILEY], "subject": "Hi", "body": "Hello.", "from": "rbrooks@example.com" }),
      )
      .unwrap_err();
    assert_eq!(error.code, "from_not_allowed");
    assert!(error.message.contains("jpark@example.com"), "{}", error.message);
    assert!(error.message.contains(ALIAS), "{}", error.message);
    assert!(error.message.contains("Nothing was saved or sent"), "{}", error.message);
  }
  assert_eq!(env.count("Drafts"), 0);
  assert!(env.server.state().sent.is_empty());
}

#[test]
fn reply_to_an_alias_goes_out_from_it() {
  let to_alias = format!(
    "Message-ID: <a1@example.com>\nDate: 12 Nov 2026 10:00:00 +0000\nFrom: {RILEY}\nTo: Jordan Park <{ALIAS}>\nCc: Jordan Park <jpark@example.com>, Casey Lee <clee@example.com>\nSubject: Alias plans\nMIME-Version: 1.0\nContent-Type: text/plain; charset=utf-8\n\nSee you there.\n"
  );
  let env = Env::seeded(with_alias, &[("INBOX", to_alias)]);
  let draft = env
    .call(
      "create_draft",
      json!({ "reply_to_message_identifier": env.inbox_id(3), "body": "Sounds good.", "reply_all": true }),
    )
    .unwrap();
  assert_eq!(
    draft["recipients"],
    json!({ "to": [RILEY], "cc": ["Casey Lee <clee@example.com>"] })
  );
  assert_eq!(from_line(&env.raw("Drafts", 0)), format!("From: <{ALIAS}>"));
}

#[test]
fn follow_up_on_own_alias_message_keeps_its_from() {
  let own = format!(
    "Message-ID: <s9@park.example>\nDate: 12 Nov 2026 10:00:00 +0000\nFrom: Jordan Alias <{ALIAS}>\nTo: {RILEY}\nCc: Jordan Park <jpark@example.com>\nSubject: Checking in\nMIME-Version: 1.0\nContent-Type: text/plain; charset=utf-8\n\nAny news?\n"
  );
  let env = Env::seeded(with_alias, &[("Sent", own)]);
  let draft = env
    .call(
      "create_draft",
      json!({ "reply_to_message_identifier": role_id(&env, MailboxRole::Sent, 1), "body": "Following up." }),
    )
    .unwrap();
  assert_eq!(draft["recipients"], json!({ "to": [RILEY] }));
  // The alias is an owner address in the cache, so the Sent name on it is the inherited sender name.
  assert_eq!(
    from_line(&env.raw("Drafts", 0)),
    format!("From: \"Jordan Alias\" <{ALIAS}>")
  );
  let account = env.call("list_accounts", json!({})).unwrap()["accounts"][0].clone();
  assert_eq!(account["aliases"], json!([ALIAS]));
  assert_eq!(account["sender_name"], "Jordan Alias");
}

#[test]
fn forward_without_own_address_uses_the_main_address() {
  let env = Env::new(with_alias);
  env
    .call(
      "create_draft",
      json!({ "forward_message_identifier": env.inbox_id(1), "to": ["Casey Lee <clee@example.com>"], "body": "FYI." }),
    )
    .unwrap();
  // m1 is addressed to the main address.
  assert_eq!(from_line(&env.raw("Drafts", 0)), "From: <jpark@example.com>");
}
