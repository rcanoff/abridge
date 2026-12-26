//! Live run against a local Dovecot with plaintext login on a loopback port. Ignored by default;
//! run with `ABRIDGE_TEST_DOVECOT=127.0.0.1:31143 cargo test -p abridge_mail_net -- --ignored`.
//! Dovecot needs `ssl = no`, `disable_plaintext_auth = no`, a static passdb with password
//! `pass`, and special-use Sent/Drafts/Trash/Archive mailboxes.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use abridge_mail_net::imap::{Flag, IdleOutcome, MailboxRole, QresyncState, UidSet};
use abridge_mail_net::{Credentials, ImapSession, Timeouts};
use tokio::net::TcpStream;

async fn open(address: &str, user: &str) -> ImapSession<TcpStream> {
  let stream = TcpStream::connect(address).await.unwrap();
  ImapSession::establish(stream, &Credentials::new(user, "pass".to_owned()), Timeouts::default())
    .await
    .unwrap()
}

#[tokio::test]
#[ignore = "needs a local Dovecot; set ABRIDGE_TEST_DOVECOT"]
async fn full_session_against_dovecot() {
  let Ok(address) = std::env::var("ABRIDGE_TEST_DOVECOT") else {
    return;
  };
  let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
  let user = format!("jpark-{nanos}@example.com");
  let mut session = open(&address, &user).await;
  assert!(session.qresync_enabled());

  let mailboxes = session.list_mailboxes().await.unwrap();
  let role = |role| mailboxes.iter().find(|m| m.role == Some(role)).map(|m| m.name.clone());
  assert_eq!(role(MailboxRole::Inbox).as_deref(), Some("INBOX"));
  assert_eq!(role(MailboxRole::Archive).as_deref(), Some("Archive"));

  let message = b"Message-ID: <live1@example.com>\r\nFrom: Jordan Park <jpark@example.com>\r\nTo: Riley Brooks <rbrooks@example.com>\r\nSubject: Live test\r\n\r\nHello Riley\r\n";
  let appended = session.append("INBOX", &[], message).await.unwrap();
  let uid = appended.uid.unwrap();

  let selected = session.select("INBOX", None).await.unwrap();
  assert_eq!(selected.exists, Some(1));
  let highestmodseq = selected.highestmodseq.unwrap();
  let metadata = session.fetch_metadata(&UidSet::single(uid), None).await.unwrap();
  assert!(String::from_utf8_lossy(&metadata[0].header_bytes).contains("Subject: Live test"));
  assert_eq!(metadata[0].structure.as_ref().unwrap().mime_type, "text/plain");
  assert_eq!(session.fetch_full(uid, 1 << 20).await.unwrap(), message);
  assert!(
    !session.fetch_flags(&UidSet::single(uid), None).await.unwrap().updates[0]
      .flags
      .seen
  );
  assert_eq!(
    session.find_by_message_id("<live1@example.com>").await.unwrap(),
    UidSet::single(uid)
  );

  session
    .store_flags(&UidSet::single(uid), &[Flag::Flagged], &[])
    .await
    .unwrap();
  let state = QresyncState {
    uidvalidity: selected.uidvalidity,
    highestmodseq,
    known_uids: Some(UidSet::single(uid)),
  };
  let resynced = session.select("INBOX", Some(&state)).await.unwrap();
  assert!(resynced.resynced);
  assert!(resynced.changed_flags.iter().any(|u| u.uid == uid && u.flags.flagged));

  let mut other = open(&address, &user).await;
  let idle = session.idle(Duration::from_secs(20), std::future::pending());
  let deliver = async {
    tokio::time::sleep(Duration::from_millis(300)).await;
    other
      .append("INBOX", &[], b"Subject: second\r\n\r\nx\r\n")
      .await
      .unwrap();
  };
  let (outcome, ()) = tokio::join!(idle, deliver);
  assert_eq!(outcome.unwrap(), IdleOutcome::Changed);
  other.logout().await.unwrap();

  let moved = session.move_messages(&UidSet::single(uid), "Archive").await.unwrap();
  assert_eq!(moved.uid_map.len(), 1);
  let vanished = session.select("INBOX", Some(&state)).await.unwrap();
  assert!(vanished.vanished.contains(uid));
  session.logout().await.unwrap();
}
