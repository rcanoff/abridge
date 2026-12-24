//! Write-through operations: the server changes first, then the cache follows its answer.

use abridge_mail_store::MailboxRole;

use super::fixture::{Harness, JORDAN, RILEY, message, tuning};
use crate::mail::fake::FakeServer;
use crate::mail::ops::send::Filed;
use crate::mail::ops::write::FlagWrite;

fn synced() -> Harness {
  let server = FakeServer::new(true);
  server.add(
    "INBOX",
    &message("m1", RILEY, "Lunch on Friday", "Shall we try the new noodle place?", 9),
    &[],
  );
  let h = Harness::new(server, tuning());
  let mut session = h.session();
  h.full_pass(&mut session);
  h
}

#[test]
fn flag_writes_reach_server_then_cache() {
  let h = synced();
  let row = h.row(MailboxRole::Inbox, 1).unwrap();
  let outcomes = h
    .account
    .set_flags(
      &[row],
      FlagWrite {
        seen: Some(true),
        flagged: Some(true),
      },
      None,
      false,
      None,
    )
    .unwrap();
  assert_eq!(outcomes.len(), 1);
  assert_eq!(outcomes[0].changes.len(), 1);
  let flags = h.server.flags_of("INBOX", 1).unwrap();
  assert!(flags.contains(&"\\Seen".to_owned()) && flags.contains(&"\\Flagged".to_owned()));
  let cached = h.read(|s| s.message(row)).unwrap().flags;
  assert!(cached.seen && cached.flagged);

  let unread = h
    .account
    .set_flags(
      &[row, 999],
      FlagWrite {
        seen: Some(false),
        flagged: None,
      },
      None,
      false,
      None,
    )
    .unwrap();
  assert_eq!(unread[0].changes.len(), 1);
  assert_eq!(unread[1].error.as_ref().unwrap().code, "message_not_found");
  assert!(!h.read(|s| s.message(row)).unwrap().flags.seen);
}

#[test]
fn moves_keep_the_identifier() {
  let h = synced();
  let row = h.row(MailboxRole::Inbox, 1).unwrap();
  let moved = h
    .account
    .move_messages(&[row], "archive", None, false, false, None)
    .unwrap();
  assert_eq!(moved[0].changes.len(), 1);
  assert!(h.server.uids("INBOX").is_empty());
  assert_eq!(h.server.uids("Archive"), vec![1]);
  let detail = h.read(|s| s.message(row)).unwrap();
  assert_eq!(detail.locations.len(), 1);
  assert_eq!(detail.locations[0].mailbox_role, Some(MailboxRole::Archive));
  assert_eq!(h.row(MailboxRole::Archive, 1), Some(row));

  let again = h
    .account
    .move_messages(&[row], "Archive", None, false, false, None)
    .unwrap();
  assert!(again[0].changes.is_empty() && again[0].error.is_none());

  let trashed = h.account.trash_messages(&[row], false, None).unwrap();
  assert_eq!(trashed[0].changes.len(), 1);
  assert_eq!(h.server.uids("Trash"), vec![1]);
  assert_eq!(h.row(MailboxRole::Trash, 1), Some(row));

  let missing = h
    .account
    .move_messages(&[row], "Nowhere", None, false, false, None)
    .unwrap_err();
  assert_eq!(missing.code, "mailbox_not_found");
}

#[test]
fn drafts_are_saved_sent_and_filed() {
  let h = synced();
  assert!(h.read(|s| s.mailbox_by_role(MailboxRole::Drafts)).is_none());
  let draft = format!(
    "Message-ID: <d1@example.com>\r\nDate: 15 Nov 2026 10:00:00 +0000\r\nFrom: {JORDAN}\r\nTo: {RILEY}\r\nBcc: Jordan Park <jpark@example.com>\r\nSubject: Friday\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nFriday works for me.\r\n"
  );
  let saved = h.account.save_draft(draft.as_bytes(), None).unwrap();
  let draft_row = saved.message_id.unwrap();
  assert_eq!(saved.mailbox_path, "Drafts");
  assert_eq!(h.server.uids("Drafts"), vec![1]);
  let drafts = h.mailbox(MailboxRole::Drafts);
  assert_eq!(drafts.total, 1);
  let cached = h.read(|s| s.message(draft_row)).unwrap();
  assert!(cached.flags.draft);
  assert!(cached.body.unwrap().markdown.contains("Friday works"));

  let (sent, _) = h.account.send_draft(draft_row, None).unwrap();
  assert_eq!(sent.accepted.len(), 2);
  assert_eq!(sent.draft_removed, Some(Ok(())));
  assert!(matches!(sent.sent_copy, Filed::Appended(_)));
  let state = h.server.state();
  assert_eq!(state.sent.len(), 1);
  assert!(!String::from_utf8_lossy(&state.sent[0].bytes).contains("Bcc:"));
  assert_eq!(state.sent[0].from, "jpark@example.com");
  drop(state);
  assert!(h.server.uids("Drafts").is_empty());
  assert_eq!(h.server.uids("Sent"), vec![1]);
  assert_eq!(h.mailbox(MailboxRole::Drafts).total, 0);
  assert_eq!(h.mailbox(MailboxRole::Sent).total, 1);
}

#[test]
fn writes_respect_account_permissions() {
  let h = Harness::new(FakeServer::new(true), tuning());
  let mut config = super::fixture::account_config("acct0002", crate::mail::fake::PASSWORD, super::fixture::KEY_HEX);
  config.allow_write = false;
  config.allow_send = false;
  let settings = crate::mail::account::AccountSettings::from_config(config, h.dir.path()).unwrap();
  let (_cancel, receiver) = tokio::sync::watch::channel(false);
  let locked = std::sync::Arc::new(crate::mail::account::MailAccount::new(
    settings,
    h.account.transport.clone(),
    h.rt.handle().clone(),
    receiver,
    tuning(),
  ));
  assert_eq!(
    locked
      .set_flags(&[1], FlagWrite::default(), None, false, None)
      .unwrap_err()
      .code,
    "account_write_disabled"
  );
  assert_eq!(
    locked.trash_messages(&[1], false, None).unwrap_err().code,
    "account_write_disabled"
  );
  assert_eq!(
    locked.trash_messages(&[1], true, None).unwrap_err().code,
    "account_write_disabled"
  );
  assert_eq!(
    locked.save_draft(b"x", None).unwrap_err().code,
    "account_write_disabled"
  );
  assert_eq!(
    locked.send_message(b"x", &[], None).unwrap_err().code,
    "account_send_disabled"
  );
  assert_eq!(h.server.connections_logged_in(), 0);
}

#[test]
fn live_permissions_switch_separately() {
  let h = synced();
  let row = h.row(MailboxRole::Inbox, 1).unwrap();
  let text = message("live", JORDAN, "Friday", "Friday works for me.", 10).replace('\n', "\r\n");
  let recipients = ["rbrooks@example.com".to_owned()];
  let write = |flagged: bool| {
    let flags = FlagWrite {
      seen: None,
      flagged: Some(flagged),
    };
    h.account
      .set_flags(&[row], flags, None, false, None)
      .map(|outcomes| outcomes[0].changes.len())
      .map_err(|error| error.code)
  };
  let send = || {
    h.account
      .send_message(text.as_bytes(), &recipients, None)
      .map(|outcome| outcome.accepted.len())
      .map_err(|error| error.code)
  };
  let flagged = || h.server.flags_of("INBOX", 1).unwrap().contains(&"\\Flagged".to_owned());
  let sent = || h.server.state().sent.len();

  h.account.set_write_access(false, false);
  assert_eq!(write(true), Err("account_write_disabled"));
  assert_eq!(send(), Err("account_send_disabled"));
  assert_eq!((flagged(), sent()), (false, 0));

  h.account.set_write_access(false, true);
  assert_eq!(write(true), Err("account_write_disabled"));
  assert_eq!(send(), Ok(1));
  assert_eq!((flagged(), sent()), (false, 1));

  h.account.set_write_access(true, false);
  assert_eq!(write(true), Ok(1));
  assert_eq!(send(), Err("account_send_disabled"));
  assert_eq!((flagged(), sent()), (true, 1));

  h.account.set_write_access(false, false);
  assert_eq!(write(false), Err("account_write_disabled"));
  assert_eq!(send(), Err("account_send_disabled"));
  assert_eq!((flagged(), sent()), (true, 1));
}
