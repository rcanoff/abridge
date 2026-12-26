//! The fake server's Gmail mode: `X-GM-EXT-1`, labels as mailboxes over one All Mail, `X-GM-MSGID`/`X-GM-THRID`,
//! flags shared by every copy of a message, Gmail's MOVE semantics (to All Mail removes the source label; to Trash
//! or Spam leaves every label), and the Sent copy Gmail files itself after SMTP.

use std::sync::Arc;

use super::{FakeMailbox, FakeMessage, FakeServer, State};

pub(crate) const ALL_MAIL: &str = "[Gmail]/All Mail";
pub(crate) const SENT: &str = "[Gmail]/Sent Mail";
pub(crate) const DRAFTS: &str = "[Gmail]/Drafts";
pub(crate) const TRASH: &str = "[Gmail]/Trash";
pub(crate) const SPAM: &str = "[Gmail]/Spam";

fn mailbox(name: &str, attributes: &[&str], uidvalidity: u32) -> FakeMailbox {
  FakeMailbox {
    name: name.to_owned(),
    attributes: attributes.iter().map(|a| (*a).to_owned()).collect(),
    uidvalidity,
    uidnext: 1,
    highestmodseq: 1,
    messages: Vec::new(),
    expunged: Vec::new(),
  }
}

impl FakeServer {
  /// A Gmail-shaped server: INBOX, the `[Gmail]` container, All Mail, Drafts, Important, Sent Mail, Spam, Starred,
  /// and Trash, with `X-GM-EXT-1`, CONDSTORE, and QRESYNC.
  pub(crate) fn gmail() -> Arc<Self> {
    let server = Self::new(true);
    server.change(|state| {
      state.gmail = true;
      state.mailboxes = vec![
        mailbox("INBOX", &["\\HasNoChildren"], 100),
        mailbox("[Gmail]", &["\\HasChildren", "\\Noselect"], 1),
        mailbox(ALL_MAIL, &["\\All", "\\HasNoChildren"], 500),
        mailbox(DRAFTS, &["\\Drafts", "\\HasNoChildren"], 501),
        mailbox("[Gmail]/Important", &["\\HasNoChildren", "\\Important"], 502),
        mailbox(SENT, &["\\HasNoChildren", "\\Sent"], 503),
        mailbox(SPAM, &["\\HasNoChildren", "\\Junk"], 504),
        mailbox("[Gmail]/Starred", &["\\Flagged", "\\HasNoChildren"], 505),
        mailbox(TRASH, &["\\HasNoChildren", "\\Trash"], 506),
      ];
    });
    server
  }

  /// Adds a user label mailbox (`Work/Clients`).
  pub(crate) fn add_label_mailbox(&self, path: &str) {
    self.change(|state| {
      let uidvalidity = 600 + u32::try_from(state.mailboxes.len()).unwrap_or(0);
      state.mailboxes.push(mailbox(path, &["\\HasNoChildren"], uidvalidity));
    });
  }

  /// Adds one Gmail message with `labels` (mailbox paths such as `INBOX`, `Work/Clients`, [`SENT`]); it is also in
  /// All Mail unless a label is Spam or Trash. Its own conversation. Returns its `X-GM-MSGID`.
  pub(crate) fn gmail_add(&self, labels: &[&str], raw: &str, flags: &[&str]) -> u64 {
    self.gmail_add_in_thread(labels, raw, flags, None)
  }

  /// [`Self::gmail_add`] into the conversation `thread` (an `X-GM-THRID` returned earlier), or a new one.
  pub(crate) fn gmail_add_in_thread(&self, labels: &[&str], raw: &str, flags: &[&str], thread: Option<u64>) -> u64 {
    let raw = raw.replace("\r\n", "\n").replace('\n', "\r\n").into_bytes();
    let flags: Vec<String> = flags.iter().map(|f| (*f).to_owned()).collect();
    self.change(|state| {
      let gm_msgid = state.next_gm();
      let gm_thrid = thread.unwrap_or(gm_msgid);
      file_copies(state, labels, &raw, &flags, gm_msgid, gm_thrid);
      gm_msgid
    })
  }

  /// The `X-GM-THRID` of a message.
  pub(crate) fn gmail_thread_of(&self, gm_msgid: u64) -> Option<u64> {
    let state = self.state();
    state
      .mailboxes
      .iter()
      .flat_map(|mailbox| &mailbox.messages)
      .find(|message| message.gm_msgid == gm_msgid)
      .map(|message| message.gm_thrid)
  }

  /// Mailboxes holding a copy of the Gmail message.
  pub(crate) fn gmail_labels_of(&self, gm_msgid: u64) -> Vec<String> {
    let state = self.state();
    state
      .mailboxes
      .iter()
      .filter(|mailbox| mailbox.messages.iter().any(|m| m.gm_msgid == gm_msgid))
      .map(|mailbox| mailbox.name.clone())
      .collect()
  }
}

impl State {
  pub(crate) fn next_gm(&mut self) -> u64 {
    self.next_gm += 1;
    self.next_gm
  }
}

/// Puts a copy of one Gmail message in each of `labels` and in All Mail (unless Spam or Trash is among them).
pub(super) fn file_copies(
  state: &mut State,
  labels: &[&str],
  raw: &[u8],
  flags: &[String],
  gm_msgid: u64,
  gm_thrid: u64,
) {
  let outside = labels.iter().any(|label| *label == SPAM || *label == TRASH);
  let mut targets: Vec<&str> = labels.to_vec();
  if !outside && !targets.contains(&ALL_MAIL) {
    targets.push(ALL_MAIL);
  }
  for target in targets {
    let modseq = state.next_modseq();
    if let Some(mailbox) = state.mailbox_mut(target) {
      let uid = mailbox.uidnext;
      mailbox.uidnext += 1;
      mailbox.highestmodseq = modseq;
      mailbox.messages.push(FakeMessage {
        uid,
        flags: flags.to_vec(),
        modseq,
        raw: raw.to_vec(),
        structure: None,
        parts: Vec::new(),
        gm_msgid,
        gm_thrid,
      });
    }
  }
}

/// Gives every copy of `gm_msgid` the flags `flags` (Gmail keeps one flag set per message).
pub(super) fn share_flags(state: &mut State, gm_msgid: u64, flags: &[String]) {
  let modseq = state.next_modseq();
  for mailbox in &mut state.mailboxes {
    let mut touched = false;
    for message in mailbox.messages.iter_mut().filter(|m| m.gm_msgid == gm_msgid) {
      message.flags = flags.to_vec();
      message.modseq = modseq;
      touched = true;
    }
    if touched {
      mailbox.highestmodseq = modseq;
    }
  }
}

fn remove_copy(state: &mut State, mailbox_name: &str, gm_msgid: u64, modseq: u64) {
  if let Some(mailbox) = state.mailbox_mut(mailbox_name) {
    let gone: Vec<u32> = mailbox
      .messages
      .iter()
      .filter(|m| m.gm_msgid == gm_msgid)
      .map(|m| m.uid)
      .collect();
    if gone.is_empty() {
      return;
    }
    mailbox.messages.retain(|m| m.gm_msgid != gm_msgid);
    mailbox.expunged.extend(gone.iter().map(|uid| (*uid, modseq)));
    mailbox.highestmodseq = modseq;
  }
}

/// Gmail's `UID MOVE` of the messages `moving` (taken from `source`) to `destination`. Returns the destination's
/// UIDVALIDITY and `(source uid, destination uid)` pairs, or `None` for an unknown destination.
pub(super) fn gmail_move(
  state: &mut State,
  source: &str,
  destination: &str,
  moving: Vec<FakeMessage>,
) -> Option<(u32, Vec<(u32, u32)>)> {
  state.mailbox_mut(destination)?;
  let modseq = state.next_modseq();
  let leaves_all_labels = destination == TRASH || destination == SPAM;
  let mut pairs = Vec::new();
  for message in moving {
    if leaves_all_labels {
      let names: Vec<String> = state.mailboxes.iter().map(|m| m.name.clone()).collect();
      for name in names.iter().filter(|name| name.as_str() != source) {
        remove_copy(state, name, message.gm_msgid, modseq);
      }
    }
    let to = state.mailbox_mut(destination)?;
    // Already labelled there (All Mail always is): the source label is all that goes.
    if let Some(existing) = to.messages.iter().find(|m| m.gm_msgid == message.gm_msgid) {
      pairs.push((message.uid, existing.uid));
      continue;
    }
    let uid = to.uidnext;
    to.uidnext += 1;
    to.highestmodseq = modseq;
    pairs.push((message.uid, uid));
    to.messages.push(FakeMessage { uid, modseq, ..message });
  }
  let validity = state.mailbox_mut(destination)?.uidvalidity;
  Some((validity, pairs))
}

/// The Sent copy Gmail files after SMTP accepted a message.
pub(super) fn file_sent_copy(state: &mut State, raw: &[u8]) {
  // A reused draft Message-ID need not produce a separate Sent copy.
  let id = |bytes: &[u8]| {
    abridge_mail_content::parse_headers(bytes, &Default::default())
      .unwrap()
      .0
      .message_id
  };
  if let Some(sent_id) = id(raw)
    && let Some(drafts) = state.mailbox_mut(DRAFTS)
    && drafts
      .messages
      .iter()
      .any(|draft| id(&draft.raw).as_ref() == Some(&sent_id))
  {
    return;
  }
  let gm_msgid = state.next_gm();
  file_copies(state, &[SENT], raw, &["\\Seen".to_owned()], gm_msgid, gm_msgid);
}
