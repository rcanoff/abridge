//! The fake server's commands that change mailboxes: STORE, MOVE, EXPUNGE, APPEND.

use tokio::io::AsyncReadExt;

use super::FakeMessage;
use super::gmail;
use super::render::{flags_text, in_set, quoted, set_text};
use super::session::Conn;

impl Conn {
  pub(super) fn store(&self, tag: &str, command: &str, condstore: bool) -> Vec<u8> {
    let mut parts = command.splitn(5, ' ');
    let set = parts.nth(2).unwrap_or_default().to_owned();
    let mode = parts.next().unwrap_or_default().to_ascii_uppercase();
    let list = parts.next().unwrap_or_default();
    let flags: Vec<String> = list
      .trim_matches(['(', ')'])
      .split_whitespace()
      .map(str::to_owned)
      .collect();
    let silent = mode.contains("SILENT");
    let adding = mode.starts_with('+');
    let name = self.selected.clone().unwrap_or_default();
    let lines = self.server.change(|state| {
      let modseq = state.next_modseq();
      let mut lines = String::new();
      let mut shared: Vec<(u64, Vec<String>)> = Vec::new();
      if let Some(mailbox) = state.mailbox_mut(&name) {
        mailbox.highestmodseq = modseq;
        for (index, message) in mailbox.messages.iter_mut().enumerate() {
          if !in_set(&set, message.uid) {
            continue;
          }
          for flag in &flags {
            message.flags.retain(|f| !f.eq_ignore_ascii_case(flag));
            if adding {
              message.flags.push(flag.clone());
            }
          }
          message.modseq = modseq;
          shared.push((message.gm_msgid, message.flags.clone()));
          if !silent {
            let modseq = if condstore {
              format!(" MODSEQ ({modseq})")
            } else {
              String::new()
            };
            lines.push_str(&format!(
              "* {} FETCH (UID {} FLAGS ({}){modseq})\r\n",
              index + 1,
              message.uid,
              flags_text(&message.flags)
            ));
          }
        }
      }
      // Gmail keeps one flag set per message across labels (\Deleted stays per label).
      let deleting = flags.iter().any(|f| f.eq_ignore_ascii_case("\\Deleted"));
      if state.gmail && !deleting {
        for (gm_msgid, flags) in shared {
          gmail::share_flags(state, gm_msgid, &flags);
        }
      }
      lines
    });
    format!("{lines}{tag} OK Store completed\r\n").into_bytes()
  }

  pub(super) fn move_messages(&self, tag: &str, command: &str) -> Vec<u8> {
    let set = command.split(' ').nth(2).unwrap_or_default().to_owned();
    let destination = quoted(command).into_iter().next().unwrap_or_default();
    let source = self.selected.clone().unwrap_or_default();
    let result = self.server.change(|state| {
      state.mailbox_mut(&destination)?;
      let modseq = state.next_modseq();
      let moving: Vec<FakeMessage> = {
        let from = state.mailbox_mut(&source)?;
        let (moving, keep): (Vec<_>, Vec<_>) = from.messages.drain(..).partition(|m| in_set(&set, m.uid));
        from.messages = keep;
        from.expunged.extend(moving.iter().map(|m| (m.uid, modseq)));
        from.highestmodseq = modseq;
        moving
      };
      if state.gmail {
        return gmail::gmail_move(state, &source, &destination, moving);
      }
      let to = state.mailbox_mut(&destination)?;
      let mut pairs = Vec::new();
      for mut message in moving {
        pairs.push((message.uid, to.uidnext));
        message.uid = to.uidnext;
        message.modseq = modseq;
        to.uidnext += 1;
        to.messages.push(message);
      }
      to.highestmodseq = modseq;
      Some((to.uidvalidity, pairs))
    });
    match result {
      Some((validity, pairs)) if !pairs.is_empty() => {
        let sources: Vec<u32> = pairs.iter().map(|(s, _)| *s).collect();
        let destinations: Vec<u32> = pairs.iter().map(|(_, d)| *d).collect();
        format!(
          "{tag} OK [COPYUID {validity} {} {}] Move completed\r\n",
          set_text(&sources),
          set_text(&destinations)
        )
        .into_bytes()
      }
      Some(_) => format!("{tag} OK Nothing moved\r\n").into_bytes(),
      None => format!("{tag} NO [TRYCREATE] No such mailbox\r\n").into_bytes(),
    }
  }

  pub(super) fn expunge(&self, tag: &str, command: &str) -> Vec<u8> {
    let set = command.split(' ').nth(2).unwrap_or_default().to_owned();
    let name = self.selected.clone().unwrap_or_default();
    self.server.change(|state| {
      if state.ignore_expunge {
        return;
      }
      let modseq = state.next_modseq();
      let mut purged = Vec::new();
      if let Some(mailbox) = state.mailbox_mut(&name) {
        let deleted =
          |m: &FakeMessage| in_set(&set, m.uid) && m.flags.iter().any(|f| f.eq_ignore_ascii_case("\\Deleted"));
        purged = mailbox
          .messages
          .iter()
          .filter(|m| deleted(m))
          .map(|m| m.gm_msgid)
          .collect();
        let gone: Vec<u32> = mailbox.messages.iter().filter(|m| deleted(m)).map(|m| m.uid).collect();
        mailbox.messages.retain(|m| !deleted(m));
        mailbox.expunged.extend(gone.iter().map(|uid| (*uid, modseq)));
        mailbox.highestmodseq = modseq;
      }
      // Gmail: expunging from Drafts, Trash, or Spam deletes the message for good, from All Mail too.
      if state.gmail && [gmail::DRAFTS, gmail::TRASH, gmail::SPAM].contains(&name.as_str()) {
        for mailbox in &mut state.mailboxes {
          let gone: Vec<u32> = mailbox
            .messages
            .iter()
            .filter(|m| purged.contains(&m.gm_msgid))
            .map(|m| m.uid)
            .collect();
          if !gone.is_empty() {
            mailbox.messages.retain(|m| !purged.contains(&m.gm_msgid));
            mailbox.expunged.extend(gone.iter().map(|uid| (*uid, modseq)));
            mailbox.highestmodseq = modseq;
          }
        }
      }
    });
    format!("{tag} OK Expunge completed\r\n").into_bytes()
  }

  pub(super) async fn append(&mut self, tag: &str, command: &str) -> Option<Vec<u8>> {
    let name = quoted(command).into_iter().next().unwrap_or_default();
    let length = command
      .rsplit('{')
      .next()
      .and_then(|tail| tail.trim_end_matches(['}', '+']).parse::<usize>().ok())?;
    let flags: Vec<String> = command
      .split_once('(')
      .and_then(|(_, rest)| rest.split_once(')'))
      .map(|(list, _)| list.split_whitespace().map(str::to_owned).collect())
      .unwrap_or_default();
    let mut raw = vec![0u8; length];
    self.reader.read_exact(&mut raw).await.ok()?;
    self.read_line().await?;
    let appended = self.server.change(|state| {
      if state.append_blank_line {
        raw.extend_from_slice(b"\r\n");
      }
      if state.gmail {
        let (validity, uid) = {
          let mailbox = state.mailbox_mut(&name)?;
          (mailbox.uidvalidity, mailbox.uidnext)
        };
        let gm_msgid = state.next_gm();
        gmail::file_copies(state, &[name.as_str()], &raw, &flags, gm_msgid, gm_msgid);
        return Some((validity, uid));
      }
      let modseq = state.next_modseq();
      let mailbox = state.mailbox_mut(&name)?;
      let uid = mailbox.uidnext;
      mailbox.uidnext += 1;
      mailbox.highestmodseq = modseq;
      mailbox.messages.push(FakeMessage {
        uid,
        flags,
        modseq,
        raw,
        structure: None,
        parts: Vec::new(),
        gm_msgid: 0,
        gm_thrid: 0,
      });
      Some((mailbox.uidvalidity, uid))
    });
    Some(match appended {
      Some((validity, uid)) => format!("{tag} OK [APPENDUID {validity} {uid}] Append completed\r\n").into_bytes(),
      None => format!("{tag} NO [TRYCREATE] No such mailbox\r\n").into_bytes(),
    })
  }
}
