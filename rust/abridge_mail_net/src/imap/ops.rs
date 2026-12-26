//! Mailbox and message commands. Every message read uses `BODY.PEEK`, so reading never sets
//! `\Seen`; every byte-returning fetch is a partial fetch one byte past the limit, so the server
//! never sends more than the caller allows and the connection stays in sync when it is exceeded.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ops::RangeInclusive;

use imap_proto::{AttributeValue, MailboxDatum, NameAttribute, Response, ResponseCode, StatusAttribute};
use tokio::io::{AsyncRead, AsyncWrite};

use super::conn::{Deadline, FRAMING_OVERHEAD, MAX_RESPONSE_BYTES, quote};
use super::role::assign_roles;
use super::session::{Code, ImapSession, Tagged, Untagged, member_ranges, text_code};
use super::structure::{body_part, internal_date};
use super::types::{
  AppendOutcome, BodyPart, Flag, FlagChanges, FlagUpdate, Flags, GmailEntry, Mailbox, MailboxRole, MailboxStatus,
  MessageMetadata, MoveOutcome, QresyncState, Selected,
};
use super::uid_set::{MAX_SET_CHARS, UidSet};
use super::utf7;
use crate::error::{MailNetError, Result};

/// Header bytes kept per message by `fetch_metadata`.
pub const MAX_HEADER_BYTES: usize = 64 * 1024;

/// Header fields `fetch_metadata` asks for: threading, envelope, and list headers.
pub const HEADER_FIELDS: &[&str] = &[
  "Message-ID",
  "In-Reply-To",
  "References",
  "Subject",
  "From",
  "Sender",
  "To",
  "Cc",
  "Bcc",
  "Reply-To",
  "Date",
  "MIME-Version",
  "Content-Type",
  "List-Id",
  "List-Unsubscribe",
  "List-Unsubscribe-Post",
  "List-Post",
  "List-Archive",
  "Auto-Submitted",
  "Precedence",
];

impl<S: AsyncRead + AsyncWrite + Unpin + Send> ImapSession<S> {
  /// Lists every mailbox (`LIST "" "*"`) with its role.
  ///
  /// # Errors
  /// `connection_closed`, `command_timeout`, `command_rejected`, `protocol_error`.
  pub async fn list_mailboxes(&mut self) -> Result<Vec<Mailbox>> {
    let mut mailboxes = Vec::new();
    self
      .run(
        "LIST \"\" \"*\"",
        "LIST",
        self.timeouts.command,
        MAX_RESPONSE_BYTES,
        |untagged| match untagged {
          Untagged::Parsed(Response::MailboxData(MailboxDatum::List(data))) => {
            mailboxes.push(mailbox_from_list(data));
            true
          }
          _ => false,
        },
      )
      .await?
      .require_ok("LIST")?;
    assign_roles(&mut mailboxes);
    Ok(mailboxes)
  }

  /// Creates a mailbox, tagging it with its SPECIAL-USE role when the server supports
  /// `CREATE-SPECIAL-USE`. An existing mailbox is not an error.
  ///
  /// # Errors
  /// `invalid_input`, `command_rejected`, `connection_closed`, `command_timeout`.
  pub async fn create_mailbox(&mut self, name: &str, role: Option<MailboxRole>) -> Result<()> {
    let mut command = format!("CREATE {}", mailbox_arg(name)?);
    if let Some(attribute) = role.and_then(MailboxRole::special_use_attribute)
      && self.capabilities.has("CREATE-SPECIAL-USE")
    {
      command.push_str(&format!(" (USE ({attribute}))"));
    }
    let tagged = self
      .run(&command, "CREATE", self.timeouts.command, MAX_RESPONSE_BYTES, |_| false)
      .await?;
    if tagged.is_ok() || tagged.text_code().as_deref() == Some("ALREADYEXISTS") {
      Ok(())
    } else {
      Err(MailNetError::rejected("CREATE", &tagged.text))
    }
  }

  /// Mailbox counters without selecting it.
  ///
  /// # Errors
  /// `mailbox_not_found`, `connection_closed`, `command_timeout`.
  pub async fn status(&mut self, mailbox: &str) -> Result<MailboxStatus> {
    let items = status_items(self.capabilities.condstore());
    let mut status = MailboxStatus::default();
    let command = format!("STATUS {} ({items})", mailbox_arg(mailbox)?);
    let tagged = self
      .run(
        &command,
        "STATUS",
        self.timeouts.command,
        MAX_RESPONSE_BYTES,
        |untagged| match untagged {
          Untagged::Parsed(Response::MailboxData(MailboxDatum::Status { status: attributes, .. })) => {
            status = status_from(attributes);
            true
          }
          _ => false,
        },
      )
      .await?;
    if !tagged.is_ok() {
      if crate::error::is_throttle(&tagged.text) {
        return Err(MailNetError::rejected("STATUS", &tagged.text));
      }
      return Err(MailNetError::MailboxNotFound {
        mailbox: mailbox.to_owned(),
      });
    }
    Ok(status)
  }

  /// Selects a mailbox read-write. With `qresync` and QRESYNC enabled, runs
  /// `SELECT ... (QRESYNC (...))` and returns the delta (`vanished`, `changed_flags`,
  /// `resynced = true`); otherwise asks for CONDSTORE when offered. A server that refuses the
  /// extended form is retried with a plain `SELECT`.
  ///
  /// # Errors
  /// `mailbox_not_found`, `invalid_input`, `protocol_error`, `connection_closed`,
  /// `command_timeout`.
  pub async fn select(&mut self, mailbox: &str, qresync: Option<&QresyncState>) -> Result<Selected> {
    let wire = mailbox_arg(mailbox)?;
    let qresync = qresync.filter(|_| self.qresync_enabled);
    let extension = match qresync {
      Some(state) => {
        let known = state
          .known_uids
          .as_ref()
          .map(UidSet::to_string)
          .filter(|set| !set.is_empty() && set.len() <= MAX_SET_CHARS)
          .map(|set| format!(" {set}"))
          .unwrap_or_default();
        format!(" (QRESYNC ({} {}{known}))", state.uidvalidity, state.highestmodseq)
      }
      None if self.capabilities.condstore() => " (CONDSTORE)".to_owned(),
      None => String::new(),
    };
    let (selected, tagged) = self.select_with(mailbox, &wire, &extension).await?;
    let (mut selected, tagged, used_qresync) = if tagged.status == imap_proto::Status::Bad && !extension.is_empty() {
      tracing::debug!("server refused extended SELECT; retrying plain");
      let (selected, tagged) = self.select_with(mailbox, &wire, "").await?;
      (selected, tagged, false)
    } else {
      (selected, tagged, qresync.is_some())
    };
    if !tagged.is_ok() {
      self.selected = None;
      return Err(MailNetError::MailboxNotFound {
        mailbox: mailbox.to_owned(),
      });
    }
    selected.read_only = tagged.code == Some(Code::ReadOnly);
    selected.resynced = used_qresync
      && qresync.is_some_and(|state| state.uidvalidity == selected.uidvalidity)
      && selected.highestmodseq.is_some();
    if !selected.resynced {
      selected.vanished = UidSet::new();
      selected.changed_flags.clear();
    }
    self.selected = Some(mailbox.to_owned());
    self.exists = selected.exists;
    self.changed = false;
    Ok(selected)
  }

  async fn select_with(&mut self, mailbox: &str, wire: &str, extension: &str) -> Result<(Selected, Tagged)> {
    let mut uidvalidity = None;
    let mut selected = Selected {
      mailbox: mailbox.to_owned(),
      uidvalidity: 0,
      uidnext: None,
      highestmodseq: None,
      exists: None,
      read_only: false,
      resynced: false,
      vanished: UidSet::new(),
      changed_flags: Vec::new(),
    };
    let mut vanished: Vec<RangeInclusive<u32>> = Vec::new();
    let mut no_modseq = false;
    let command = format!("SELECT {wire}{extension}");
    let tagged = self
      .run(
        &command,
        "SELECT",
        self.timeouts.transfer,
        MAX_RESPONSE_BYTES,
        |untagged| {
          let Untagged::Parsed(response) = untagged else {
            return false;
          };
          match response {
            Response::MailboxData(MailboxDatum::Exists(n)) => selected.exists = Some(*n),
            Response::Data { outcome, .. } => match &outcome.code {
              Some(ResponseCode::UidValidity(n)) => uidvalidity = Some(*n),
              Some(ResponseCode::UidNext(n)) => selected.uidnext = Some(*n),
              Some(ResponseCode::HighestModSeq(n)) => selected.highestmodseq = Some(*n),
              None => no_modseq |= outcome.information.as_deref().and_then(text_code).as_deref() == Some("NOMODSEQ"),
              _ => {}
            },
            Response::Vanished { uids, .. } => vanished.extend(uids.iter().cloned()),
            Response::Fetch(_, attributes) => {
              if let Some(update) = flag_update(attributes) {
                selected.changed_flags.push(update);
              }
            }
            _ => {}
          }
          true
        },
      )
      .await?;
    if tagged.is_ok() {
      selected.uidvalidity =
        uidvalidity.ok_or_else(|| MailNetError::protocol("SELECT completed without UIDVALIDITY"))?;
    }
    if no_modseq {
      selected.highestmodseq = None;
    }
    selected.vanished = UidSet::from_ranges(vanished);
    Ok((selected, tagged))
  }

  /// Every UID in the selected mailbox, for reconciliation without QRESYNC (`ESEARCH` when
  /// offered, so large mailboxes come back as ranges).
  ///
  /// # Errors
  /// `connection_closed`, `command_timeout`, `command_rejected`, `protocol_error`.
  pub async fn uid_list(&mut self) -> Result<UidSet> {
    if self.capabilities.esearch() {
      let mut ranges: Option<Vec<RangeInclusive<u32>>> = None;
      self
        .run(
          "UID SEARCH RETURN (ALL) ALL",
          "SEARCH",
          self.timeouts.transfer,
          MAX_RESPONSE_BYTES,
          |untagged| match untagged {
            Untagged::Raw(raw) => esearch_all(raw).is_some_and(|found| {
              ranges.get_or_insert_default().extend(found);
              true
            }),
            Untagged::Parsed(_) => false,
          },
        )
        .await?
        .require_ok("SEARCH")?;
      return ranges.map_or_else(|| self.empty_mailbox(), |ranges| Ok(UidSet::from_ranges(ranges)));
    }
    self
      .search_answer("UID SEARCH ALL")
      .await?
      .map_or_else(|| self.empty_mailbox(), Ok)
  }

  /// The UIDs when a listing completed without a result line, as iCloud does for no matches. Only a mailbox the
  /// server reported as empty has none: the caller drops every cached UID missing from the list.
  fn empty_mailbox(&self) -> Result<UidSet> {
    if self.exists == Some(0) {
      Ok(UidSet::new())
    } else {
      Err(no_search_result())
    }
  }

  /// UIDs of messages whose `Message-ID` header contains `message_id` (finds an appended draft
  /// when the server lacks UIDPLUS). iCloud completes a search that matches nothing without a `* SEARCH` line, so
  /// that is an empty set here.
  ///
  /// # Errors
  /// `invalid_input`, `connection_closed`, `command_timeout`, `command_rejected`.
  pub async fn find_by_message_id(&mut self, message_id: &str) -> Result<UidSet> {
    let value = quote(message_id, "message_id")?;
    let found = self
      .search_answer(&format!("UID SEARCH HEADER Message-ID {value}"))
      .await?;
    Ok(found.unwrap_or_default())
  }

  /// Whether this UID is still in the selected mailbox, even if marked deleted.
  ///
  /// # Errors
  /// Returns an error if the server fails to provide a SEARCH result.
  pub async fn uid_present(&mut self, uid: u32) -> Result<bool> {
    Ok(!self.search(&format!("UID SEARCH UID {uid}")).await?.is_empty())
  }

  /// A search whose answer proves something is absent: no `* SEARCH` line is an error, not an empty set.
  async fn search(&mut self, command: &str) -> Result<UidSet> {
    self.search_answer(command).await?.ok_or_else(no_search_result)
  }

  /// The UIDs found, or `None` when the server completed the search without a `* SEARCH` line. A result line this
  /// client cannot read is an error, never `None`.
  async fn search_answer(&mut self, command: &str) -> Result<Option<UidSet>> {
    let mut uids: Vec<u32> = Vec::new();
    let mut answered = false;
    let mut unreadable = false;
    self
      .run(
        command,
        "SEARCH",
        self.timeouts.transfer,
        MAX_RESPONSE_BYTES,
        |untagged| match untagged {
          Untagged::Parsed(Response::MailboxData(MailboxDatum::Search(found))) => {
            uids.extend_from_slice(found);
            answered = true;
            true
          }
          Untagged::Raw(raw) if is_search_result(raw) => {
            unreadable = true;
            true
          }
          _ => false,
        },
      )
      .await?
      .require_ok("SEARCH")?;
    if unreadable {
      return Err(MailNetError::protocol("the SEARCH result could not be read"));
    }
    Ok(answered.then(|| UidSet::from_uids(uids)))
  }

  /// Metadata for `uids`: flags, MODSEQ, INTERNALDATE, size, envelope headers (`HEADER_FIELDS`,
  /// at most `MAX_HEADER_BYTES`), BODYSTRUCTURE, and on Gmail `X-GM-MSGID`/`X-GM-THRID`. `changed_since` adds
  /// `CHANGEDSINCE` when CONDSTORE is offered (ignored otherwise). A message whose BODYSTRUCTURE cannot be parsed
  /// is fetched again without it and returned with `structure: None`.
  ///
  /// # Errors
  /// `connection_closed`, `command_timeout`, `command_rejected`, `protocol_error`.
  pub async fn fetch_metadata(&mut self, uids: &UidSet, changed_since: Option<u64>) -> Result<Vec<MessageMetadata>> {
    self.fetch_metadata_with(uids, changed_since, true).await
  }

  /// [`Self::fetch_metadata`], leaving BODYSTRUCTURE out when `structure` is false (for messages whose body may
  /// already be cached under another mailbox; fetch it later with [`Self::fetch_structures`]).
  ///
  /// # Errors
  /// As [`Self::fetch_metadata`].
  pub async fn fetch_metadata_with(
    &mut self,
    uids: &UidSet,
    changed_since: Option<u64>,
    structure: bool,
  ) -> Result<Vec<MessageMetadata>> {
    let mut messages = Vec::new();
    let mut unparsed = Vec::new();
    for chunk in uids.chunks(MAX_SET_CHARS) {
      self
        .fetch_metadata_chunk(&chunk, changed_since, structure, &mut messages, &mut unparsed)
        .await?;
    }
    if !unparsed.is_empty() {
      tracing::warn!(
        count = unparsed.len(),
        "refetching messages without an unparseable BODYSTRUCTURE"
      );
      let retry = UidSet::from_uids(unparsed);
      let mut still = Vec::new();
      for chunk in retry.chunks(MAX_SET_CHARS) {
        self
          .fetch_metadata_chunk(&chunk, changed_since, false, &mut messages, &mut still)
          .await?;
      }
      for uid in still {
        tracing::warn!(uid, "skipping a message whose FETCH response cannot be parsed");
      }
    }
    messages.sort_unstable_by_key(|m: &MessageMetadata| m.uid);
    messages.dedup_by_key(|m| m.uid);
    Ok(messages)
  }

  async fn fetch_metadata_chunk(
    &mut self,
    chunk: &str,
    changed_since: Option<u64>,
    with_structure: bool,
    messages: &mut Vec<MessageMetadata>,
    unparsed: &mut Vec<u32>,
  ) -> Result<()> {
    let condstore = self.capabilities.condstore();
    let mut items = String::from("UID FLAGS INTERNALDATE RFC822.SIZE");
    if with_structure {
      items.push_str(" BODYSTRUCTURE");
    }
    if condstore {
      items.push_str(" MODSEQ");
    }
    if self.capabilities.gmail() {
      items.push_str(" X-GM-MSGID X-GM-THRID");
    }
    items.push_str(&format!(
      " BODY.PEEK[HEADER.FIELDS ({})]<0.{MAX_HEADER_BYTES}>",
      HEADER_FIELDS.join(" ")
    ));
    let modifier = changed_since
      .filter(|_| condstore)
      .map(|m| format!(" (CHANGEDSINCE {m})"))
      .unwrap_or_default();
    let command = format!("UID FETCH {chunk} ({items}){modifier}");
    self
      .run(
        &command,
        "FETCH",
        self.timeouts.transfer,
        MAX_RESPONSE_BYTES,
        |untagged| match untagged {
          Untagged::Parsed(Response::Fetch(_, attributes)) => metadata(attributes).is_some_and(|message| {
            messages.push(message);
            true
          }),
          Untagged::Raw(raw) => fetch_uid(raw).is_some_and(|uid| {
            unparsed.push(uid);
            true
          }),
          Untagged::Parsed(_) => false,
        },
      )
      .await?
      .require_ok("FETCH")?;
    Ok(())
  }

  /// BODYSTRUCTURE of `uids`, as `(uid, structure)`; `None` for one this client cannot parse.
  ///
  /// # Errors
  /// `connection_closed`, `command_timeout`, `command_rejected`.
  pub async fn fetch_structures(&mut self, uids: &UidSet) -> Result<Vec<(u32, Option<BodyPart>)>> {
    let mut out = Vec::new();
    for chunk in uids.chunks(MAX_SET_CHARS) {
      let command = format!("UID FETCH {chunk} (UID BODYSTRUCTURE)");
      self
        .run(
          &command,
          "FETCH",
          self.timeouts.transfer,
          MAX_RESPONSE_BYTES,
          |untagged| match untagged {
            Untagged::Parsed(Response::Fetch(_, attributes)) => uid_of(attributes).is_some_and(|uid| {
              let structure = attributes.iter().find_map(|a| match a {
                AttributeValue::BodyStructure(structure) => Some(body_part(structure)),
                _ => None,
              });
              out.push((uid, structure));
              true
            }),
            Untagged::Raw(raw) => fetch_uid(raw).is_some_and(|uid| {
              out.push((uid, None));
              true
            }),
            Untagged::Parsed(_) => false,
          },
        )
        .await?
        .require_ok("FETCH")?;
    }
    Ok(out)
  }

  /// Gmail's light fetch of a label (`UID FLAGS X-GM-MSGID`, plus MODSEQ with CONDSTORE): enough to attach each
  /// message to the one already known by its Gmail id, without headers or structure.
  ///
  /// # Errors
  /// `unsupported` without `X-GM-EXT-1`; `connection_closed`, `command_timeout`, `command_rejected`.
  pub async fn fetch_gmail_ids(&mut self, uids: &UidSet) -> Result<Vec<GmailEntry>> {
    if !self.capabilities.gmail() {
      return Err(MailNetError::Unsupported {
        capability: "X-GM-EXT-1",
      });
    }
    let items = if self.capabilities.condstore() {
      "(UID FLAGS X-GM-MSGID MODSEQ)"
    } else {
      "(UID FLAGS X-GM-MSGID)"
    };
    let mut out = Vec::new();
    for chunk in uids.chunks(MAX_SET_CHARS) {
      let command = format!("UID FETCH {chunk} {items}");
      self
        .run(
          &command,
          "FETCH",
          self.timeouts.transfer,
          MAX_RESPONSE_BYTES,
          |untagged| match untagged {
            Untagged::Parsed(Response::Fetch(_, attributes)) => {
              let gm_msgid = attributes.iter().find_map(|a| match a {
                AttributeValue::GmailMsgId(id) => Some(*id),
                _ => None,
              });
              match (uid_of(attributes), gm_msgid) {
                (Some(uid), Some(gm_msgid)) => {
                  out.push(GmailEntry {
                    uid,
                    gm_msgid,
                    flags: flags_of(attributes).unwrap_or_default(),
                    modseq: modseq_of(attributes),
                  });
                  true
                }
                _ => false,
              }
            }
            _ => false,
          },
        )
        .await?
        .require_ok("FETCH")?;
    }
    Ok(out)
  }

  /// Complete live Gmail label sets, by UID in the selected mailbox. Absent UIDs are not empty sets.
  ///
  /// # Errors
  /// `unsupported` without X-GM-EXT-1, command failure, or ambiguous duplicate label sets.
  pub async fn fetch_gmail_labels(&mut self, uids: &UidSet) -> Result<BTreeMap<u32, Vec<String>>> {
    if !self.capabilities.gmail() {
      return Err(MailNetError::Unsupported {
        capability: "X-GM-EXT-1",
      });
    }
    let mut result = BTreeMap::new();
    let mut duplicate = false;
    for chunk in uids.chunks(MAX_SET_CHARS) {
      let command = format!("UID FETCH {chunk} (UID X-GM-LABELS)");
      self
        .run(&command, "FETCH", self.timeouts.transfer, MAX_RESPONSE_BYTES, |line| {
          let Untagged::Parsed(Response::Fetch(_, attrs)) = line else {
            return false;
          };
          let Some(uid) = uid_of(attrs) else {
            return false;
          };
          let Some(labels) = attrs.iter().find_map(|attr| match attr {
            AttributeValue::GmailLabels(labels) => Some(labels),
            _ => None,
          }) else {
            return false;
          };
          let mut names: Vec<_> = labels
            .iter()
            .map(|name| utf7::decode(name).unwrap_or_else(|| name.to_string()))
            .collect();
          names.sort_unstable();
          duplicate |= result.insert(uid, names).is_some();
          true
        })
        .await?
        .require_ok("FETCH")?;
    }
    if duplicate {
      return Err(MailNetError::protocol("duplicate Gmail label set"));
    }
    Ok(result)
  }

  /// UIDs in the selected mailbox of the Gmail message `gm_msgid` (`UID SEARCH X-GM-MSGID`).
  ///
  /// # Errors
  /// `unsupported` without `X-GM-EXT-1`; `connection_closed`, `command_timeout`, `command_rejected`.
  pub async fn find_by_gmail_id(&mut self, gm_msgid: u64) -> Result<UidSet> {
    if !self.capabilities.gmail() {
      return Err(MailNetError::Unsupported {
        capability: "X-GM-EXT-1",
      });
    }
    self.search(&format!("UID SEARCH X-GM-MSGID {gm_msgid}")).await
  }

  /// Current flags of `uids`. With `changed_since` and CONDSTORE only messages changed after it
  /// come back, and with QRESYNC also the UIDs expunged since then (`vanished`).
  ///
  /// # Errors
  /// `connection_closed`, `command_timeout`, `command_rejected`.
  pub async fn fetch_flags(&mut self, uids: &UidSet, changed_since: Option<u64>) -> Result<FlagChanges> {
    let condstore = self.capabilities.condstore();
    let items = if condstore { "(UID FLAGS MODSEQ)" } else { "(UID FLAGS)" };
    let modifier = match changed_since {
      Some(modseq) if self.qresync_enabled => format!(" (CHANGEDSINCE {modseq} VANISHED)"),
      Some(modseq) if condstore => format!(" (CHANGEDSINCE {modseq})"),
      _ => String::new(),
    };
    let mut updates = Vec::new();
    let mut vanished: Vec<RangeInclusive<u32>> = Vec::new();
    for chunk in uids.chunks(MAX_SET_CHARS) {
      let command = format!("UID FETCH {chunk} {items}{modifier}");
      self
        .run(
          &command,
          "FETCH",
          self.timeouts.transfer,
          MAX_RESPONSE_BYTES,
          |untagged| match untagged {
            Untagged::Parsed(Response::Fetch(_, attributes)) => flag_update(attributes).is_some_and(|update| {
              updates.push(update);
              true
            }),
            Untagged::Parsed(Response::Vanished { earlier: true, uids }) => {
              vanished.extend(uids.iter().cloned());
              true
            }
            _ => false,
          },
        )
        .await?
        .require_ok("FETCH")?;
    }
    Ok(FlagChanges {
      updates,
      vanished: UidSet::from_ranges(vanished),
    })
  }

  /// The whole raw message (`BODY.PEEK[]`), at most `max_bytes`.
  ///
  /// # Errors
  /// `message_too_large` (the connection stays usable), `message_not_found`,
  /// `connection_closed`, `command_timeout`.
  pub async fn fetch_full(&mut self, uid: u32, max_bytes: usize) -> Result<Vec<u8>> {
    self
      .fetch_section(uid, "", max_bytes, "message".to_owned(), false)
      .await
  }

  /// One MIME part's raw (still transfer-encoded) bytes, `part_path` as in `BodyPart::part_path`
  /// (`1`, `1.2`), at most `max_bytes`.
  ///
  /// # Errors
  /// `invalid_input` for a malformed or missing part, `message_too_large`, `message_not_found`,
  /// `connection_closed`, `command_timeout`.
  pub async fn fetch_part(&mut self, uid: u32, part_path: &str, max_bytes: usize) -> Result<Vec<u8>> {
    let valid = !part_path.is_empty()
      && part_path.len() <= 64
      && part_path
        .split('.')
        .all(|n| !n.is_empty() && n.len() <= 6 && n.bytes().all(|b| b.is_ascii_digit()));
    if !valid {
      return Err(MailNetError::invalid(
        "part_path",
        "use dotted part numbers such as 1 or 2.1",
      ));
    }
    self
      .fetch_section(uid, part_path, max_bytes, format!("part {part_path}"), false)
      .await
  }

  /// The message's complete header block (`BODY.PEEK[HEADER]`, which never sets `\Seen`), cut at `max_bytes`;
  /// the flag says whether it was cut.
  ///
  /// # Errors
  /// `message_not_found`, `connection_closed`, `command_timeout`.
  pub async fn fetch_header(&mut self, uid: u32, max_bytes: usize) -> Result<(Vec<u8>, bool)> {
    let mut bytes = self
      .fetch_section(uid, "HEADER", max_bytes, "header".to_owned(), true)
      .await?;
    let truncated = bytes.len() > max_bytes;
    bytes.truncate(max_bytes);
    Ok((bytes, truncated))
  }

  /// `partial`: a section longer than `max_bytes` comes back cut (one byte over, so the caller can tell) instead
  /// of as `message_too_large`.
  async fn fetch_section(
    &mut self,
    uid: u32,
    section: &str,
    max_bytes: usize,
    what: String,
    partial: bool,
  ) -> Result<Vec<u8>> {
    let too_large = |limit: usize| MailNetError::MessageTooLarge {
      what: what.clone(),
      limit: Some(limit as u64),
    };
    let probe = u32::try_from(max_bytes)
      .ok()
      .and_then(|n| n.checked_add(1))
      .ok_or_else(|| too_large(max_bytes))?;
    let command = format!("UID FETCH {uid} (UID BODY.PEEK[{section}]<0.{probe}>)");
    let limit = max_bytes.saturating_add(FRAMING_OVERHEAD);
    let mut body: Option<Option<Vec<u8>>> = None;
    self
      .run(&command, "FETCH", self.timeouts.transfer, limit, |untagged| {
        let Untagged::Parsed(Response::Fetch(_, attributes)) = untagged else {
          return false;
        };
        if !attributes
          .iter()
          .any(|a| matches!(a, AttributeValue::Uid(u) if *u == uid))
        {
          return false;
        }
        for attribute in attributes {
          if let AttributeValue::BodySection { data, .. } = attribute {
            body = Some(data.as_deref().map(<[u8]>::to_vec));
          }
        }
        true
      })
      .await?
      .require_ok("FETCH")?;
    match body {
      None => Err(MailNetError::MessageNotFound { uid }),
      Some(None) => Err(MailNetError::invalid("part_path", "no such part in this message")),
      Some(Some(mut bytes)) if bytes.len() > max_bytes && partial => {
        bytes.truncate(max_bytes.saturating_add(1));
        Ok(bytes)
      }
      Some(Some(bytes)) if bytes.len() > max_bytes => Err(too_large(max_bytes)),
      Some(Some(bytes)) => Ok(bytes),
    }
  }

  /// Adds and removes flags; returns the new flags the server reported.
  ///
  /// # Errors
  /// `invalid_input` for a malformed keyword, `command_rejected`, `connection_closed`,
  /// `command_timeout`.
  pub async fn store_flags(&mut self, uids: &UidSet, add: &[Flag], remove: &[Flag]) -> Result<Vec<FlagUpdate>> {
    let add = flag_list(add)?;
    let remove = flag_list(remove)?;
    let mut updates: BTreeMap<u32, FlagUpdate> = BTreeMap::new();
    for chunk in uids.chunks(MAX_SET_CHARS) {
      for (sign, list) in [('+', &add), ('-', &remove)] {
        if list.is_empty() {
          continue;
        }
        let command = format!("UID STORE {chunk} {sign}FLAGS ({list})");
        self
          .run(
            &command,
            "STORE",
            self.timeouts.command,
            MAX_RESPONSE_BYTES,
            |untagged| match untagged {
              Untagged::Parsed(Response::Fetch(_, attributes)) => flag_update(attributes).is_some_and(|update| {
                updates.insert(update.uid, update);
                true
              }),
              _ => false,
            },
          )
          .await?
          .require_ok("STORE")?;
      }
    }
    Ok(updates.into_values().collect())
  }

  /// Moves messages to `destination`: `UID MOVE` when offered, else `UID COPY` + `\Deleted` +
  /// `UID EXPUNGE` (UIDPLUS). Without either, the source copies are only marked `\Deleted`
  /// (`removed_from_source: false`).
  ///
  /// # Errors
  /// `mailbox_not_found` for a missing destination, `command_rejected`, `connection_closed`,
  /// `command_timeout`.
  pub async fn move_messages(&mut self, uids: &UidSet, destination: &str) -> Result<MoveOutcome> {
    let wire = mailbox_arg(destination)?;
    let mut outcome = MoveOutcome {
      removed_from_source: true,
      ..MoveOutcome::default()
    };
    for chunk in uids.chunks(MAX_SET_CHARS) {
      let requested = UidSet::from_ranges(parse_set(&chunk).unwrap_or_default());
      let use_move = self.capabilities.move_command();
      let verb = verb_name(use_move);
      let mut copy_uid: Option<CopyUidCode> = None;
      let tagged = self
        .run(
          &format!("UID {verb} {chunk} {wire}"),
          verb,
          self.timeouts.transfer,
          MAX_RESPONSE_BYTES,
          |u| match u {
            Untagged::Parsed(Response::Data { outcome, .. }) => match &outcome.code {
              Some(ResponseCode::CopyUid(validity, source, destination)) => {
                copy_uid = Some((*validity, member_ranges(source), member_ranges(destination)));
                true
              }
              _ => false,
            },
            _ => false,
          },
        )
        .await?;
      if !tagged.is_ok() {
        return Err(destination_error(&tagged, destination, verb));
      }
      if let Some(Code::CopyUid(validity, source, destination)) = tagged.code {
        copy_uid = Some((validity, source, destination));
      }
      if let Some((validity, source, destination)) = copy_uid {
        outcome.destination_uidvalidity = Some(validity);
        outcome
          .uid_map
          .extend(pair_uids(&source, &destination, requested.len()));
      }
      if !use_move {
        let command = format!("UID STORE {chunk} +FLAGS.SILENT (\\Deleted)");
        self
          .run(&command, "STORE", self.timeouts.command, MAX_RESPONSE_BYTES, |_| false)
          .await?
          .require_ok("STORE")?;
        if self.capabilities.uidplus() {
          let command = format!("UID EXPUNGE {chunk}");
          self
            .run(&command, "EXPUNGE", self.timeouts.command, MAX_RESPONSE_BYTES, |_| {
              false
            })
            .await?
            .require_ok("EXPUNGE")?;
        } else {
          outcome.removed_from_source = false;
        }
      }
    }
    Ok(outcome)
  }

  /// Permanently removes `uids` from the selected mailbox (`\Deleted` + `UID EXPUNGE`); for
  /// drafts that were sent or discarded. Needs UIDPLUS so no other deleted message is expunged.
  ///
  /// # Errors
  /// `unsupported` without UIDPLUS (nothing changed), `command_rejected`, `connection_closed`,
  /// `command_timeout`.
  pub async fn expunge_messages(&mut self, uids: &UidSet) -> Result<()> {
    if !self.capabilities.uidplus() {
      return Err(MailNetError::Unsupported { capability: "UIDPLUS" });
    }
    for chunk in uids.chunks(MAX_SET_CHARS) {
      let command = format!("UID STORE {chunk} +FLAGS.SILENT (\\Deleted)");
      self
        .run(&command, "STORE", self.timeouts.command, MAX_RESPONSE_BYTES, |_| false)
        .await?
        .require_ok("STORE")?;
      let command = format!("UID EXPUNGE {chunk}");
      self
        .run(&command, "EXPUNGE", self.timeouts.command, MAX_RESPONSE_BYTES, |_| {
          false
        })
        .await?
        .require_ok("EXPUNGE")?;
    }
    Ok(())
  }

  /// Appends a message (drafts, sent copies). Returns the new UID when the server reports
  /// APPENDUID (UIDPLUS).
  ///
  /// # Errors
  /// `mailbox_not_found`, `message_too_large` (APPENDLIMIT or server refusal), `invalid_input`
  /// for NUL bytes, `command_rejected`, `connection_closed`, `command_timeout`.
  pub async fn append(&mut self, mailbox: &str, flags: &[Flag], message: &[u8]) -> Result<AppendOutcome> {
    let wire = mailbox_arg(mailbox)?;
    let flags = flag_list(flags)?;
    if message.is_empty() || message.contains(&0) {
      return Err(MailNetError::invalid(
        "message",
        "must be non-empty and contain no NUL bytes",
      ));
    }
    if let Some(limit) = self.capabilities.append_limit()
      && message.len() as u64 > limit
    {
      return Err(MailNetError::MessageTooLarge {
        what: "message".to_owned(),
        limit: Some(limit),
      });
    }
    let plus = self.capabilities.literal_plus();
    self.begin()?;
    let deadline = Deadline::after(self.timeouts.transfer);
    let tag = self.conn.next_tag();
    let head = format!(
      "{tag} APPEND {wire} ({flags}) {{{}{}}}\r\n",
      message.len(),
      if plus { "+" } else { "" }
    );
    self.conn.write(head.as_bytes(), deadline, "APPEND").await?;
    if !plus && let Some(tagged) = self.await_continuation(&tag, deadline, "APPEND").await? {
      let tagged = self.end(tagged);
      return Err(append_error(&tagged, mailbox));
    }
    self.conn.write(message, deadline, "APPEND").await?;
    self.conn.write(b"\r\n", deadline, "APPEND").await?;
    let tagged = self
      .finish(&tag, "APPEND", deadline, MAX_RESPONSE_BYTES, |_| false)
      .await?;
    let tagged = self.end(tagged);
    if !tagged.is_ok() {
      return Err(append_error(&tagged, mailbox));
    }
    Ok(match tagged.code {
      Some(Code::AppendUid(validity, uid)) => AppendOutcome {
        uid,
        uidvalidity: Some(validity),
      },
      _ => AppendOutcome::default(),
    })
  }
}

/// Whether an untagged response is a SEARCH or ESEARCH result; IMAP keywords are case-insensitive.
fn is_search_result(raw: &[u8]) -> bool {
  raw
    .split(|byte| byte.is_ascii_whitespace())
    .nth(1)
    .is_some_and(|name| name.eq_ignore_ascii_case(b"SEARCH") || name.eq_ignore_ascii_case(b"ESEARCH"))
}

fn no_search_result() -> MailNetError {
  MailNetError::protocol("SEARCH completed without a result")
}

/// The STATUS items this client asks for.
pub(crate) const fn status_items(condstore: bool) -> &'static str {
  if condstore {
    "MESSAGES UNSEEN UIDNEXT UIDVALIDITY HIGHESTMODSEQ"
  } else {
    "MESSAGES UNSEEN UIDNEXT UIDVALIDITY"
  }
}

pub(crate) fn status_from(attributes: &[StatusAttribute]) -> MailboxStatus {
  let mut status = MailboxStatus::default();
  for attribute in attributes {
    match attribute {
      StatusAttribute::Messages(n) => status.messages = Some(*n),
      StatusAttribute::Unseen(n) => status.unseen = Some(*n),
      StatusAttribute::UidNext(n) => status.uidnext = Some(*n),
      StatusAttribute::UidValidity(n) => status.uidvalidity = Some(*n),
      StatusAttribute::HighestModSeq(n) => status.highestmodseq = Some(*n),
      _ => {}
    }
  }
  status
}

/// A `LIST` line as a mailbox (role not assigned yet).
pub(crate) fn mailbox_from_list(data: &imap_proto::MailboxListData<'_>) -> Mailbox {
  let attributes: Vec<String> = data.name_attributes.iter().map(attribute_text).collect();
  let selectable = !data
    .name_attributes
    .iter()
    .any(|a| matches!(a, NameAttribute::NoSelect) || attribute_text(a).eq_ignore_ascii_case("\\NonExistent"));
  Mailbox {
    name: utf7::decode(&data.name).unwrap_or_else(|| data.name.to_string()),
    delimiter: data.delimiter.as_deref().map(str::to_owned),
    attributes,
    role: None,
    selectable,
  }
}

/// `COPYUID` data: destination UIDVALIDITY, source UIDs, destination UIDs.
type CopyUidCode = (u32, Vec<RangeInclusive<u32>>, Vec<RangeInclusive<u32>>);

const fn verb_name(use_move: bool) -> &'static str {
  if use_move { "MOVE" } else { "COPY" }
}

fn destination_error(tagged: &Tagged, destination: &str, command: &'static str) -> MailNetError {
  if tagged.code == Some(Code::TryCreate) || tagged.text_code().as_deref() == Some("NONEXISTENT") {
    MailNetError::MailboxNotFound {
      mailbox: destination.to_owned(),
    }
  } else {
    MailNetError::rejected(command, &tagged.text)
  }
}

fn append_error(tagged: &Tagged, mailbox: &str) -> MailNetError {
  let code = tagged.text_code();
  let lower = tagged.text.to_ascii_lowercase();
  if tagged.code == Some(Code::TryCreate) || code.as_deref() == Some("NONEXISTENT") {
    MailNetError::MailboxNotFound {
      mailbox: mailbox.to_owned(),
    }
  } else if matches!(code.as_deref(), Some("TOOBIG" | "LIMIT"))
    || lower.contains("too large")
    || lower.contains("too big")
  {
    MailNetError::MessageTooLarge {
      what: "message".to_owned(),
      limit: None,
    }
  } else {
    MailNetError::rejected("APPEND", &tagged.text)
  }
}

/// Encodes and quotes a mailbox name for the wire.
pub(crate) fn mailbox_arg(name: &str) -> Result<String> {
  if name.is_empty() {
    return Err(MailNetError::invalid("mailbox", "must not be empty"));
  }
  if name.chars().any(|ch| ch.is_control()) {
    return Err(MailNetError::invalid("mailbox", "must not contain control characters"));
  }
  quote(&utf7::encode(name), "mailbox")
}

fn flag_list(flags: &[Flag]) -> Result<String> {
  let mut out = String::new();
  for flag in flags {
    if let Flag::Keyword(keyword) = flag {
      let valid = !keyword.is_empty()
        && keyword.len() <= 128
        && !keyword.starts_with('\\')
        && keyword
          .bytes()
          .all(|b| (0x21..=0x7e).contains(&b) && !b"(){%*\"\\]".contains(&b));
      if !valid {
        return Err(MailNetError::invalid(
          "flag",
          format!("{keyword:?} is not a valid IMAP keyword"),
        ));
      }
    }
    if !out.is_empty() {
      out.push(' ');
    }
    out.push_str(flag.wire());
  }
  Ok(out)
}

fn attribute_text(attribute: &NameAttribute<'_>) -> String {
  match attribute {
    NameAttribute::NoInferiors => "\\Noinferiors".to_owned(),
    NameAttribute::NoSelect => "\\Noselect".to_owned(),
    NameAttribute::Marked => "\\Marked".to_owned(),
    NameAttribute::Unmarked => "\\Unmarked".to_owned(),
    NameAttribute::All => "\\All".to_owned(),
    NameAttribute::Archive => "\\Archive".to_owned(),
    NameAttribute::Drafts => "\\Drafts".to_owned(),
    NameAttribute::Flagged => "\\Flagged".to_owned(),
    NameAttribute::Junk => "\\Junk".to_owned(),
    NameAttribute::Sent => "\\Sent".to_owned(),
    NameAttribute::Trash => "\\Trash".to_owned(),
    NameAttribute::Extension(other) => other.to_string(),
    _ => String::new(),
  }
}

fn flags_of(attributes: &[AttributeValue<'_>]) -> Option<Flags> {
  attributes.iter().find_map(|attribute| match attribute {
    AttributeValue::Flags(flags) => Some(Flags::from_wire(flags.iter().map(Cow::as_ref))),
    _ => None,
  })
}

fn uid_of(attributes: &[AttributeValue<'_>]) -> Option<u32> {
  attributes.iter().find_map(|a| {
    if let AttributeValue::Uid(uid) = a {
      Some(*uid)
    } else {
      None
    }
  })
}

fn modseq_of(attributes: &[AttributeValue<'_>]) -> Option<u64> {
  attributes.iter().find_map(|a| {
    if let AttributeValue::ModSeq(m) = a {
      Some(*m)
    } else {
      None
    }
  })
}

fn flag_update(attributes: &[AttributeValue<'_>]) -> Option<FlagUpdate> {
  Some(FlagUpdate {
    uid: uid_of(attributes)?,
    flags: flags_of(attributes)?,
    modseq: modseq_of(attributes),
  })
}

fn metadata(attributes: &[AttributeValue<'_>]) -> Option<MessageMetadata> {
  let flags = flags_of(attributes);
  let mut message = MessageMetadata {
    uid: uid_of(attributes)?,
    modseq: modseq_of(attributes),
    flags_present: flags.is_some(),
    flags: flags.unwrap_or_default(),
    internal_date: None,
    size: 0,
    header_bytes: Vec::new(),
    structure: None,
    gm_msgid: None,
    gm_thrid: None,
  };
  for attribute in attributes {
    match attribute {
      AttributeValue::InternalDate(date) => message.internal_date = internal_date(date),
      AttributeValue::Rfc822Size(size) => message.size = *size,
      AttributeValue::BodyStructure(structure) => message.structure = Some(body_part(structure)),
      AttributeValue::GmailMsgId(id) => message.gm_msgid = Some(*id),
      AttributeValue::GmailThrId(id) => message.gm_thrid = Some(*id),
      AttributeValue::BodySection { data: Some(data), .. } | AttributeValue::Rfc822Header(Some(data)) => {
        let end = data.len().min(MAX_HEADER_BYTES);
        message.header_bytes = data.get(..end).unwrap_or_default().to_vec();
      }
      _ => {}
    }
  }
  Some(message)
}

/// The UID of a FETCH response `imap-proto` could not parse (`* 12 FETCH (UID 345 ...`).
fn fetch_uid(raw: &[u8]) -> Option<u32> {
  let line_end = raw.windows(2).position(|w| w == b"\r\n").unwrap_or(raw.len());
  let line = std::str::from_utf8(raw.get(..line_end)?).ok()?;
  let upper = line.to_ascii_uppercase();
  let after_fetch = upper.find(" FETCH (")? + " FETCH (".len();
  let mut tokens = upper
    .get(after_fetch..)?
    .split([' ', '(', ')'])
    .filter(|t| !t.is_empty());
  while let Some(token) = tokens.next() {
    if token == "UID" {
      return tokens.next()?.parse().ok();
    }
  }
  None
}

/// The `ALL` set of an `* ESEARCH ... UID ALL <set>` response.
fn esearch_all(raw: &[u8]) -> Option<Vec<RangeInclusive<u32>>> {
  let line = std::str::from_utf8(raw).ok()?.trim_end();
  let rest = line.strip_prefix("* ")?;
  let mut tokens = rest.split(' ').filter(|t| !t.is_empty());
  if !tokens.next()?.eq_ignore_ascii_case("ESEARCH") {
    return None;
  }
  while let Some(token) = tokens.next() {
    if token.eq_ignore_ascii_case("ALL") {
      return parse_set(tokens.next()?);
    }
  }
  Some(Vec::new())
}

/// Parses a sequence set of numbers (`1:3,5`); `*` is not accepted.
fn parse_set(text: &str) -> Option<Vec<RangeInclusive<u32>>> {
  text
    .split(',')
    .map(|item| match item.split_once(':') {
      Some((a, b)) => {
        let (a, b): (u32, u32) = (a.parse().ok()?, b.parse().ok()?);
        Some(a.min(b)..=a.max(b))
      }
      None => item.parse().ok().map(|n| n..=n),
    })
    .collect()
}

/// Pairs COPYUID source and destination UIDs in order, refusing to expand more than `limit`.
fn pair_uids(source: &[RangeInclusive<u32>], destination: &[RangeInclusive<u32>], limit: u64) -> Vec<(u32, u32)> {
  let count = |ranges: &[RangeInclusive<u32>]| -> u64 {
    ranges
      .iter()
      .map(|r| u64::from(r.end().saturating_sub(*r.start())) + 1)
      .sum()
  };
  let (from, to) = (count(source), count(destination));
  if from != to || from > limit {
    return Vec::new();
  }
  source
    .iter()
    .flat_map(Clone::clone)
    .zip(destination.iter().flat_map(Clone::clone))
    .collect()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn reads_unparsed_fetch_uid() {
    assert_eq!(
      fetch_uid(b"* 12 FETCH (FLAGS (\\Seen) UID 345 X-WEIRD (a b))\r\n"),
      Some(345)
    );
    assert_eq!(fetch_uid(b"* 12 FETCH (FLAGS ())\r\n"), None);
  }

  #[test]
  fn reads_esearch() {
    assert_eq!(
      esearch_all(b"* ESEARCH (TAG \"A5\") UID ALL 1:3,7\r\n"),
      Some(vec![1..=3, 7..=7])
    );
    assert_eq!(esearch_all(b"* ESEARCH (TAG \"A5\") UID\r\n"), Some(vec![]));
    assert_eq!(esearch_all(b"* SEARCH 1 2\r\n"), None);
  }

  #[test]
  fn pairs_copyuid_within_limit() {
    let destination = 100..=102;
    assert_eq!(
      pair_uids(&[4..=5, 9..=9], std::slice::from_ref(&destination), 3),
      vec![(4, 100), (5, 101), (9, 102)]
    );
    let huge = 1..=4_000_000_000;
    assert!(pair_uids(std::slice::from_ref(&huge), std::slice::from_ref(&huge), 3).is_empty());
  }

  #[test]
  fn validates_keywords() {
    assert_eq!(
      flag_list(&[Flag::Seen, Flag::Keyword("$Forwarded".into())]).unwrap(),
      "\\Seen $Forwarded"
    );
    assert!(flag_list(&[Flag::Keyword("bad word".into())]).is_err());
    assert!(flag_list(&[Flag::Keyword("x)\r\nA1 LOGOUT".into())]).is_err());
  }

  #[test]
  fn mailbox_args_are_encoded_and_quoted() {
    assert_eq!(mailbox_arg("Itens Enviados").unwrap(), "\"Itens Enviados\"");
    assert_eq!(mailbox_arg("Lixo Eletrônico").unwrap(), "\"Lixo Eletr&APQ-nico\"");
    assert!(mailbox_arg("a\r\nb").is_err());
    assert!(mailbox_arg("").is_err());
  }
}
