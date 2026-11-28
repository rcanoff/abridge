//! Multi-message fetches: one `UID FETCH <set> (UID BODY.PEEK[...]<0.n> ...)` per batch, each message handed to
//! the caller as its response arrives, so a caller can parse and store while the rest is still on the wire. Every
//! section is a partial fetch one byte past the per-section cap, so a message over the cap is reported as such
//! without the server sending more than the cap, and the connection stays in sync.

use imap_proto::{AttributeValue, MessageSection, Response, SectionPath};
use tokio::io::{AsyncRead, AsyncWrite};

use super::conn::FRAMING_OVERHEAD;
use super::session::{ImapSession, Untagged};
use super::uid_set::{MAX_SET_CHARS, UidSet};
use crate::error::{MailNetError, Result};

/// Most messages a body batch should name (callers choose batches; see [`size_batches`]).
pub const BODY_BATCH_MESSAGES: usize = 50;
/// Cumulative RFC822.SIZE a body batch should stay under.
pub const BODY_BATCH_BYTES: u64 = 4 * 1024 * 1024;

/// One requested section of a fetched message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SectionData {
  /// The raw (still transfer-encoded) bytes, at most the per-section cap.
  Bytes(Vec<u8>),
  /// The section is larger than the cap; nothing of it is kept.
  TooLarge,
  /// The server answered `NIL` or left the section out (no such part).
  Absent,
}

/// One message of a batch, delivered as soon as its response is complete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedMessage {
  /// Message UID.
  pub uid: u32,
  /// `(section, data)` in the order requested; the section is `""` for the whole message or a part path (`1.2`).
  pub sections: Vec<(String, SectionData)>,
}

impl FetchedMessage {
  /// The data of `section`.
  #[must_use]
  pub fn section(&self, section: &str) -> Option<&SectionData> {
    self
      .sections
      .iter()
      .find(|(name, _)| name == section)
      .map(|(_, data)| data)
  }

  /// Takes the data of `section` out of the message.
  pub fn take(&mut self, section: &str) -> Option<SectionData> {
    let index = self.sections.iter().position(|(name, _)| name == section)?;
    Some(self.sections.swap_remove(index).1)
  }
}

/// What a batch fetch delivered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchOutcome {
  /// UIDs delivered to the callback.
  pub delivered: UidSet,
  /// Requested UIDs the server sent nothing for (expunged or moved meanwhile).
  pub missing: UidSet,
  /// Section bytes received.
  pub bytes: u64,
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send> ImapSession<S> {
  /// Fetches whole messages (`BODY.PEEK[]`), at most `max_message_bytes` each and `max_total_bytes` per command,
  /// calling `on_message` for each as it arrives. Long sets are split into several commands.
  ///
  /// When the call fails part way (timeout, closed connection) the messages already delivered stay delivered;
  /// the caller keeps them and retries the rest.
  ///
  /// # Errors
  /// `invalid_input` for caps that do not fit the protocol, `throttled`, `command_rejected`,
  /// `connection_closed`, `command_timeout`, `protocol_error` (including a server that sends more than
  /// `max_total_bytes` in one command; the session is closed then).
  pub async fn fetch_bodies<F>(
    &mut self,
    uids: &UidSet,
    max_message_bytes: usize,
    max_total_bytes: u64,
    on_message: F,
  ) -> Result<BatchOutcome>
  where
    F: FnMut(FetchedMessage),
  {
    self
      .fetch_sections(uids, &[String::new()], max_message_bytes, max_total_bytes, on_message)
      .await
  }

  /// Fetches the same `sections` (`""` for the whole message, or part paths such as `1` and `2.1`) of every
  /// message in `uids`, at most `max_section_bytes` each, calling `on_message` per message as it arrives.
  ///
  /// # Errors
  /// As [`Self::fetch_bodies`]; `invalid_input` for a malformed section.
  pub async fn fetch_sections<F>(
    &mut self,
    uids: &UidSet,
    sections: &[String],
    max_section_bytes: usize,
    max_total_bytes: u64,
    mut on_message: F,
  ) -> Result<BatchOutcome>
  where
    F: FnMut(FetchedMessage),
  {
    if sections.is_empty() || sections.len() > 32 {
      return Err(MailNetError::invalid("sections", "request between 1 and 32 sections"));
    }
    for section in sections {
      validate_section(section)?;
    }
    let probe = u32::try_from(max_section_bytes)
      .ok()
      .and_then(|n| n.checked_add(1))
      .ok_or_else(|| MailNetError::invalid("max_bytes", "must be below 4 GiB"))?;
    let items: Vec<String> = sections.iter().map(|s| format!("BODY.PEEK[{s}]<0.{probe}>")).collect();
    let per_response = max_section_bytes
      .saturating_add(1)
      .saturating_mul(sections.len())
      .saturating_add(FRAMING_OVERHEAD);
    let mut outcome = BatchOutcome::default();
    let mut delivered: Vec<u32> = Vec::new();
    for chunk in uids.chunks(MAX_SET_CHARS) {
      let command = format!("UID FETCH {chunk} (UID {})", items.join(" "));
      let mut total: u64 = 0;
      let mut overrun = false;
      let tagged = self
        .run(&command, "FETCH", self.timeouts.transfer, per_response, |untagged| {
          let Untagged::Parsed(Response::Fetch(_, attributes)) = untagged else {
            return false;
          };
          let Some(uid) = attributes.iter().find_map(|a| match a {
            AttributeValue::Uid(uid) => Some(*uid),
            _ => None,
          }) else {
            return false;
          };
          if !uids.contains(uid) || overrun {
            return true;
          }
          let mut message = FetchedMessage {
            uid,
            sections: sections.iter().map(|s| (s.clone(), SectionData::Absent)).collect(),
          };
          let mut has_body = false;
          for attribute in attributes {
            let AttributeValue::BodySection { section, data, .. } = attribute else {
              continue;
            };
            has_body = true;
            let name = section_name(section.as_ref());
            let Some(slot) = message.sections.iter_mut().find(|(s, _)| *s == name) else {
              continue;
            };
            slot.1 = match data.as_deref() {
              None => SectionData::Absent,
              Some(bytes) if bytes.len() > max_section_bytes => SectionData::TooLarge,
              Some(bytes) => {
                total += bytes.len() as u64;
                SectionData::Bytes(bytes.to_vec())
              }
            };
          }
          if !has_body {
            // A flags-only update for this UID (another client changed it): not the answer.
            return false;
          }
          if total > max_total_bytes {
            overrun = true;
            return true;
          }
          delivered.push(uid);
          on_message(message);
          true
        })
        .await?;
      outcome.bytes += total;
      if overrun {
        self.conn.set_broken(true);
        return Err(MailNetError::protocol(format!(
          "the server sent more than {max_total_bytes} bytes for one batch"
        )));
      }
      tagged.require_ok("FETCH")?;
    }
    outcome.delivered = UidSet::from_uids(delivered);
    outcome.missing = UidSet::from_uids(uids.iter().filter(|uid| !outcome.delivered.contains(*uid)));
    Ok(outcome)
  }
}

fn validate_section(section: &str) -> Result<()> {
  let valid = section.is_empty()
    || (section.len() <= 64
      && section
        .split('.')
        .all(|n| !n.is_empty() && n.len() <= 6 && n.bytes().all(|b| b.is_ascii_digit())));
  if valid {
    Ok(())
  } else {
    Err(MailNetError::invalid(
      "section",
      "use \"\" for the whole message or dotted part numbers such as 1 or 2.1",
    ))
  }
}

fn section_name(section: Option<&SectionPath>) -> String {
  match section {
    None => String::new(),
    Some(SectionPath::Full(MessageSection::Header)) => "HEADER".to_owned(),
    Some(SectionPath::Full(MessageSection::Text)) => "TEXT".to_owned(),
    Some(SectionPath::Full(MessageSection::Mime)) => "MIME".to_owned(),
    Some(SectionPath::Part(parts, _)) => parts.iter().map(u32::to_string).collect::<Vec<_>>().join("."),
  }
}

/// Splits `items` (already in the order they should be fetched) into batches of at most `max_count` items and
/// about `max_bytes` cumulative size. An item larger than `max_bytes` gets a batch of its own; order is kept.
pub fn size_batches<T>(items: Vec<T>, size: impl Fn(&T) -> u64, max_count: usize, max_bytes: u64) -> Vec<Vec<T>> {
  let max_count = max_count.max(1);
  let mut batches: Vec<Vec<T>> = Vec::new();
  let mut current: Vec<T> = Vec::new();
  let mut bytes: u64 = 0;
  for item in items {
    let item_size = size(&item);
    if !current.is_empty() && (current.len() >= max_count || bytes.saturating_add(item_size) > max_bytes) {
      batches.push(std::mem::take(&mut current));
      bytes = 0;
    }
    bytes = bytes.saturating_add(item_size);
    current.push(item);
  }
  if !current.is_empty() {
    batches.push(current);
  }
  batches
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn batches_by_count_and_size() {
    let sizes = vec![10u64, 10, 10, 50, 5, 5, 200, 1];
    let batches = size_batches(sizes, |s| *s, 3, 60);
    assert_eq!(batches, vec![vec![10, 10, 10], vec![50, 5, 5], vec![200], vec![1]]);
    assert!(size_batches(Vec::<u64>::new(), |s| *s, 3, 60).is_empty());
  }

  #[test]
  fn validates_sections() {
    assert!(validate_section("").is_ok());
    assert!(validate_section("2.1").is_ok());
    assert!(validate_section("1]").is_err());
    assert!(validate_section("TEXT").is_err());
  }
}
