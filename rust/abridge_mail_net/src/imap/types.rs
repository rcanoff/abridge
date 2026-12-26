//! Owned results of IMAP commands.

use std::collections::BTreeSet;

use super::uid_set::UidSet;

/// Capabilities the server advertised after login (upper-cased atoms such as `IDLE`, `AUTH=PLAIN`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Capabilities {
  atoms: BTreeSet<String>,
}

impl Capabilities {
  pub(crate) fn from_atoms<I: IntoIterator<Item = String>>(atoms: I) -> Self {
    Self {
      atoms: atoms.into_iter().map(|atom| atom.to_ascii_uppercase()).collect(),
    }
  }

  /// Whether `name` (case-insensitive) was advertised.
  #[must_use]
  pub fn has(&self, name: &str) -> bool {
    self.atoms.contains(&name.to_ascii_uppercase())
  }

  /// Every advertised atom, sorted.
  pub fn iter(&self) -> impl Iterator<Item = &str> {
    self.atoms.iter().map(String::as_str)
  }

  /// `APPENDLIMIT=<n>` when advertised with a value.
  #[must_use]
  pub fn append_limit(&self) -> Option<u64> {
    self
      .atoms
      .iter()
      .find_map(|atom| atom.strip_prefix("APPENDLIMIT=")?.parse().ok())
  }

  /// `IDLE` (RFC 2177).
  #[must_use]
  pub fn idle(&self) -> bool {
    self.has("IDLE")
  }

  /// `CONDSTORE` (RFC 7162); implied by `QRESYNC`.
  #[must_use]
  pub fn condstore(&self) -> bool {
    self.has("CONDSTORE") || self.has("QRESYNC")
  }

  /// `QRESYNC` (RFC 7162).
  #[must_use]
  pub fn qresync(&self) -> bool {
    self.has("QRESYNC")
  }

  /// `UIDPLUS` (RFC 4315).
  #[must_use]
  pub fn uidplus(&self) -> bool {
    self.has("UIDPLUS")
  }

  /// `MOVE` (RFC 6851).
  #[must_use]
  pub fn move_command(&self) -> bool {
    self.has("MOVE")
  }

  /// `SPECIAL-USE` (RFC 6154).
  #[must_use]
  pub fn special_use(&self) -> bool {
    self.has("SPECIAL-USE")
  }

  /// `ESEARCH` (RFC 4731).
  #[must_use]
  pub fn esearch(&self) -> bool {
    self.has("ESEARCH")
  }

  /// `LITERAL+` (RFC 7888).
  #[must_use]
  pub fn literal_plus(&self) -> bool {
    self.has("LITERAL+")
  }

  /// Gmail's extensions (`X-GM-EXT-1`): `X-GM-MSGID`, `X-GM-THRID`, labels as mailboxes.
  #[must_use]
  pub fn gmail(&self) -> bool {
    self.has("X-GM-EXT-1")
  }
}

/// What a mailbox is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MailboxRole {
  /// `INBOX`.
  Inbox,
  /// Sent messages.
  Sent,
  /// Drafts.
  Drafts,
  /// Deleted messages.
  Trash,
  /// Spam.
  Junk,
  /// Archive (`\Archive` or a mailbox named like one).
  Archive,
  /// Gmail's All Mail (`\All`): every message but Spam and Trash, Inbox included. Never an archive.
  AllMail,
}

impl MailboxRole {
  /// Agent-facing role word (`inbox`, `sent`, `drafts`, `trash`, `junk`, `archive`, `all_mail`).
  #[must_use]
  pub const fn as_str(self) -> &'static str {
    match self {
      Self::Inbox => "inbox",
      Self::Sent => "sent",
      Self::Drafts => "drafts",
      Self::Trash => "trash",
      Self::Junk => "junk",
      Self::Archive => "archive",
      Self::AllMail => "all_mail",
    }
  }

  /// Parses a role word (case-insensitive).
  #[must_use]
  pub fn parse(word: &str) -> Option<Self> {
    [
      Self::Inbox,
      Self::Sent,
      Self::Drafts,
      Self::Trash,
      Self::Junk,
      Self::Archive,
      Self::AllMail,
    ]
    .into_iter()
    .find(|role| role.as_str().eq_ignore_ascii_case(word))
  }

  pub(crate) const fn special_use_attribute(self) -> Option<&'static str> {
    match self {
      Self::Inbox => None,
      Self::Sent => Some("\\Sent"),
      Self::Drafts => Some("\\Drafts"),
      Self::Trash => Some("\\Trash"),
      Self::Junk => Some("\\Junk"),
      Self::Archive => Some("\\Archive"),
      Self::AllMail => Some("\\All"),
    }
  }
}

/// One mailbox from `LIST`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mailbox {
  /// Full path, decoded from modified UTF-7 (`INBOX`, `Work/Clients`, `Itens Enviados`). Pass it
  /// back as is to every call that takes a mailbox.
  pub name: String,
  /// Hierarchy delimiter (`/`, `.`), absent for flat namespaces.
  pub delimiter: Option<String>,
  /// Raw attributes (`\HasNoChildren`, `\Sent`, ...).
  pub attributes: Vec<String>,
  /// Role from SPECIAL-USE attributes, then from well-known names.
  pub role: Option<MailboxRole>,
  /// False for `\Noselect` / `\NonExistent` containers.
  pub selectable: bool,
}

/// What the client already knows about a mailbox, for `SELECT ... (QRESYNC ...)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QresyncState {
  /// UIDVALIDITY seen last time.
  pub uidvalidity: u32,
  /// HIGHESTMODSEQ seen last time.
  pub highestmodseq: u64,
  /// UIDs the client has cached (optional; narrows `VANISHED`). Omitted on the wire when too long.
  pub known_uids: Option<UidSet>,
}

/// Message flags.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Flags {
  /// `\Seen`.
  pub seen: bool,
  /// `\Answered`.
  pub answered: bool,
  /// `\Flagged`.
  pub flagged: bool,
  /// `\Deleted`.
  pub deleted: bool,
  /// `\Draft`.
  pub draft: bool,
  /// Keywords such as `$Forwarded` or `$Junk`, as the server spells them.
  pub keywords: Vec<String>,
}

impl Flags {
  pub(crate) fn from_wire<'a>(flags: impl IntoIterator<Item = &'a str>) -> Self {
    let mut out = Self::default();
    for flag in flags {
      match flag.to_ascii_lowercase().as_str() {
        "\\seen" => out.seen = true,
        "\\answered" => out.answered = true,
        "\\flagged" => out.flagged = true,
        "\\deleted" => out.deleted = true,
        "\\draft" => out.draft = true,
        "\\recent" => {}
        _ => out.keywords.push(flag.to_owned()),
      }
    }
    out
  }
}

/// A flag to add or remove.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Flag {
  /// `\Seen`.
  Seen,
  /// `\Answered`.
  Answered,
  /// `\Flagged`.
  Flagged,
  /// `\Deleted`.
  Deleted,
  /// `\Draft`.
  Draft,
  /// A keyword atom such as `$Forwarded`.
  Keyword(String),
}

impl Flag {
  pub(crate) fn wire(&self) -> &str {
    match self {
      Self::Seen => "\\Seen",
      Self::Answered => "\\Answered",
      Self::Flagged => "\\Flagged",
      Self::Deleted => "\\Deleted",
      Self::Draft => "\\Draft",
      Self::Keyword(keyword) => keyword,
    }
  }
}

/// New flags of one message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlagUpdate {
  /// Message UID.
  pub uid: u32,
  /// Its flags now.
  pub flags: Flags,
  /// Its MODSEQ when CONDSTORE is on.
  pub modseq: Option<u64>,
}

/// Result of `select`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selected {
  /// Mailbox path.
  pub mailbox: String,
  /// UIDVALIDITY; when it differs from the cached value every cached UID is void.
  pub uidvalidity: u32,
  /// Next UID the server will assign.
  pub uidnext: Option<u32>,
  /// HIGHESTMODSEQ; absent without CONDSTORE or when the mailbox reports `NOMODSEQ`.
  pub highestmodseq: Option<u64>,
  /// Messages in the mailbox; `None` when the server did not say.
  pub exists: Option<u32>,
  /// Whether the server opened it read-only.
  pub read_only: bool,
  /// Whether QRESYNC ran: the given UIDVALIDITY matched and `vanished`/`changed_flags` are the
  /// complete delta since the given HIGHESTMODSEQ. When false, reconcile with `uid_list` and
  /// `fetch_flags`.
  pub resynced: bool,
  /// UIDs expunged since the given HIGHESTMODSEQ (QRESYNC only).
  pub vanished: UidSet,
  /// Flags changed since the given HIGHESTMODSEQ (QRESYNC only).
  pub changed_flags: Vec<FlagUpdate>,
}

/// Result of `fetch_flags`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FlagChanges {
  /// Current flags of the messages that matched.
  pub updates: Vec<FlagUpdate>,
  /// UIDs expunged since `changed_since` (only with QRESYNC and `changed_since`).
  pub vanished: UidSet,
}

/// One MIME part from `BODYSTRUCTURE`. Strings are as the server reports them (parameters may
/// still be RFC 2047/2231 encoded); `abridge_mail_content` decodes them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodyPart {
  /// IMAP part path for `fetch_part` (`1`, `1.2`, `2.1`); empty for the multipart root.
  pub part_path: String,
  /// Lower-cased `type/subtype`.
  pub mime_type: String,
  /// Content-Type parameters with lower-cased names.
  pub params: Vec<(String, String)>,
  /// Content-ID.
  pub content_id: Option<String>,
  /// Content-Description.
  pub description: Option<String>,
  /// Lower-cased Content-Transfer-Encoding (`7bit`, `base64`, ...); empty for multiparts.
  pub transfer_encoding: String,
  /// Encoded size in bytes (0 for multiparts).
  pub size: u32,
  /// Line count of text and message parts.
  pub lines: Option<u32>,
  /// Lower-cased disposition (`inline`, `attachment`).
  pub disposition: Option<String>,
  /// Disposition parameters with lower-cased names (`filename`, `filename*`, ...).
  pub disposition_params: Vec<(String, String)>,
  /// Sub-parts of a multipart, or the body of a `message/rfc822` part.
  pub children: Vec<BodyPart>,
}

impl BodyPart {
  /// A Content-Type parameter by lower-case name.
  #[must_use]
  pub fn param(&self, name: &str) -> Option<&str> {
    self
      .params
      .iter()
      .find(|(key, _)| key == name)
      .map(|(_, value)| value.as_str())
  }

  /// The raw file name: disposition `filename`, else Content-Type `name`.
  #[must_use]
  pub fn raw_filename(&self) -> Option<&str> {
    self
      .disposition_params
      .iter()
      .find(|(key, _)| key == "filename")
      .map(|(_, value)| value.as_str())
      .or_else(|| self.param("name"))
  }
}

/// Metadata of one message from `fetch_metadata`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageMetadata {
  /// UID.
  pub uid: u32,
  /// MODSEQ when CONDSTORE is on.
  pub modseq: Option<u64>,
  /// Flags.
  pub flags: Flags,
  /// Whether FLAGS was returned, rather than defaulted for a partial FETCH.
  pub flags_present: bool,
  /// INTERNALDATE as Unix seconds (UTC).
  pub internal_date: Option<i64>,
  /// RFC822.SIZE in bytes.
  pub size: u32,
  /// Raw header lines for the envelope fields (Message-ID, References, Subject, From, ...),
  /// bounded by `MAX_HEADER_BYTES`.
  pub header_bytes: Vec<u8>,
  /// MIME structure; `None` when the server sent one this client could not parse, or when it was not asked for.
  pub structure: Option<BodyPart>,
  /// Gmail's `X-GM-MSGID` (with `X-GM-EXT-1`).
  pub gm_msgid: Option<u64>,
  /// Gmail's `X-GM-THRID` (with `X-GM-EXT-1`).
  pub gm_thrid: Option<u64>,
}

/// One message of a Gmail label's light fetch: enough to attach it to the message already known by its id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GmailEntry {
  /// UID in this mailbox.
  pub uid: u32,
  /// `X-GM-MSGID`.
  pub gm_msgid: u64,
  /// Flags here.
  pub flags: Flags,
  /// MODSEQ when CONDSTORE is on.
  pub modseq: Option<u64>,
}

/// Result of `move_messages`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MoveOutcome {
  /// `(source uid, destination uid)` pairs when the server reported COPYUID.
  pub uid_map: Vec<(u32, u32)>,
  /// UIDVALIDITY of the destination when reported.
  pub destination_uidvalidity: Option<u32>,
  /// False when the server has neither MOVE nor UIDPLUS: the messages were copied and marked
  /// `\Deleted` in the source but not expunged (expunging would remove other deleted messages).
  pub removed_from_source: bool,
}

/// Result of `append`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AppendOutcome {
  /// UID of the new message when the server reported APPENDUID; else find it with
  /// `find_by_message_id`.
  pub uid: Option<u32>,
  /// UIDVALIDITY of the mailbox when reported.
  pub uidvalidity: Option<u32>,
}

/// Result of `status`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MailboxStatus {
  /// Messages.
  pub messages: Option<u32>,
  /// Messages without `\Seen`.
  pub unseen: Option<u32>,
  /// Next UID.
  pub uidnext: Option<u32>,
  /// UIDVALIDITY.
  pub uidvalidity: Option<u32>,
  /// HIGHESTMODSEQ (CONDSTORE only).
  pub highestmodseq: Option<u64>,
}

/// How `idle` ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleOutcome {
  /// The selected mailbox changed (new, expunged, or re-flagged messages).
  Changed,
  /// `max_wait` elapsed with no change.
  Timeout,
  /// The interrupt future completed first.
  Interrupted,
}
