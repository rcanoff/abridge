use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use tokio::io::DuplexStream;

use super::fake::{Step, Transcript, expect, expect_prefix, send, serve};
use crate::imap::{Flag, IdleOutcome, ImapSession, MailboxRole, QresyncState, UidSet};
use crate::{Credentials, MailNetError, Timeouts};

const PASSWORD: &str = "app-pass-7Qx9";

fn credentials() -> Credentials {
  Credentials::new("jpark@example.com", PASSWORD.to_owned())
}

fn timeouts() -> Timeouts {
  Timeouts {
    connect: Duration::from_secs(5),
    command: Duration::from_secs(5),
    transfer: Duration::from_secs(5),
    idle_refresh: Duration::from_secs(5),
    poll_interval: Duration::from_secs(5),
  }
}

/// Greeting without AUTH=PLAIN, LOGIN, and the post-login capability code.
fn login(post_login_capabilities: &str) -> Vec<Step> {
  vec![
    send("* OK [CAPABILITY IMAP4rev1 LITERAL+] Dovecot ready.\n"),
    expect(&format!("A1 LOGIN \"jpark@example.com\" \"{PASSWORD}\"")),
    send(&format!("A1 OK [CAPABILITY {post_login_capabilities}] Logged in\n")),
  ]
}

fn qresync_login() -> Vec<Step> {
  let mut steps = login("IMAP4rev1 ENABLE CONDSTORE QRESYNC IDLE UIDPLUS MOVE ESEARCH SPECIAL-USE");
  steps.extend([expect("A2 ENABLE QRESYNC"), send("* ENABLED QRESYNC\nA2 OK Enabled\n")]);
  steps
}

async fn start(steps: Vec<Step>) -> (ImapSession<DuplexStream>, Transcript) {
  start_with(steps, timeouts()).await
}

async fn start_with(steps: Vec<Step>, timeouts: Timeouts) -> (ImapSession<DuplexStream>, Transcript) {
  let (stream, server) = serve(steps);
  let session = ImapSession::establish(stream, &credentials(), timeouts).await.unwrap();
  (session, server)
}

async fn finish(session: ImapSession<DuplexStream>, server: Transcript) -> String {
  drop(session);
  server.await.unwrap().unwrap()
}

#[tokio::test]
async fn logs_in_and_enables_qresync() {
  let (session, server) = start(qresync_login()).await;
  assert!(session.capabilities().qresync());
  assert!(session.capabilities().idle());
  assert!(session.qresync_enabled());
  assert!(session.is_usable());
  finish(session, server).await;
}

#[tokio::test]
async fn authenticates_with_sasl_plain() {
  let steps = vec![
    send("* OK [CAPABILITY IMAP4rev1 AUTH=PLAIN SASL-IR] ready\n"),
    expect_prefix("A1 AUTHENTICATE PLAIN "),
    send("A1 OK [CAPABILITY IMAP4rev1 IDLE] done\n"),
  ];
  let (session, server) = start(steps).await;
  assert!(session.capabilities().idle());
  assert!(!session.qresync_enabled());
  let transcript = finish(session, server).await;
  let encoded = transcript
    .lines()
    .next()
    .unwrap()
    .trim_start_matches("A1 AUTHENTICATE PLAIN ");
  assert_eq!(
    STANDARD.decode(encoded).unwrap(),
    format!("\0jpark@example.com\0{PASSWORD}").into_bytes()
  );
}

#[tokio::test]
async fn reads_capabilities_when_not_announced() {
  let steps = vec![
    send("* OK ready\n"),
    expect("A1 CAPABILITY"),
    send("* CAPABILITY IMAP4rev1 AUTH=PLAIN\nA1 OK done\n"),
    expect("A2 AUTHENTICATE PLAIN"),
    send("+ \n"),
    Step::ExpectBytes(format!("{}\r\n", STANDARD.encode(format!("\0jpark@example.com\0{PASSWORD}"))).into_bytes()),
    send("A2 OK logged in\n"),
    expect("A3 CAPABILITY"),
    send("* CAPABILITY IMAP4rev1 UIDPLUS\nA3 OK done\n"),
  ];
  let (session, server) = start(steps).await;
  assert!(session.capabilities().uidplus());
  assert!(!session.capabilities().has("AUTH=PLAIN"));
  finish(session, server).await;
}

#[tokio::test]
async fn auth_failure_hides_the_password() {
  let steps = vec![
    send("* OK [CAPABILITY IMAP4rev1] ready\n"),
    expect(&format!("A1 LOGIN \"jpark@example.com\" \"{PASSWORD}\"")),
    send(&format!(
      "A1 NO [AUTHENTICATIONFAILED] Invalid credentials {PASSWORD}\n"
    )),
    Step::Hold,
  ];
  let (stream, server) = serve(steps);
  let err = ImapSession::establish(stream, &credentials(), timeouts())
    .await
    .err()
    .unwrap();
  assert_eq!(err, MailNetError::AuthFailed);
  assert_eq!(err.code(), "auth_failed");
  assert!(!err.to_string().contains(PASSWORD));
  assert!(!format!("{err:?}").contains(PASSWORD));
  server.await.unwrap().unwrap();
}

#[tokio::test]
async fn lists_mailboxes_with_roles_and_literals() {
  let mut steps = login("IMAP4rev1");
  steps.extend([
    expect("A2 LIST \"\" \"*\""),
    send(concat!(
      "* LIST (\\HasNoChildren) \"/\" \"INBOX\"\n",
      "* LIST (\\HasNoChildren) \"/\" \"Sent Messages\"\n",
      "* LIST (\\HasNoChildren \\Trash) \"/\" \"Deleted Messages\"\n",
      "* LIST (\\HasNoChildren) \"/\" \"Junk\"\n",
      "* LIST (\\Noselect \\HasChildren) \"/\" \"Work\"\n",
      "* LIST (\\HasNoChildren) \"/\" \"Lixo Eletr&APQ-nico\"\n",
      "* LIST () \"/\" {13}\nWork/\"Quoted\"\n",
      "A2 OK List completed\n",
    )),
  ]);
  let (mut session, server) = start(steps).await;
  let mailboxes = session.list_mailboxes().await.unwrap();
  let role = |name: &str| mailboxes.iter().find(|m| m.name == name).unwrap().role;
  assert_eq!(role("INBOX"), Some(MailboxRole::Inbox));
  assert_eq!(role("Sent Messages"), Some(MailboxRole::Sent));
  assert_eq!(role("Deleted Messages"), Some(MailboxRole::Trash));
  assert_eq!(role("Junk"), Some(MailboxRole::Junk));
  assert_eq!(role("Lixo Eletrônico"), None);
  assert!(!mailboxes.iter().find(|m| m.name == "Work").unwrap().selectable);
  assert!(mailboxes.iter().any(|m| m.name == "Work/\"Quoted\""));
  finish(session, server).await;
}

#[tokio::test]
async fn qresync_select_reports_vanished_and_flags() {
  let mut steps = qresync_login();
  steps.extend([
    expect("A3 SELECT \"INBOX\" (QRESYNC (67890007 20050715194045000 41:211,214:541))"),
    send(concat!(
      "* FLAGS (\\Answered \\Flagged \\Draft \\Deleted \\Seen $MDNSent)\n",
      "* 314 EXISTS\n",
      "* OK [UIDVALIDITY 67890007] UIDs valid\n",
      "* OK [UIDNEXT 567] Predicted next UID\n",
      "* OK [HIGHESTMODSEQ 20050715194045319] Highest\n",
      "* VANISHED (EARLIER) 41,43:116,118,120:211,214:540\n",
      "* 49 FETCH (UID 117 FLAGS (\\Seen \\Answered) MODSEQ (20050715194045308))\n",
      "* 50 FETCH (UID 119 FLAGS (\\Draft $MDNSent) MODSEQ (20050715194045308))\n",
      "A3 OK [READ-WRITE] mailbox selected\n",
    )),
  ]);
  let (mut session, server) = start(steps).await;
  let state = QresyncState {
    uidvalidity: 67_890_007,
    highestmodseq: 20_050_715_194_045_000,
    known_uids: Some(UidSet::from_ranges([41..=211, 214..=541])),
  };
  let selected = session.select("INBOX", Some(&state)).await.unwrap();
  assert!(selected.resynced);
  assert_eq!(selected.exists, Some(314));
  assert_eq!(selected.uidnext, Some(567));
  assert_eq!(selected.highestmodseq, Some(20_050_715_194_045_319));
  assert_eq!(selected.vanished.to_string(), "41,43:116,118,120:211,214:540");
  assert_eq!(selected.changed_flags.len(), 2);
  assert!(selected.changed_flags[0].flags.seen && selected.changed_flags[0].flags.answered);
  assert_eq!(selected.changed_flags[1].flags.keywords, vec!["$MDNSent".to_owned()]);
  assert!(!selected.read_only);
  finish(session, server).await;
}

#[tokio::test]
async fn qresync_falls_back_when_refused() {
  let mut steps = qresync_login();
  steps.extend([
    expect("A3 SELECT \"INBOX\" (QRESYNC (9 100))"),
    send("A3 BAD unknown parameter\n"),
    expect("A4 SELECT \"INBOX\""),
    send("* 3 EXISTS\n* OK [UIDVALIDITY 9] ok\n* OK [NOMODSEQ] no modseq\nA4 OK [READ-WRITE] ok\n"),
  ]);
  let (mut session, server) = start(steps).await;
  let state = QresyncState {
    uidvalidity: 9,
    highestmodseq: 100,
    known_uids: None,
  };
  let selected = session.select("INBOX", Some(&state)).await.unwrap();
  assert!(!selected.resynced);
  assert_eq!(selected.highestmodseq, None);
  assert_eq!(selected.exists, Some(3));
  finish(session, server).await;
}

#[tokio::test]
async fn reconciles_without_qresync() {
  let mut steps = login("IMAP4rev1 UIDPLUS");
  steps.extend([
    expect("A2 SELECT \"INBOX\""),
    send("* 3 EXISTS\n* OK [UIDVALIDITY 5] ok\n* OK [UIDNEXT 8] ok\nA2 OK [READ-WRITE] ok\n"),
    expect("A3 UID SEARCH ALL"),
    send("* SEARCH 3 4 7\nA3 OK done\n"),
    expect("A4 UID FETCH 1:4294967295 (UID FLAGS)"),
    send(concat!(
      "* 1 FETCH (UID 3 FLAGS (\\Seen))\n",
      "* 2 FETCH (UID 4 FLAGS ())\n",
      "* 3 FETCH (UID 7 FLAGS (\\Flagged))\n",
      "A4 OK done\n",
    )),
  ]);
  let (mut session, server) = start(steps).await;
  let state = QresyncState {
    uidvalidity: 5,
    highestmodseq: 10,
    known_uids: None,
  };
  let selected = session.select("INBOX", Some(&state)).await.unwrap();
  assert!(!selected.resynced);
  assert_eq!(selected.highestmodseq, None);
  assert_eq!(session.uid_list().await.unwrap().to_string(), "3:4,7");
  let changes = session
    .fetch_flags(&UidSet::range(1, u32::MAX), Some(10))
    .await
    .unwrap();
  assert_eq!(changes.updates.len(), 3);
  assert!(changes.updates[2].flags.flagged);
  assert!(changes.vanished.is_empty());
  finish(session, server).await;
}

#[tokio::test]
async fn esearch_and_changedsince_with_condstore() {
  let mut steps = login("IMAP4rev1 CONDSTORE ESEARCH");
  steps.extend([
    expect("A2 UID SEARCH RETURN (ALL) ALL"),
    send("* ESEARCH (TAG \"A2\") UID ALL 1:3,7\nA2 OK done\n"),
    expect("A3 UID FETCH 1:3,7 (UID FLAGS MODSEQ) (CHANGEDSINCE 100)"),
    send("* 4 FETCH (UID 7 FLAGS (\\Seen) MODSEQ (120))\nA3 OK done\n"),
  ]);
  let (mut session, server) = start(steps).await;
  let uids = session.uid_list().await.unwrap();
  assert_eq!(uids.to_string(), "1:3,7");
  let changes = session.fetch_flags(&uids, Some(100)).await.unwrap();
  assert_eq!(changes.updates.len(), 1);
  assert_eq!(changes.updates[0].modseq, Some(120));
  finish(session, server).await;
}

#[tokio::test]
async fn qresync_fetch_flags_reports_vanished() {
  let mut steps = qresync_login();
  steps.extend([
    expect("A3 UID FETCH 1:4294967295 (UID FLAGS MODSEQ) (CHANGEDSINCE 500 VANISHED)"),
    send("* VANISHED (EARLIER) 3:4\n* 2 FETCH (UID 9 FLAGS () MODSEQ (510))\nA3 OK done\n"),
  ]);
  let (mut session, server) = start(steps).await;
  let changes = session
    .fetch_flags(&UidSet::range(1, u32::MAX), Some(500))
    .await
    .unwrap();
  assert_eq!(changes.vanished.to_string(), "3:4");
  assert_eq!(changes.updates[0].uid, 9);
  finish(session, server).await;
}

#[tokio::test]
async fn fetches_metadata_with_literal_headers_and_structure() {
  let header =
    "Message-ID: <a1@example.com>\r\nSubject: Quarterly report\r\nFrom: Jordan Park <jpark@example.com>\r\n\r\n";
  let response = format!(
    concat!(
      "* 1 FETCH (UID 42 FLAGS (\\Seen) INTERNALDATE \"17-Jul-1996 02:44:25 -0700\" RFC822.SIZE 2048 ",
      "BODYSTRUCTURE (((\"TEXT\" \"PLAIN\" (\"CHARSET\" \"UTF-8\") NIL NIL \"7BIT\" 120 4 NIL NIL NIL NIL)",
      "(\"TEXT\" \"HTML\" (\"CHARSET\" \"UTF-8\") NIL NIL \"QUOTED-PRINTABLE\" 900 20 NIL NIL NIL NIL) ",
      "\"ALTERNATIVE\" (\"BOUNDARY\" \"b2\") NIL NIL NIL)",
      "(\"APPLICATION\" \"PDF\" (\"NAME\" \"invoice.pdf\") \"<c1@example.com>\" NIL \"BASE64\" 5000 NIL ",
      "(\"ATTACHMENT\" (\"FILENAME\" \"invoice.pdf\")) NIL NIL) \"MIXED\" (\"BOUNDARY\" \"b1\") NIL NIL NIL) ",
      "MODSEQ (77) BODY[HEADER.FIELDS (MESSAGE-ID SUBJECT FROM)]<0> {{{}}}\r\n{})\r\n",
      "* 2 FETCH (UID 43 FLAGS () BODYSTRUCTURE (\"TEXT\" \"PLAIN\" ((\"CHARSET\" \"UTF-8\")) MODSEQ (78)\r\n",
      "A2 OK done\r\n",
    ),
    header.len(),
    header
  );
  let mut steps = login("IMAP4rev1 CONDSTORE");
  let fields = crate::imap::HEADER_FIELDS.join(" ");
  let max = crate::imap::MAX_HEADER_BYTES;
  steps.extend([
    expect(&format!(
      "A2 UID FETCH 42:43 (UID FLAGS INTERNALDATE RFC822.SIZE BODYSTRUCTURE MODSEQ BODY.PEEK[HEADER.FIELDS ({fields})]<0.{max}>) (CHANGEDSINCE 70)"
    )),
    Step::Send(response),
    expect(&format!(
      "A3 UID FETCH 43 (UID FLAGS INTERNALDATE RFC822.SIZE MODSEQ BODY.PEEK[HEADER.FIELDS ({fields})]<0.{max}>) (CHANGEDSINCE 70)"
    )),
    send("* 2 FETCH (UID 43 FLAGS () RFC822.SIZE 10 MODSEQ (78))\nA3 OK done\n"),
  ]);
  let (mut session, server) = start(steps).await;
  let messages = session
    .fetch_metadata(&UidSet::from_uids([42, 43]), Some(70))
    .await
    .unwrap();
  assert_eq!(messages.len(), 2);
  let first = &messages[0];
  assert_eq!(first.uid, 42);
  assert_eq!(first.modseq, Some(77));
  assert!(first.flags.seen);
  assert_eq!(first.internal_date, Some(837_596_665));
  assert_eq!(first.size, 2048);
  assert_eq!(first.header_bytes, header.as_bytes());
  let structure = first.structure.as_ref().unwrap();
  assert_eq!(structure.mime_type, "multipart/mixed");
  assert_eq!(structure.children[0].children[1].part_path, "1.2");
  assert_eq!(structure.children[0].children[1].transfer_encoding, "quoted-printable");
  let pdf = &structure.children[1];
  assert_eq!(
    (pdf.part_path.as_str(), pdf.mime_type.as_str(), pdf.size),
    ("2", "application/pdf", 5000)
  );
  assert_eq!(pdf.disposition.as_deref(), Some("attachment"));
  assert_eq!(pdf.raw_filename(), Some("invoice.pdf"));
  assert_eq!(pdf.content_id.as_deref(), Some("<c1@example.com>"));
  assert_eq!(messages[1].uid, 43);
  assert_eq!(messages[1].structure, None);
  finish(session, server).await;
}

#[tokio::test]
async fn fetches_full_message_and_parts_within_limits() {
  let body = "Subject: Hi\r\n\r\nHello Riley\r\n";
  let mut steps = login("IMAP4rev1");
  steps.extend([
    expect("A2 UID FETCH 42 (UID BODY.PEEK[]<0.1025>)"),
    Step::Send(format!(
      "* 1 FETCH (UID 42 BODY[]<0> {{{}}}\r\n{body})\r\nA2 OK done\r\n",
      body.len()
    )),
    expect("A3 UID FETCH 42 (UID BODY.PEEK[]<0.11>)"),
    Step::Send("* 1 FETCH (UID 42 BODY[]<0> {11}\r\nSubject: Hi)\r\nA3 OK done\r\n".to_owned()),
    expect("A4 UID FETCH 42 (UID BODY.PEEK[2.1]<0.101>)"),
    Step::Send("* 1 FETCH (UID 42 BODY[2.1]<0> {8}\r\nSGVsbG8=)\r\nA4 OK done\r\n".to_owned()),
    expect("A5 UID FETCH 99 (UID BODY.PEEK[]<0.101>)"),
    send("A5 OK done\n"),
  ]);
  let (mut session, server) = start(steps).await;
  assert_eq!(session.fetch_full(42, 1024).await.unwrap(), body.as_bytes());
  let err = session.fetch_full(42, 10).await.unwrap_err();
  assert_eq!(err.code(), "message_too_large");
  assert!(session.is_usable());
  assert_eq!(session.fetch_part(42, "2.1", 100).await.unwrap(), b"SGVsbG8=");
  assert_eq!(
    session.fetch_full(99, 100).await.unwrap_err(),
    MailNetError::MessageNotFound { uid: 99 }
  );
  assert_eq!(
    session.fetch_part(42, "1.x", 100).await.unwrap_err().code(),
    "invalid_input"
  );
  finish(session, server).await;
}

#[tokio::test]
async fn stores_flags() {
  let mut steps = login("IMAP4rev1 CONDSTORE");
  steps.extend([
    expect("A2 UID STORE 7 +FLAGS (\\Flagged)"),
    send("* 3 FETCH (UID 7 FLAGS (\\Seen \\Flagged) MODSEQ (900))\nA2 OK done\n"),
    expect("A3 UID STORE 7 -FLAGS (\\Seen)"),
    send("* 3 FETCH (UID 7 FLAGS (\\Flagged) MODSEQ (901))\nA3 OK done\n"),
  ]);
  let (mut session, server) = start(steps).await;
  let updates = session
    .store_flags(&UidSet::single(7), &[Flag::Flagged], &[Flag::Seen])
    .await
    .unwrap();
  assert_eq!(updates.len(), 1);
  assert!(updates[0].flags.flagged && !updates[0].flags.seen);
  assert_eq!(updates[0].modseq, Some(901));
  finish(session, server).await;
}

#[tokio::test]
async fn moves_with_move_command() {
  let mut steps = login("IMAP4rev1 MOVE UIDPLUS");
  steps.extend([
    expect("A2 UID MOVE 4 \"Archive\""),
    send("* OK [COPYUID 38505 4 10] Moved\n* 1 EXPUNGE\nA2 OK Done\n"),
    expect("A3 UID MOVE 5 \"Nowhere\""),
    send("A3 NO [TRYCREATE] No such mailbox\n"),
  ]);
  let (mut session, server) = start(steps).await;
  let outcome = session.move_messages(&UidSet::single(4), "Archive").await.unwrap();
  assert_eq!(outcome.uid_map, vec![(4, 10)]);
  assert_eq!(outcome.destination_uidvalidity, Some(38_505));
  assert!(outcome.removed_from_source);
  let err = session.move_messages(&UidSet::single(5), "Nowhere").await.unwrap_err();
  assert_eq!(
    err,
    MailNetError::MailboxNotFound {
      mailbox: "Nowhere".to_owned()
    }
  );
  finish(session, server).await;
}

#[tokio::test]
async fn move_falls_back_to_copy_and_expunge() {
  let mut steps = login("IMAP4rev1 UIDPLUS");
  steps.extend([
    expect("A2 UID COPY 4:5,9 \"Archive\""),
    send("A2 OK [COPYUID 38505 4:5,9 100:102] Done\n"),
    expect("A3 UID STORE 4:5,9 +FLAGS.SILENT (\\Deleted)"),
    send("A3 OK done\n"),
    expect("A4 UID EXPUNGE 4:5,9"),
    send("* 3 EXPUNGE\n* 3 EXPUNGE\n* 5 EXPUNGE\nA4 OK done\n"),
  ]);
  let (mut session, server) = start(steps).await;
  let outcome = session
    .move_messages(&UidSet::from_uids([4, 5, 9]), "Archive")
    .await
    .unwrap();
  assert_eq!(outcome.uid_map, vec![(4, 100), (5, 101), (9, 102)]);
  assert!(outcome.removed_from_source);
  finish(session, server).await;
}

#[tokio::test]
async fn move_without_uidplus_leaves_source_flagged() {
  let mut steps = login("IMAP4rev1");
  steps.extend([
    expect("A2 UID COPY 4 \"Archive\""),
    send("A2 OK Done\n"),
    expect("A3 UID STORE 4 +FLAGS.SILENT (\\Deleted)"),
    send("A3 OK done\n"),
  ]);
  let (mut session, server) = start(steps).await;
  let outcome = session.move_messages(&UidSet::single(4), "Archive").await.unwrap();
  assert!(outcome.uid_map.is_empty());
  assert!(!outcome.removed_from_source);
  assert_eq!(
    session.expunge_messages(&UidSet::single(4)).await.unwrap_err().code(),
    "unsupported"
  );
  finish(session, server).await;
}

#[tokio::test]
async fn appends_with_synchronizing_literal() {
  let message = "From: Jordan Park <jpark@example.com>\r\nSubject: Draft\r\n\r\nBody\r\n";
  let steps = vec![
    send("* OK [CAPABILITY IMAP4rev1] ready\n"),
    expect(&format!("A1 LOGIN \"jpark@example.com\" \"{PASSWORD}\"")),
    send("A1 OK [CAPABILITY IMAP4rev1 UIDPLUS] Logged in\n"),
    expect(&format!("A2 APPEND \"Drafts\" (\\Draft \\Seen) {{{}}}", message.len())),
    send("+ Ready for literal data\n"),
    Step::ExpectBytes(format!("{message}\r\n").into_bytes()),
    send("A2 OK [APPENDUID 38505 3955] APPEND completed\n"),
    expect(&format!("A3 APPEND \"Missing\" () {{{}}}", message.len())),
    send("A3 NO [TRYCREATE] Mailbox does not exist\n"),
  ];
  let (mut session, server) = start(steps).await;
  let outcome = session
    .append("Drafts", &[Flag::Draft, Flag::Seen], message.as_bytes())
    .await
    .unwrap();
  assert_eq!(outcome.uid, Some(3955));
  assert_eq!(outcome.uidvalidity, Some(38_505));
  let err = session.append("Missing", &[], message.as_bytes()).await.unwrap_err();
  assert_eq!(err.code(), "mailbox_not_found");
  assert!(session.is_usable());
  assert_eq!(
    session.append("Drafts", &[], b"bad\0bytes").await.unwrap_err().code(),
    "invalid_input"
  );
  finish(session, server).await;
}

#[tokio::test]
async fn appends_with_literal_plus() {
  let message = "Subject: x\r\n\r\ny\r\n";
  let mut steps = login("IMAP4rev1 LITERAL+");
  steps.extend([
    expect(&format!("A2 APPEND \"Sent Messages\" (\\Seen) {{{}+}}", message.len())),
    Step::ExpectBytes(format!("{message}\r\n").into_bytes()),
    send("A2 OK APPEND completed\n"),
  ]);
  let (mut session, server) = start(steps).await;
  let outcome = session
    .append("Sent Messages", &[Flag::Seen], message.as_bytes())
    .await
    .unwrap();
  assert_eq!(outcome.uid, None);
  finish(session, server).await;
}

fn select_inbox(tag: u32) -> Vec<Step> {
  vec![
    expect(&format!("A{tag} SELECT \"INBOX\"")),
    send(&format!(
      "* 4 EXISTS\n* OK [UIDVALIDITY 1] ok\nA{tag} OK [READ-WRITE] ok\n"
    )),
  ]
}

#[tokio::test]
async fn idle_wakes_on_new_mail() {
  let mut steps = login("IMAP4rev1 IDLE");
  steps.extend(select_inbox(2));
  steps.extend([
    expect("A3 IDLE"),
    send("+ idling\n"),
    Step::Pause(Duration::from_millis(20)),
    send("* 5 EXISTS\n"),
    expect("DONE"),
    send("A3 OK IDLE terminated\n"),
  ]);
  let (mut session, server) = start(steps).await;
  session.select("INBOX", None).await.unwrap();
  let outcome = session
    .idle(Duration::from_secs(60), std::future::pending())
    .await
    .unwrap();
  assert_eq!(outcome, IdleOutcome::Changed);
  assert!(session.is_usable());
  finish(session, server).await;
}

#[tokio::test(start_paused = true)]
async fn idle_refreshes_then_times_out() {
  let mut steps = login("IMAP4rev1 IDLE");
  steps.extend(select_inbox(2));
  for tag in 3..=5 {
    steps.extend([
      expect(&format!("A{tag} IDLE")),
      send("+ idling\n"),
      expect("DONE"),
      send(&format!("A{tag} OK done\n")),
    ]);
  }
  let timeouts = Timeouts {
    idle_refresh: Duration::from_secs(100),
    ..timeouts()
  };
  let (mut session, server) = start_with(steps, timeouts).await;
  session.select("INBOX", None).await.unwrap();
  let outcome = session
    .idle(Duration::from_secs(250), std::future::pending())
    .await
    .unwrap();
  assert_eq!(outcome, IdleOutcome::Timeout);
  finish(session, server).await;
}

#[tokio::test(start_paused = true)]
async fn idle_stops_on_interrupt() {
  let mut steps = login("IMAP4rev1 IDLE");
  steps.extend(select_inbox(2));
  steps.extend([
    expect("A3 IDLE"),
    send("+ idling\n"),
    expect("DONE"),
    send("A3 OK done\n"),
  ]);
  let (mut session, server) = start(steps).await;
  session.select("INBOX", None).await.unwrap();
  let outcome = session
    .idle(Duration::from_secs(600), tokio::time::sleep(Duration::from_secs(1)))
    .await
    .unwrap();
  assert_eq!(outcome, IdleOutcome::Interrupted);
  assert!(session.is_usable());
  finish(session, server).await;
}

#[tokio::test(start_paused = true)]
async fn idle_polls_without_idle_capability() {
  let mut steps = login("IMAP4rev1");
  steps.extend(select_inbox(2));
  steps.extend([
    expect("A3 NOOP"),
    send("A3 OK nothing\n"),
    expect("A4 NOOP"),
    send("* 6 EXISTS\nA4 OK done\n"),
  ]);
  let timeouts = Timeouts {
    poll_interval: Duration::from_secs(30),
    ..timeouts()
  };
  let (mut session, server) = start_with(steps, timeouts).await;
  session.select("INBOX", None).await.unwrap();
  let outcome = session
    .idle(Duration::from_secs(600), std::future::pending())
    .await
    .unwrap();
  assert_eq!(outcome, IdleOutcome::Changed);
  finish(session, server).await;
}

#[tokio::test]
async fn idle_requires_a_selected_mailbox() {
  let (mut session, server) = start(login("IMAP4rev1 IDLE")).await;
  let err = session
    .idle(Duration::from_secs(1), std::future::pending())
    .await
    .unwrap_err();
  assert_eq!(err.code(), "invalid_input");
  finish(session, server).await;
}

#[tokio::test(start_paused = true)]
async fn greeting_timeout() {
  let (stream, server) = serve(vec![Step::Hold]);
  let err = ImapSession::establish(stream, &credentials(), timeouts())
    .await
    .err()
    .unwrap();
  assert_eq!(
    err,
    MailNetError::CommandTimeout {
      command: "greeting",
      seconds: 5
    }
  );
  drop(server);
}

#[tokio::test(start_paused = true)]
async fn command_timeout_closes_the_session() {
  let mut steps = login("IMAP4rev1");
  steps.extend([expect("A2 NOOP"), Step::Hold]);
  let (mut session, _server) = start(steps).await;
  assert_eq!(session.noop().await.unwrap_err().code(), "command_timeout");
  assert!(!session.is_usable());
  assert_eq!(session.noop().await.unwrap_err(), MailNetError::ConnectionClosed);
}

#[tokio::test]
async fn dropped_command_poisons_the_session() {
  let mut steps = login("IMAP4rev1");
  steps.extend([expect("A2 NOOP"), Step::Hold]);
  let (mut session, _server) = start(steps).await;
  let attempt = tokio::time::timeout(Duration::from_millis(50), session.noop()).await;
  assert!(attempt.is_err());
  assert_eq!(session.noop().await.unwrap_err(), MailNetError::ConnectionClosed);
}

#[tokio::test]
async fn bye_closes_the_session() {
  let mut steps = login("IMAP4rev1");
  steps.extend([expect("A2 LOGOUT"), send("* BYE Logging out\nA2 OK Logout completed\n")]);
  let (session, server) = start(steps).await;
  session.logout().await.unwrap();
  server.await.unwrap().unwrap();
}

#[tokio::test]
async fn creates_special_use_mailbox() {
  let mut steps = login("IMAP4rev1 CREATE-SPECIAL-USE");
  steps.extend([
    expect("A2 CREATE \"Drafts\" (USE (\\Drafts))"),
    send("A2 NO [ALREADYEXISTS] Mailbox exists\n"),
    expect("A3 STATUS \"Drafts\" (MESSAGES UNSEEN UIDNEXT UIDVALIDITY)"),
    send("* STATUS \"Drafts\" (MESSAGES 2 UNSEEN 1 UIDNEXT 5 UIDVALIDITY 77)\nA3 OK done\n"),
  ]);
  let (mut session, server) = start(steps).await;
  session
    .create_mailbox("Drafts", Some(MailboxRole::Drafts))
    .await
    .unwrap();
  let status = session.status("Drafts").await.unwrap();
  assert_eq!(
    (status.messages, status.unseen, status.uidnext, status.uidvalidity),
    (Some(2), Some(1), Some(5), Some(77))
  );
  finish(session, server).await;
}

#[tokio::test]
async fn uid_absence_requires_an_explicit_empty_search_result() {
  let mut steps = login("IMAP4rev1");
  steps.extend([
    expect("A2 UID SEARCH UID 12"),
    send("* 1 FETCH (UID 12)\nA2 OK done\n"),
    expect("A3 UID SEARCH UID 12"),
    send("* SEARCH 12\nA3 OK done\n"),
    expect("A4 UID SEARCH UID 12"),
    send("* SEARCH\nA4 OK done\n"),
  ]);
  let (mut session, server) = start(steps).await;
  assert!(session.uid_present(12).await.is_err());
  assert!(session.uid_present(12).await.unwrap());
  assert!(!session.uid_present(12).await.unwrap());
  finish(session, server).await;
}

#[tokio::test]
async fn finds_appended_message_by_id() {
  let mut steps = login("IMAP4rev1");
  steps.extend([
    expect("A2 UID SEARCH HEADER Message-ID \"<d1@example.com>\""),
    send("* SEARCH 12\nA2 OK done\n"),
  ]);
  let (mut session, server) = start(steps).await;
  assert_eq!(
    session.find_by_message_id("<d1@example.com>").await.unwrap(),
    UidSet::single(12)
  );
  assert_eq!(
    session.find_by_message_id("<x>\r\nA9 LOGOUT").await.unwrap_err().code(),
    "invalid_input"
  );
  finish(session, server).await;
}

fn body_literal(seq: u32, uid: u32, section: &str, bytes: &str) -> String {
  format!(
    "* {seq} FETCH (UID {uid} BODY[{section}]<0> {{{}}}\r\n{bytes})\r\n",
    bytes.len()
  )
}

#[tokio::test]
async fn batch_fetch_streams_each_message() {
  let first = "Subject: one\r\n\r\nHello Riley\r\n";
  let second = "Subject: two\r\n\r\nHello Jordan\r\n";
  let mut steps = login("IMAP4rev1");
  steps.extend([
    expect("A2 UID FETCH 4:5,9 (UID BODY.PEEK[]<0.1025>)"),
    Step::Send(format!(
      "{}* 2 FETCH (UID 5 FLAGS (\\Seen))\r\n{}A2 OK done\r\n",
      body_literal(1, 9, "", second),
      body_literal(3, 4, "", first)
    )),
  ]);
  let (mut session, server) = start(steps).await;
  let mut seen = Vec::new();
  let outcome = session
    .fetch_bodies(&UidSet::from_uids([4, 5, 9]), 1024, 1 << 20, |message| {
      seen.push(message)
    })
    .await
    .unwrap();
  assert_eq!(seen.iter().map(|m| m.uid).collect::<Vec<_>>(), vec![9, 4]);
  assert_eq!(
    seen[1].section(""),
    Some(&crate::imap::SectionData::Bytes(first.as_bytes().to_vec()))
  );
  assert_eq!(outcome.delivered.to_string(), "4,9");
  assert_eq!(outcome.missing.to_string(), "5");
  assert_eq!(outcome.bytes, (first.len() + second.len()) as u64);
  assert!(session.is_usable());
  finish(session, server).await;
}

#[tokio::test]
async fn batch_marks_message_over_cap_and_keeps_going() {
  let small = "Subject: s\r\n\r\nok\r\n";
  let big_cut = "x".repeat(21);
  let mut steps = login("IMAP4rev1");
  steps.extend([
    expect("A2 UID FETCH 1:2 (UID BODY.PEEK[]<0.21>)"),
    Step::Send(format!(
      "{}{}A2 OK done\r\n",
      body_literal(1, 1, "", &big_cut),
      body_literal(2, 2, "", small)
    )),
  ]);
  let (mut session, server) = start(steps).await;
  let mut seen = Vec::new();
  session
    .fetch_bodies(&UidSet::range(1, 2), 20, 1 << 20, |message| seen.push(message))
    .await
    .unwrap();
  assert_eq!(seen[0].section(""), Some(&crate::imap::SectionData::TooLarge));
  assert_eq!(
    seen[1].section(""),
    Some(&crate::imap::SectionData::Bytes(small.as_bytes().to_vec()))
  );
  assert!(session.is_usable());
  finish(session, server).await;
}

#[tokio::test]
async fn batch_fetches_several_parts() {
  let mut steps = login("IMAP4rev1");
  steps.extend([
    expect("A2 UID FETCH 7 (UID BODY.PEEK[1]<0.101> BODY.PEEK[2.1]<0.101>)"),
    Step::Send("* 1 FETCH (UID 7 BODY[1]<0> {5}\r\nplain BODY[2.1] NIL)\r\nA2 OK done\r\n".to_owned()),
  ]);
  let (mut session, server) = start(steps).await;
  let mut seen = Vec::new();
  let sections = ["1".to_owned(), "2.1".to_owned()];
  session
    .fetch_sections(&UidSet::single(7), &sections, 100, 1 << 20, |message| {
      seen.push(message)
    })
    .await
    .unwrap();
  assert_eq!(
    seen[0].section("1"),
    Some(&crate::imap::SectionData::Bytes(b"plain".to_vec()))
  );
  assert_eq!(seen[0].section("2.1"), Some(&crate::imap::SectionData::Absent));
  finish(session, server).await;
}

#[tokio::test]
async fn interrupted_batch_keeps_delivered_messages() {
  let first = "Subject: one\r\n\r\nHello\r\n";
  let mut steps = login("IMAP4rev1");
  steps.extend([
    expect("A2 UID FETCH 1:3 (UID BODY.PEEK[]<0.1025>)"),
    Step::Send(format!(
      "{}* 2 FETCH (UID 2 BODY[]<0> {{500}}\r\npartial",
      body_literal(1, 1, "", first)
    )),
  ]);
  let (mut session, server) = start(steps).await;
  let mut seen = Vec::new();
  let err = session
    .fetch_bodies(&UidSet::range(1, 3), 1024, 1 << 20, |message| seen.push(message.uid))
    .await
    .unwrap_err();
  assert_eq!(err, MailNetError::ConnectionClosed);
  assert_eq!(seen, vec![1]);
  assert!(!session.is_usable());
  drop(server);
}

#[tokio::test]
async fn batch_refuses_total_overrun() {
  let body = "x".repeat(10);
  let mut steps = login("IMAP4rev1");
  steps.extend([
    expect("A2 UID FETCH 1:2 (UID BODY.PEEK[]<0.101>)"),
    Step::Send(format!(
      "{}{}A2 OK done\r\n",
      body_literal(1, 1, "", &body),
      body_literal(2, 2, "", &body)
    )),
  ]);
  let (mut session, server) = start(steps).await;
  let mut seen = 0;
  let err = session
    .fetch_bodies(&UidSet::range(1, 2), 100, 15, |_| seen += 1)
    .await
    .unwrap_err();
  assert_eq!(err.code(), "protocol_error");
  assert_eq!(seen, 1);
  assert!(!session.is_usable());
  drop(server);
}

#[tokio::test]
async fn throttled_fetch_and_login() {
  let mut steps = login("IMAP4rev1");
  steps.extend([
    expect("A2 UID FETCH 1 (UID BODY.PEEK[]<0.101>)"),
    send("A2 NO [LIMIT] Too many commands, slow down\n"),
  ]);
  let (mut session, server) = start(steps).await;
  let err = session
    .fetch_bodies(&UidSet::single(1), 100, 1 << 20, |_| {})
    .await
    .unwrap_err();
  assert_eq!(err.code(), "throttled");
  assert!(err.is_retryable());
  assert!(session.is_usable());
  finish(session, server).await;

  let steps = vec![
    send("* OK [CAPABILITY IMAP4rev1] ready\n"),
    expect(&format!("A1 LOGIN \"jpark@example.com\" \"{PASSWORD}\"")),
    send("A1 NO [UNAVAILABLE] Maximum number of connections exceeded\n"),
    Step::Hold,
  ];
  let (stream, server) = serve(steps);
  let err = ImapSession::establish(stream, &credentials(), timeouts())
    .await
    .err()
    .unwrap();
  assert_eq!(err.code(), "throttled");
  drop(server);

  let (stream, server) = serve(vec![send("* BYE Too many simultaneous connections\n"), Step::Hold]);
  let err = ImapSession::establish(stream, &credentials(), timeouts())
    .await
    .err()
    .unwrap();
  assert_eq!(err.code(), "throttled");
  drop(server);
}

#[tokio::test]
async fn probe_uses_list_status_in_one_command() {
  let mut steps = login("IMAP4rev1 CONDSTORE LIST-STATUS");
  steps.extend([
    expect("A2 LIST \"\" \"*\" RETURN (STATUS (MESSAGES UNSEEN UIDNEXT UIDVALIDITY HIGHESTMODSEQ))"),
    send(concat!(
      "* LIST (\\HasNoChildren) \"/\" \"INBOX\"\n",
      "* STATUS \"INBOX\" (MESSAGES 12 UNSEEN 3 UIDNEXT 40 UIDVALIDITY 7 HIGHESTMODSEQ 900)\n",
      "* LIST (\\Noselect \\HasChildren) \"/\" \"Work\"\n",
      "* LIST (\\HasNoChildren) \"/\" \"Lixo Eletr&APQ-nico\"\n",
      "* STATUS \"Lixo Eletr&APQ-nico\" (MESSAGES 1 UNSEEN 0 UIDNEXT 2 UIDVALIDITY 9 HIGHESTMODSEQ 5)\n",
      "* LIST (\\HasNoChildren) \"/\" \"Sent Messages\"\n",
      "* STATUS \"Sent Messages\" (MESSAGES 4 UNSEEN 0 UIDNEXT 5 UIDVALIDITY 8 HIGHESTMODSEQ 33)\n",
      "A2 OK List completed\n",
    )),
  ]);
  let (mut session, server) = start(steps).await;
  let (probed, method) = session.probe_mailboxes().await.unwrap();
  assert_eq!(method, crate::imap::ProbeMethod::ListStatus);
  let find = |name: &str| probed.iter().find(|p| p.mailbox.name == name).unwrap();
  let inbox = find("INBOX").status.unwrap();
  assert_eq!(
    (
      inbox.messages,
      inbox.unseen,
      inbox.uidnext,
      inbox.uidvalidity,
      inbox.highestmodseq
    ),
    (Some(12), Some(3), Some(40), Some(7), Some(900))
  );
  assert_eq!(find("Lixo Eletrônico").status.unwrap().messages, Some(1));
  assert_eq!(find("Work").status, None);
  assert_eq!(find("Sent Messages").mailbox.role, Some(MailboxRole::Sent));
  finish(session, server).await;
}

#[tokio::test]
async fn probe_falls_back_to_status_per_mailbox() {
  let mut steps = login("IMAP4rev1");
  steps.extend([
    expect("A2 LIST \"\" \"*\""),
    send("* LIST () \"/\" \"INBOX\"\n* LIST () \"/\" \"Archive\"\n* LIST () \"/\" \"Gone\"\nA2 OK done\n"),
    expect("A3 STATUS \"INBOX\" (MESSAGES UNSEEN UIDNEXT UIDVALIDITY)"),
    send("* STATUS \"INBOX\" (MESSAGES 2 UNSEEN 1 UIDNEXT 3 UIDVALIDITY 1)\nA3 OK done\n"),
    expect("A4 STATUS \"Archive\" (MESSAGES UNSEEN UIDNEXT UIDVALIDITY)"),
    send("* STATUS \"Archive\" (MESSAGES 5 UNSEEN 0 UIDNEXT 6 UIDVALIDITY 2)\nA4 OK done\n"),
    expect("A5 STATUS \"Gone\" (MESSAGES UNSEEN UIDNEXT UIDVALIDITY)"),
    send("A5 NO [NONEXISTENT] No such mailbox\n"),
  ]);
  let (mut session, server) = start(steps).await;
  let (probed, method) = session.probe_mailboxes().await.unwrap();
  assert_eq!(method, crate::imap::ProbeMethod::StatusEach);
  assert_eq!(probed.len(), 3);
  assert_eq!(probed[1].status.unwrap().messages, Some(5));
  assert_eq!(probed[1].status.unwrap().highestmodseq, None);
  assert_eq!(probed[2].status, None);
  finish(session, server).await;
}

#[tokio::test]
async fn throttled_status_is_reported() {
  let mut steps = login("IMAP4rev1");
  steps.extend([
    expect("A2 STATUS \"INBOX\" (MESSAGES UNSEEN UIDNEXT UIDVALIDITY)"),
    send("A2 NO [LIMIT] slow down\n"),
  ]);
  let (mut session, server) = start(steps).await;
  assert_eq!(session.status("INBOX").await.unwrap_err().code(), "throttled");
  finish(session, server).await;
}

#[tokio::test]
async fn gmail_metadata_light_fetch_and_search() {
  let mut steps = login("IMAP4rev1 X-GM-EXT-1 CONDSTORE");
  let fields = crate::imap::HEADER_FIELDS.join(" ");
  let max = crate::imap::MAX_HEADER_BYTES;
  steps.extend([
    expect(&format!(
      "A2 UID FETCH 5:6 (UID FLAGS INTERNALDATE RFC822.SIZE MODSEQ X-GM-MSGID X-GM-THRID BODY.PEEK[HEADER.FIELDS ({fields})]<0.{max}>)"
    )),
    Step::Send(
      "* 1 FETCH (UID 5 FLAGS () RFC822.SIZE 10 MODSEQ (3) X-GM-MSGID 1278455344230334865 X-GM-THRID 1266894439832287888 BODY[HEADER.FIELDS (SUBJECT)]<0> {13}\r\nSubject: hi\r\n)\r\n\
       * 2 FETCH (UID 6 X-GM-MSGID 12 BODY[HEADER.FIELDS (MESSAGE-ID)]<0> {32}\r\nMessage-ID: <sent@example.com>\r\n)\r\nA2 OK done\r\n"
        .to_owned(),
    ),
    expect("A3 UID FETCH 1:2 (UID FLAGS X-GM-MSGID MODSEQ)"),
    send("* 1 FETCH (UID 1 FLAGS (\\Seen) X-GM-MSGID 11 MODSEQ (9))\n* 2 FETCH (UID 2 FLAGS () X-GM-MSGID 12 MODSEQ (9))\nA3 OK done\n"),
    expect("A4 UID SEARCH X-GM-MSGID 11"),
    send("* SEARCH 1\nA4 OK done\n"),
    expect("A5 UID FETCH 1 (UID BODYSTRUCTURE)"),
    send("* 1 FETCH (UID 1 BODYSTRUCTURE (\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 4 1 NIL NIL NIL NIL))\nA5 OK done\n"),
  ]);
  let (mut session, server) = start(steps).await;
  assert!(session.capabilities().gmail());
  let meta = session
    .fetch_metadata_with(&UidSet::range(5, 6), None, false)
    .await
    .unwrap();
  assert_eq!(meta[0].gm_msgid, Some(1_278_455_344_230_334_865));
  assert_eq!(meta[0].gm_thrid, Some(1_266_894_439_832_287_888));
  assert_eq!(meta[0].structure, None);
  assert!(meta[0].flags_present);
  assert!(!meta[1].flags_present);
  let light = session.fetch_gmail_ids(&UidSet::range(1, 2)).await.unwrap();
  assert_eq!(light.len(), 2);
  assert!(light[0].flags.seen && light[0].gm_msgid == 11 && light[0].modseq == Some(9));
  assert_eq!(session.find_by_gmail_id(11).await.unwrap(), UidSet::single(1));
  let structures = session.fetch_structures(&UidSet::single(1)).await.unwrap();
  assert_eq!(structures[0].1.as_ref().unwrap().mime_type, "text/plain");
  finish(session, server).await;
}

#[tokio::test]
async fn message_id_search_without_a_result_line_finds_nothing() {
  let mut steps = login("IMAP4rev1");
  steps.extend([
    expect("A2 UID SEARCH HEADER Message-ID \"d1@example.com\""),
    send("A2 OK done\n"),
    expect("A3 UID SEARCH UID 12"),
    send("A3 OK done\n"),
  ]);
  let (mut session, server) = start(steps).await;
  assert!(session.find_by_message_id("d1@example.com").await.unwrap().is_empty());
  assert_eq!(session.uid_present(12).await.unwrap_err().code(), "protocol_error");
  finish(session, server).await;
}

#[tokio::test]
async fn an_unreadable_search_result_is_not_an_empty_one() {
  for line in [
    "* SEARCH 42 (MODSEQ 123)",
    "* search 42 (MODSEQ 123)",
    "* ESEARCH (TAG \"A2\") UID ALL 42",
    "* Esearch (TAG \"A2\") UID ALL 42",
  ] {
    let mut steps = login("IMAP4rev1");
    steps.extend([
      expect("A2 UID SEARCH HEADER Message-ID \"d1@example.com\""),
      send(&format!("{line}\nA2 OK done\n")),
    ]);
    let (mut session, server) = start(steps).await;
    let found = session.find_by_message_id("d1@example.com").await;
    assert_eq!(found.unwrap_err().code(), "protocol_error", "{line}");
    finish(session, server).await;
  }
}

#[tokio::test]
async fn uid_list_without_a_result_line_is_empty_only_for_an_empty_mailbox() {
  for (capability, command) in [
    ("IMAP4rev1", "A3 UID SEARCH ALL"),
    ("IMAP4rev1 ESEARCH", "A3 UID SEARCH RETURN (ALL) ALL"),
  ] {
    for (selected, during, empty) in [
      ("* 0 EXISTS\n", "", true),
      ("* 3 EXISTS\n", "", false),
      ("", "", false),
      ("* 0 EXISTS\n", "* 1 EXISTS\n", false),
    ] {
      let mut steps = login(capability);
      steps.extend([
        expect("A2 SELECT \"INBOX\""),
        send(&format!("{selected}* OK [UIDVALIDITY 5] ok\nA2 OK [READ-WRITE] ok\n")),
        expect(command),
        send(&format!("{during}A3 OK done\n")),
      ]);
      let (mut session, server) = start(steps).await;
      session.select("INBOX", None).await.unwrap();
      let outcome = session.uid_list().await;
      let outcome = outcome.map(|uids| uids.is_empty()).map_err(|error| error.code());
      let expected = if empty { Ok(true) } else { Err("protocol_error") };
      assert_eq!(outcome, expected, "{command}: {selected:?} then {during:?}");
      finish(session, server).await;
    }
  }
}

#[tokio::test]
async fn gmail_throttle_answers() {
  for answer in [
    "A2 NO [THROTTLED] Account exceeded command or bandwidth limits",
    "A2 NO [OVERQUOTA] Account exceeded bandwidth limits",
    "A2 NO Too many simultaneous connections",
  ] {
    let mut steps = login("IMAP4rev1");
    steps.extend([expect("A2 NOOP"), send(&format!("{answer}\n"))]);
    let (mut session, server) = start(steps).await;
    assert_eq!(session.noop().await.unwrap_err().code(), "throttled", "{answer}");
    finish(session, server).await;
  }
}

#[tokio::test]
async fn probe_asks_for_special_use_attributes() {
  let mut steps = login("IMAP4rev1 LIST-STATUS SPECIAL-USE X-GM-EXT-1");
  steps.extend([
    expect("A2 LIST \"\" \"*\" RETURN (SPECIAL-USE STATUS (MESSAGES UNSEEN UIDNEXT UIDVALIDITY))"),
    send(concat!(
      "* LIST (\\HasNoChildren \\Flagged) \"/\" \"[Gmail]/Starred\"\n",
      "* STATUS \"[Gmail]/Starred\" (MESSAGES 3 UNSEEN 0 UIDNEXT 4 UIDVALIDITY 9)\n",
      "* LIST (\\HasNoChildren \\Important) \"/\" \"[Gmail]/Important\"\n",
      "* STATUS \"[Gmail]/Important\" (MESSAGES 2 UNSEEN 0 UIDNEXT 3 UIDVALIDITY 8)\n",
      "A2 OK done\n",
    )),
  ]);
  let (mut session, server) = start(steps).await;
  let (probed, _) = session.probe_mailboxes().await.unwrap();
  assert!(probed[0].mailbox.attributes.iter().any(|a| a == "\\Flagged"));
  assert!(probed[1].mailbox.attributes.iter().any(|a| a == "\\Important"));
  finish(session, server).await;
}
