//! A stateful in-process IMAP server (and a recording SMTP stand-in) for the sync engine and on-demand paths. It
//! speaks the subset of IMAP4rev1 + CONDSTORE/QRESYNC/UIDPLUS/MOVE/IDLE/LITERAL+ the session sends, over a duplex
//! stream, so tests need no TLS or network.
// Under the `test-sync` feature only integration tests drive the fake, through `test_hook`; the unit tests use the rest.
#![cfg_attr(
  not(test),
  allow(dead_code, reason = "some controls are used only by the unit tests")
)]

pub(crate) mod gmail;
mod mutate;
mod render;
mod session;

use std::sync::{Arc, Mutex, MutexGuard};

use abridge_mail_net::{ImapSession, MailNetError, SendReceipt};
use tokio::sync::Notify;

use crate::mail::account::AccountSettings;
use crate::mail::transport::{BoxFuture, MailStream, MailTransport, Session};

pub(crate) const PASSWORD: &str = "app-pass-7Qx9";

#[derive(Debug, Clone)]
pub(crate) struct FakeMessage {
  pub(crate) uid: u32,
  pub(crate) flags: Vec<String>,
  pub(crate) modseq: u64,
  pub(crate) raw: Vec<u8>,
  /// BODYSTRUCTURE text; a single text/plain part when absent.
  pub(crate) structure: Option<String>,
  /// Raw (still encoded) bytes by part path; part `1` defaults to the body of `raw`.
  pub(crate) parts: Vec<(String, Vec<u8>)>,
  /// `X-GM-MSGID` and `X-GM-THRID` in Gmail mode (0 otherwise).
  pub(crate) gm_msgid: u64,
  pub(crate) gm_thrid: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct FakeMailbox {
  pub(crate) name: String,
  pub(crate) attributes: Vec<String>,
  pub(crate) uidvalidity: u32,
  pub(crate) uidnext: u32,
  pub(crate) highestmodseq: u64,
  pub(crate) messages: Vec<FakeMessage>,
  /// `(uid, modseq)` of expunged messages, for `VANISHED (EARLIER)`.
  pub(crate) expunged: Vec<(u32, u64)>,
}

#[derive(Debug, Clone)]
pub(crate) struct SentMail {
  pub(crate) from: String,
  pub(crate) recipients: Vec<String>,
  pub(crate) bytes: Vec<u8>,
}

#[derive(Debug)]
pub(crate) enum WriteFailure {
  Reject,
  Stop(tokio::sync::watch::Sender<bool>),
}

#[derive(Debug)]
pub(crate) struct State {
  pub(crate) password: String,
  pub(crate) qresync: bool,
  pub(crate) mailboxes: Vec<FakeMailbox>,
  pub(crate) modseq: u64,
  pub(crate) logins: usize,
  pub(crate) login_attempts: usize,
  /// Answer `LIST` with `NO`, so every sync pass fails.
  pub(crate) fail_list: bool,
  /// Interrupt the nth UID STORE or UID MOVE, once.
  pub(crate) fail_write: Option<(usize, WriteFailure)>,
  /// Every command line received after login, for asserting what the client sent.
  pub(crate) commands: Vec<String>,
  pub(crate) sent: Vec<SentMail>,
  /// Next SMTP final reply, held by a test while the message is in flight.
  pub(crate) smtp_reply: Option<tokio::sync::oneshot::Receiver<Result<(), MailNetError>>>,
  /// Simulate accepted SMTP before the Sent copy becomes visible.
  pub(crate) delay_sent_copy: bool,
  /// Answer UID EXPUNGE with OK but keep the messages.
  pub(crate) ignore_expunge: bool,
  /// Store an appended message with one more line ending, as iCloud does.
  pub(crate) append_blank_line: bool,
  /// Bumped on every change tests make, so IDLE can report it.
  pub(crate) version: u64,
  /// Delay before every reply after login, standing in for a network round trip.
  pub(crate) command_delay: std::time::Duration,
  /// The next this many body fetches (`BODY.PEEK[]` or part sections) are answered `NO [LIMIT]`.
  pub(crate) throttle_body_fetches: usize,
  /// Answer every body fetch with a plain `NO` (not a limit).
  pub(crate) reject_body_fetch: bool,
  /// Logins beyond this many live connections are refused with `NO [UNAVAILABLE]`.
  pub(crate) max_connections: Option<usize>,
  /// Connections logged in now, and the most at once.
  pub(crate) live: usize,
  pub(crate) peak_live: usize,
  /// Advertise `LIST-STATUS` (iCloud does).
  pub(crate) list_status: bool,
  /// Gmail mode (`X-GM-EXT-1`; see [`gmail`]).
  pub(crate) gmail: bool,
  /// In Gmail mode, advertise `SPECIAL-USE` (Gmail does). Either way, as Gmail does, an extended `LIST ... RETURN
  /// (...)` leaves special-use attributes out unless `RETURN (SPECIAL-USE ...)` asks for them.
  pub(crate) special_use: bool,
  /// Last `X-GM-MSGID` handed out.
  pub(crate) next_gm: u64,
}

impl State {
  pub(crate) fn mailbox_mut(&mut self, name: &str) -> Option<&mut FakeMailbox> {
    self.mailboxes.iter_mut().find(|mailbox| mailbox.name == name)
  }

  pub(crate) fn next_modseq(&mut self) -> u64 {
    self.modseq += 1;
    self.modseq
  }
}

pub(crate) struct FakeServer {
  state: Mutex<State>,
  changed: Notify,
}

impl FakeServer {
  /// A server with INBOX, Sent, Archive, and Trash; `qresync` decides whether CONDSTORE/QRESYNC are offered.
  pub(crate) fn new(qresync: bool) -> Arc<Self> {
    let mailbox = |name: &str, attributes: &[&str], uidvalidity: u32| FakeMailbox {
      name: name.to_owned(),
      attributes: attributes.iter().map(|a| (*a).to_owned()).collect(),
      uidvalidity,
      uidnext: 1,
      highestmodseq: 1,
      messages: Vec::new(),
      expunged: Vec::new(),
    };
    Arc::new(Self {
      state: Mutex::new(State {
        password: PASSWORD.to_owned(),
        qresync,
        mailboxes: vec![
          mailbox("INBOX", &["\\HasNoChildren"], 100),
          mailbox("Sent", &["\\HasNoChildren", "\\Sent"], 200),
          mailbox("Archive", &["\\HasNoChildren", "\\Archive"], 300),
          mailbox("Trash", &["\\HasNoChildren", "\\Trash"], 400),
        ],
        modseq: 10,
        logins: 0,
        login_attempts: 0,
        fail_list: false,
        fail_write: None,
        commands: Vec::new(),
        sent: Vec::new(),
        smtp_reply: None,
        delay_sent_copy: false,
        ignore_expunge: false,
        append_blank_line: false,
        version: 0,
        command_delay: std::time::Duration::ZERO,
        throttle_body_fetches: 0,
        reject_body_fetch: false,
        max_connections: None,
        live: 0,
        peak_live: 0,
        list_status: true,
        gmail: false,
        special_use: true,
        next_gm: 1_700_000_000_000_000_000,
      }),
      changed: Notify::new(),
    })
  }

  pub(crate) fn state(&self) -> MutexGuard<'_, State> {
    self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
  }

  /// Applies a change and wakes IDLE sessions.
  pub(crate) fn change<T>(&self, change: impl FnOnce(&mut State) -> T) -> T {
    let result = {
      let mut state = self.state();
      let result = change(&mut state);
      state.version += 1;
      result
    };
    self.changed.notify_waiters();
    result
  }

  /// Adds a message to `mailbox`; returns its UID.
  pub(crate) fn add(&self, mailbox: &str, raw: &str, flags: &[&str]) -> u32 {
    self.add_with(mailbox, raw, flags, None, Vec::new())
  }

  pub(crate) fn add_with(
    &self,
    mailbox: &str,
    raw: &str,
    flags: &[&str],
    structure: Option<&str>,
    parts: Vec<(&str, &str)>,
  ) -> u32 {
    let raw = raw.replace("\r\n", "\n").replace('\n', "\r\n").into_bytes();
    self.change(|state| {
      let modseq = state.next_modseq();
      let Some(target) = state.mailbox_mut(mailbox) else {
        return 0;
      };
      let uid = target.uidnext;
      target.uidnext += 1;
      target.highestmodseq = modseq;
      target.messages.push(FakeMessage {
        uid,
        flags: flags.iter().map(|f| (*f).to_owned()).collect(),
        modseq,
        raw,
        structure: structure.map(str::to_owned),
        parts: parts
          .into_iter()
          .map(|(path, bytes)| (path.to_owned(), bytes.replace('\n', "\r\n").into_bytes()))
          .collect(),
        gm_msgid: 0,
        gm_thrid: 0,
      });
      uid
    })
  }

  pub(crate) fn login_attempts(&self) -> usize {
    self.state().login_attempts
  }

  pub(crate) fn connections_logged_in(&self) -> usize {
    self.state().logins
  }

  pub(crate) fn commands_matching(&self, needle: &str) -> usize {
    self
      .state()
      .commands
      .iter()
      .filter(|line| line.contains(needle))
      .count()
  }

  pub(crate) fn flags_of(&self, mailbox: &str, uid: u32) -> Option<Vec<String>> {
    let state = self.state();
    let mailbox = state.mailboxes.iter().find(|m| m.name == mailbox)?;
    mailbox.messages.iter().find(|m| m.uid == uid).map(|m| m.flags.clone())
  }

  pub(crate) fn uids(&self, mailbox: &str) -> Vec<u32> {
    let state = self.state();
    state
      .mailboxes
      .iter()
      .find(|m| m.name == mailbox)
      .map(|m| m.messages.iter().map(|message| message.uid).collect())
      .unwrap_or_default()
  }

  /// Expunges `uid` from `mailbox`.
  pub(crate) fn expunge(&self, mailbox: &str, uid: u32) {
    self.change(|state| {
      let modseq = state.next_modseq();
      if let Some(mailbox) = state.mailbox_mut(mailbox) {
        mailbox.messages.retain(|message| message.uid != uid);
        mailbox.expunged.push((uid, modseq));
        mailbox.highestmodseq = modseq;
      }
    });
  }

  /// Replaces the flags of `uid` (as another client would).
  pub(crate) fn set_flags(&self, mailbox: &str, uid: u32, flags: &[&str]) {
    let flags: Vec<String> = flags.iter().map(|f| (*f).to_owned()).collect();
    self.change(|state| {
      let modseq = state.next_modseq();
      let mut shared = None;
      if let Some(mailbox) = state.mailbox_mut(mailbox) {
        mailbox.highestmodseq = modseq;
        for message in mailbox.messages.iter_mut().filter(|message| message.uid == uid) {
          message.flags.clone_from(&flags);
          message.modseq = modseq;
          shared = Some(message.gm_msgid);
        }
      }
      if state.gmail
        && let Some(gm_msgid) = shared
      {
        gmail::share_flags(state, gm_msgid, &flags);
      }
    });
  }

  /// Gives `mailbox` a new UIDVALIDITY and renumbers its messages from `first_uid`.
  pub(crate) fn reset_uidvalidity(&self, mailbox: &str, uidvalidity: u32, first_uid: u32) {
    self.change(|state| {
      let modseq = state.next_modseq();
      if let Some(mailbox) = state.mailbox_mut(mailbox) {
        mailbox.uidvalidity = uidvalidity;
        mailbox.expunged.clear();
        let mut next = first_uid;
        for message in &mut mailbox.messages {
          message.uid = next;
          message.modseq = modseq;
          next += 1;
        }
        mailbox.uidnext = next;
        mailbox.highestmodseq = modseq;
      }
    });
  }

  pub(crate) fn notified(&self) -> tokio::sync::futures::Notified<'_> {
    self.changed.notified()
  }
}

/// Connects sessions to a [`FakeServer`] and records submitted mail.
pub(crate) struct FakeTransport {
  pub(crate) server: Arc<FakeServer>,
}

impl MailTransport for FakeTransport {
  fn connect<'a>(&'a self, account: &'a AccountSettings) -> BoxFuture<'a, Result<Session, MailNetError>> {
    Box::pin(async move {
      let (client, server_side) = tokio::io::duplex(1 << 20);
      tokio::spawn(session::serve(self.server.clone(), server_side));
      ImapSession::establish(
        Box::new(client) as Box<dyn MailStream>,
        &account.credentials,
        account.timeouts,
      )
      .await
    })
  }

  fn send<'a>(
    &'a self,
    _account: &'a AccountSettings,
    envelope_from: &'a str,
    recipients: &'a [String],
    message: &'a [u8],
  ) -> BoxFuture<'a, Result<SendReceipt, MailNetError>> {
    Box::pin(async move {
      let reply = self.server.change(|state| {
        state.sent.push(SentMail {
          from: envelope_from.to_owned(),
          recipients: recipients.to_vec(),
          bytes: message.to_vec(),
        });
        if state.gmail && !state.delay_sent_copy {
          gmail::file_sent_copy(state, message);
        }
        state.smtp_reply.take()
      });
      if let Some(reply) = reply {
        tokio::time::timeout(std::time::Duration::from_secs(10), reply)
          .await
          .expect("SMTP fixture never released")
          .expect("SMTP fixture dropped its reply")?;
      }
      Ok(SendReceipt {
        accepted: recipients.to_vec(),
        response: "250 2.0.0 Ok: queued as 4F2A1".to_owned(),
      })
    })
  }
}
