//! One fake IMAP connection: greeting, login, the command loop, and the read-only commands.

use std::sync::Arc;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf};

use super::FakeServer;
use super::render::{
  fetch_response, flags_text, in_set, labels_response, number_after, quoted, select_lines, set_text,
};

pub(super) struct Conn {
  pub(super) server: Arc<FakeServer>,
  pub(super) reader: BufReader<ReadHalf<DuplexStream>>,
  pub(super) writer: WriteHalf<DuplexStream>,
  pub(super) selected: Option<String>,
  pub(super) qresync_enabled: bool,
  pub(super) seen_version: u64,
  pub(super) logged_in: bool,
}

fn capabilities(state: &super::State) -> String {
  let mut out = if state.qresync {
    "IMAP4rev1 LITERAL+ ENABLE CONDSTORE QRESYNC IDLE UIDPLUS MOVE".to_owned()
  } else {
    "IMAP4rev1 LITERAL+ IDLE UIDPLUS MOVE".to_owned()
  };
  if state.list_status {
    out.push_str(" LIST-STATUS");
  }
  if state.gmail {
    out.push_str(" X-GM-EXT-1");
    if state.special_use {
      out.push_str(" SPECIAL-USE");
    }
  }
  out
}

/// RFC 6154 special-use attributes, plus Gmail's `\Important`.
fn is_special_use(attribute: &str) -> bool {
  [
    "\\All",
    "\\Archive",
    "\\Drafts",
    "\\Flagged",
    "\\Junk",
    "\\Sent",
    "\\Trash",
    "\\Important",
  ]
  .iter()
  .any(|name| name.eq_ignore_ascii_case(attribute))
}

pub(super) async fn serve(server: Arc<FakeServer>, stream: DuplexStream) {
  let (read, writer) = tokio::io::split(stream);
  let (qresync, announced) = {
    let state = server.state();
    (state.qresync, capabilities(&state))
  };
  let mut conn = Conn {
    server,
    reader: BufReader::new(read),
    writer,
    selected: None,
    qresync_enabled: false,
    seen_version: 0,
    logged_in: false,
  };
  let greeting = format!("* OK [CAPABILITY {announced}] Fake IMAP ready\r\n");
  if conn.writer.write_all(greeting.as_bytes()).await.is_err() {
    return;
  }
  while let Some(line) = conn.read_line().await {
    let Some((tag, command)) = line.split_once(' ') else {
      break;
    };
    let (tag, command) = (tag.to_owned(), command.to_owned());
    let reply = conn.handle(&tag, &command, qresync).await;
    let delay = conn.server.state().command_delay;
    if !delay.is_zero() {
      tokio::time::sleep(delay).await;
    }
    match reply {
      Some(reply) => {
        if conn.writer.write_all(&reply).await.is_err() {
          break;
        }
      }
      None => break,
    }
  }
  if conn.logged_in {
    conn.server.state().live -= 1;
  }
}

impl Conn {
  pub(super) async fn read_line(&mut self) -> Option<String> {
    let mut line = String::new();
    match self.reader.read_line(&mut line).await {
      Ok(0) | Err(_) => None,
      Ok(_) => Some(line.trim_end_matches(['\r', '\n']).to_owned()),
    }
  }

  fn condstore(&self, qresync: bool) -> bool {
    qresync
  }

  /// Handles one command; `None` closes the connection.
  async fn handle(&mut self, tag: &str, command: &str, qresync: bool) -> Option<Vec<u8>> {
    let upper = command.to_ascii_uppercase();
    if upper.starts_with("LOGIN") {
      self.server.state().login_attempts += 1;
      let args = quoted(command);
      let ok = args
        .get(1)
        .is_some_and(|password| *password == self.server.state().password);
      if !ok {
        return Some(format!("{tag} NO [AUTHENTICATIONFAILED] Invalid credentials\r\n").into_bytes());
      }
      let refused = {
        let state = self.server.state();
        state.max_connections.is_some_and(|max| state.live >= max)
      };
      if refused {
        return Some(format!("{tag} NO [UNAVAILABLE] Maximum number of connections exceeded\r\n").into_bytes());
      }
      self.server.change(|state| {
        state.logins += 1;
        state.live += 1;
        state.peak_live = state.peak_live.max(state.live);
      });
      self.logged_in = true;
      let announced = capabilities(&self.server.state());
      return Some(format!("{tag} OK [CAPABILITY {announced}] Logged in\r\n").into_bytes());
    }
    if upper.starts_with("UID FETCH") && !super::render::peek_sections(command).is_empty() {
      let mut state = self.server.state();
      if state.reject_body_fetch {
        state.commands.push(command.to_owned());
        return Some(format!("{tag} NO Body fetch refused\r\n").into_bytes());
      }
      if state.throttle_body_fetches > 0 {
        state.throttle_body_fetches -= 1;
        state.commands.push(command.to_owned());
        return Some(format!("{tag} NO [LIMIT] Too many requests, slow down\r\n").into_bytes());
      }
    }
    self.server.state().commands.push(command.to_owned());
    if upper.starts_with("UID STORE ") || upper.starts_with("UID MOVE ") {
      let failure = {
        let mut state = self.server.state();
        if let Some((remaining, _)) = &mut state.fail_write {
          *remaining -= 1;
        }
        state
          .fail_write
          .take_if(|(remaining, _)| *remaining == 0)
          .map(|(_, failure)| failure)
      };
      match failure {
        Some(super::WriteFailure::Reject) => return Some(format!("{tag} NO Write refused\r\n").into_bytes()),
        Some(super::WriteFailure::Stop(cancel)) => {
          cancel.send_replace(true);
          // Withhold the in-flight response until the cancelled session closes.
          let _ = self.read_line().await;
          return None;
        }
        None => {}
      }
    }
    self.seen_version = self.server.state().version;
    let condstore = self.condstore(qresync);
    let reply = if upper.starts_with("ENABLE") {
      self.qresync_enabled = qresync && upper.contains("QRESYNC");
      if self.qresync_enabled {
        format!("* ENABLED QRESYNC\r\n{tag} OK Enabled\r\n").into_bytes()
      } else {
        format!("{tag} OK Nothing enabled\r\n").into_bytes()
      }
    } else if upper.starts_with("LIST") && self.server.state().fail_list {
      format!("{tag} NO List is unavailable\r\n").into_bytes()
    } else if upper.starts_with("LIST") {
      let with_status = upper.contains("RETURN (") && upper.contains("STATUS (");
      // Gmail: an extended LIST returns special-use attributes only with RETURN (SPECIAL-USE).
      let strip = self.server.state().gmail && upper.contains("RETURN (") && !upper.contains("SPECIAL-USE");
      let state = self.server.state();
      let mut out = String::new();
      for mailbox in &state.mailboxes {
        let attributes: Vec<&str> = mailbox
          .attributes
          .iter()
          .map(String::as_str)
          .filter(|attribute| !(strip && is_special_use(attribute)))
          .collect();
        out.push_str(&format!(
          "* LIST ({}) \"/\" \"{}\"\r\n",
          attributes.join(" "),
          mailbox.name
        ));
        if with_status {
          out.push_str(&super::render::status_line(mailbox, condstore));
        }
      }
      out.push_str(&format!("{tag} OK List completed\r\n"));
      out.into_bytes()
    } else if upper.starts_with("STATUS") {
      let name = quoted(command).into_iter().next().unwrap_or_default();
      let state = self.server.state();
      match state.mailboxes.iter().find(|m| m.name == name) {
        Some(mailbox) => format!(
          "{}{tag} OK Status completed\r\n",
          super::render::status_line(mailbox, condstore)
        )
        .into_bytes(),
        None => format!("{tag} NO [NONEXISTENT] No such mailbox\r\n").into_bytes(),
      }
    } else if upper.starts_with("CREATE") {
      let name = quoted(command).into_iter().next().unwrap_or_default();
      self.server.change(|state| {
        if state.mailbox_mut(&name).is_none() {
          let mut mailbox = state.mailboxes[0].clone();
          mailbox.name.clone_from(&name);
          mailbox.attributes = vec!["\\HasNoChildren".to_owned()];
          mailbox.uidvalidity = 900 + state.mailboxes.len() as u32;
          mailbox.uidnext = 1;
          mailbox.messages.clear();
          mailbox.expunged.clear();
          state.mailboxes.push(mailbox);
        }
      });
      format!("{tag} OK Create completed\r\n").into_bytes()
    } else if upper.starts_with("SELECT") {
      self.select(tag, command, condstore)
    } else if upper.starts_with("UID SEARCH") {
      self.search(tag, command)
    } else if upper.starts_with("UID FETCH") {
      self.fetch(tag, command, condstore)
    } else if upper.starts_with("UID STORE") {
      self.store(tag, command, condstore)
    } else if upper.starts_with("UID MOVE") {
      self.move_messages(tag, command)
    } else if upper.starts_with("UID EXPUNGE") {
      self.expunge(tag, command)
    } else if upper.starts_with("APPEND") {
      return self.append(tag, command).await;
    } else if upper == "IDLE" {
      return self.idle(tag).await;
    } else if upper == "NOOP" {
      format!("{tag} OK NOOP completed\r\n").into_bytes()
    } else if upper == "LOGOUT" {
      let _ = self
        .writer
        .write_all(format!("* BYE Logging out\r\n{tag} OK Logout completed\r\n").as_bytes())
        .await;
      return None;
    } else {
      format!("{tag} BAD Unknown command\r\n").into_bytes()
    };
    Some(reply)
  }

  fn select(&mut self, tag: &str, command: &str, condstore: bool) -> Vec<u8> {
    let name = quoted(command).into_iter().next().unwrap_or_default();
    let state = self.server.state();
    let Some(mailbox) = state.mailboxes.iter().find(|m| m.name == name) else {
      return format!("{tag} NO [NONEXISTENT] No such mailbox\r\n").into_bytes();
    };
    let mut out = select_lines(mailbox, condstore);
    let upper = command.to_ascii_uppercase();
    if self.qresync_enabled && upper.contains("QRESYNC (") {
      let after = &command[upper.find("QRESYNC (").map_or(0, |i| i + 9)..];
      let mut numbers = after.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty());
      let validity: u32 = numbers.next().and_then(|n| n.parse().ok()).unwrap_or(0);
      let since: u64 = numbers.next().and_then(|n| n.parse().ok()).unwrap_or(0);
      if validity == mailbox.uidvalidity {
        let vanished: Vec<u32> = mailbox
          .expunged
          .iter()
          .filter(|(_, m)| *m > since)
          .map(|(u, _)| *u)
          .collect();
        if !vanished.is_empty() {
          out.push_str(&format!("* VANISHED (EARLIER) {}\r\n", set_text(&vanished)));
        }
        for (index, message) in mailbox.messages.iter().enumerate() {
          if message.modseq > since {
            out.push_str(&format!(
              "* {} FETCH (UID {} FLAGS ({}) MODSEQ ({}))\r\n",
              index + 1,
              message.uid,
              flags_text(&message.flags),
              message.modseq
            ));
          }
        }
      }
    }
    out.push_str(&format!("{tag} OK [READ-WRITE] Select completed\r\n"));
    drop(state);
    self.selected = Some(name);
    out.into_bytes()
  }

  fn with_selected<T>(&self, read: impl FnOnce(&super::FakeMailbox) -> T) -> Option<T> {
    let state = self.server.state();
    let name = self.selected.as_deref()?;
    state.mailboxes.iter().find(|m| m.name == name).map(read)
  }

  fn search(&self, tag: &str, command: &str) -> Vec<u8> {
    let wanted = quoted(command).into_iter().next();
    let uid_set = command.strip_prefix("UID SEARCH UID ");
    let gm_msgid = command
      .to_ascii_uppercase()
      .contains("X-GM-MSGID")
      .then(|| number_after(command, "X-GM-MSGID"))
      .flatten();
    let uids = self
      .with_selected(|mailbox| {
        mailbox
          .messages
          .iter()
          .filter(|message| uid_set.is_none_or(|set| in_set(set, message.uid)))
          .filter(|message| match (&wanted, gm_msgid) {
            (_, Some(id)) => message.gm_msgid == id,
            (Some(id), None) => String::from_utf8_lossy(&message.raw).contains(id.as_str()),
            (None, None) => true,
          })
          .map(|message| message.uid.to_string())
          .collect::<Vec<_>>()
      })
      .unwrap_or_default();
    let line = if uids.is_empty() {
      "* SEARCH".to_owned()
    } else {
      format!("* SEARCH {}", uids.join(" "))
    };
    format!("{line}\r\n{tag} OK Search completed\r\n").into_bytes()
  }

  /// Gmail's `UID FETCH <set> (UID X-GM-LABELS)`; `None` when the server is not in Gmail mode.
  fn fetch_labels(&self, tag: &str, set: &str) -> Option<Vec<u8>> {
    let state = self.server.state();
    if !state.gmail {
      return None;
    }
    let selected = self.selected.as_deref();
    let mut out = String::new();
    if let Some(mailbox) = state.mailboxes.iter().find(|m| Some(m.name.as_str()) == selected) {
      for (index, message) in mailbox.messages.iter().enumerate() {
        if in_set(set, message.uid) {
          let labels = state
            .mailboxes
            .iter()
            .filter(|m| m.name != super::gmail::ALL_MAIL)
            .filter(|m| m.messages.iter().any(|copy| copy.gm_msgid == message.gm_msgid))
            .map(|m| m.name.as_str());
          out.push_str(&labels_response(index + 1, message.uid, labels));
        }
      }
    }
    out.push_str(&format!("{tag} OK Fetch completed\r\n"));
    Some(out.into_bytes())
  }

  fn fetch(&self, tag: &str, command: &str, condstore: bool) -> Vec<u8> {
    let mut parts = command.splitn(4, ' ');
    let set = parts.nth(2).unwrap_or_default().to_owned();
    let items = parts.next().unwrap_or_default().to_owned();
    if items.eq_ignore_ascii_case("(UID X-GM-LABELS)")
      && let Some(reply) = self.fetch_labels(tag, &set)
    {
      return reply;
    }
    let since = number_after(&items, "CHANGEDSINCE");
    let vanished_wanted = self.qresync_enabled && items.to_ascii_uppercase().contains(" VANISHED)");
    let mut out = Vec::new();
    self.with_selected(|mailbox| {
      if vanished_wanted && let Some(since) = since {
        let gone: Vec<u32> = mailbox
          .expunged
          .iter()
          .filter(|(uid, modseq)| *modseq > since && in_set(&set, *uid))
          .map(|(uid, _)| *uid)
          .collect();
        if !gone.is_empty() {
          out.extend_from_slice(format!("* VANISHED (EARLIER) {}\r\n", set_text(&gone)).as_bytes());
        }
      }
      for (index, message) in mailbox.messages.iter().enumerate() {
        if in_set(&set, message.uid) && since.is_none_or(|since| message.modseq > since) {
          out.extend(fetch_response(index + 1, message, &items, condstore));
        }
      }
    });
    out.extend_from_slice(format!("{tag} OK Fetch completed\r\n").as_bytes());
    out
  }

  async fn idle(&mut self, tag: &str) -> Option<Vec<u8>> {
    self.writer.write_all(b"+ idling\r\n").await.ok()?;
    let server = self.server.clone();
    let mut line = String::new();
    loop {
      let notified = server.notified();
      tokio::pin!(notified);
      notified.as_mut().enable();
      let current = server.state().version;
      if current > self.seen_version {
        self.seen_version = current;
        let exists = self.with_selected(|mailbox| mailbox.messages.len()).unwrap_or(0);
        self
          .writer
          .write_all(format!("* {exists} EXISTS\r\n").as_bytes())
          .await
          .ok()?;
      }
      tokio::select! {
        read = self.reader.read_line(&mut line) => {
          match read {
            Ok(0) | Err(_) => return None,
            Ok(_) if line.trim().eq_ignore_ascii_case("DONE") => {
              return Some(format!("{tag} OK Idle completed\r\n").into_bytes());
            }
            Ok(_) => return Some(format!("{tag} BAD Expected DONE\r\n").into_bytes()),
          }
        }
        () = notified => {}
      }
    }
  }
}
