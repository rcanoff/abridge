//! Plain data types crossing the store's API. They depend on no other mail crate.

/// Most rows a single list or search call returns.
pub const MAX_PAGE_LIMIT: usize = 500;

/// A mailbox role, as the agent-facing role words name them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MailboxRole {
  /// `inbox`
  Inbox,
  /// `sent`
  Sent,
  /// `drafts`
  Drafts,
  /// `trash`
  Trash,
  /// `junk`
  Junk,
  /// `archive`
  Archive,
  /// `all_mail`: Gmail's All Mail (`\All`), every message but Spam and Trash, Inbox included.
  AllMail,
}

impl MailboxRole {
  /// Every role, in display order.
  pub const ALL: [Self; 7] = [
    Self::Inbox,
    Self::Sent,
    Self::Drafts,
    Self::Trash,
    Self::Junk,
    Self::Archive,
    Self::AllMail,
  ];

  /// The role word (`inbox`, `sent`, …).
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

  /// Parses a role word, case-insensitively.
  #[must_use]
  pub fn parse(word: &str) -> Option<Self> {
    Self::ALL
      .into_iter()
      .find(|role| role.as_str().eq_ignore_ascii_case(word))
  }
}

/// A mailbox as the server lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MailboxInput {
  /// Path as the server names it (`INBOX`, `Work/Clients`).
  pub path: String,
  /// Hierarchy delimiter, when the server has one.
  pub delimiter: Option<String>,
  /// Role from `SPECIAL-USE` or name heuristics.
  pub role: Option<MailboxRole>,
  /// Raw `LIST` attributes (`\HasNoChildren`, `\Noselect`, …).
  pub attributes: Vec<String>,
}

/// A stored mailbox with its sync state and local counts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mailbox {
  /// Row id.
  pub id: i64,
  /// Server path.
  pub path: String,
  /// Hierarchy delimiter.
  pub delimiter: Option<String>,
  /// Role.
  pub role: Option<MailboxRole>,
  /// Raw `LIST` attributes.
  pub attributes: Vec<String>,
  /// Last `UIDVALIDITY` applied.
  pub uidvalidity: Option<u32>,
  /// Last `UIDNEXT` applied.
  pub uidnext: Option<u32>,
  /// Last `HIGHESTMODSEQ` applied (cleared on a `UIDVALIDITY` reset).
  pub highestmodseq: Option<u64>,
  /// Message count the server reported on the last select.
  pub server_exists: Option<u32>,
  /// Unix seconds (UTC) of the last delta applied.
  pub last_sync_utc: Option<i64>,
  /// Cached messages located here, excluding `\Deleted`.
  pub total: u64,
  /// Cached unread messages located here, excluding `\Deleted`.
  pub unread: u64,
}

/// IMAP system flags of one location.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Flags {
  /// `\Seen`
  pub seen: bool,
  /// `\Flagged`
  pub flagged: bool,
  /// `\Answered`
  pub answered: bool,
  /// `\Draft`
  pub draft: bool,
  /// `\Deleted`
  pub deleted: bool,
}

/// A partial flag change: `None` leaves a flag as it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FlagEdit {
  /// `\Seen`
  pub seen: Option<bool>,
  /// `\Flagged`
  pub flagged: Option<bool>,
  /// `\Answered`
  pub answered: Option<bool>,
  /// `\Draft`
  pub draft: Option<bool>,
  /// `\Deleted`
  pub deleted: Option<bool>,
}

impl FlagEdit {
  /// Applies the edit to a flag set.
  #[must_use]
  pub fn apply(self, flags: Flags) -> Flags {
    Flags {
      seen: self.seen.unwrap_or(flags.seen),
      flagged: self.flagged.unwrap_or(flags.flagged),
      answered: self.answered.unwrap_or(flags.answered),
      draft: self.draft.unwrap_or(flags.draft),
      deleted: self.deleted.unwrap_or(flags.deleted),
    }
  }
}

/// A mailbox participant.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Address {
  /// Display name, when present.
  pub name: Option<String>,
  /// Email address.
  pub address: String,
}

/// Header fields the store keeps for a message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Envelope {
  /// `Message-ID` (angle brackets optional; the store trims them).
  pub message_id: Option<String>,
  /// First `In-Reply-To` id.
  pub in_reply_to: Option<String>,
  /// `References` ids, oldest first.
  pub references: Vec<String>,
  /// Decoded subject.
  pub subject: String,
  /// `Date` as Unix seconds (UTC); fall back to the internal date when the header is missing.
  pub date: i64,
  /// `From`.
  pub from: Vec<Address>,
  /// `To`.
  pub to: Vec<Address>,
  /// `Cc`.
  pub cc: Vec<Address>,
  /// `Bcc`.
  pub bcc: Vec<Address>,
  /// `Reply-To`.
  pub reply_to: Vec<Address>,
  /// `List-Id`.
  pub list_id: Option<String>,
  /// `List-Unsubscribe`.
  pub list_unsubscribe: Option<String>,
  /// Whether the structure shows attachments (refined by [`BodyInput`]).
  pub has_attachments: bool,
}

/// A message the server reported in a mailbox.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewMessage {
  /// UID in the mailbox.
  pub uid: u32,
  /// `MODSEQ`, when `CONDSTORE` is on.
  pub modseq: Option<u64>,
  /// Flags.
  pub flags: Flags,
  /// `INTERNALDATE` as Unix seconds (UTC).
  pub internal_date: Option<i64>,
  /// `RFC822.SIZE`.
  pub size: Option<u64>,
  /// Header fields.
  pub envelope: Envelope,
  /// Gmail's `X-GM-MSGID`: the message's identity on Gmail (the same in every label), instead of its Message-ID.
  pub gm_msgid: Option<u64>,
  /// Gmail's `X-GM-THRID`: Gmail's conversation, used as the thread instead of header threading.
  pub gm_thrid: Option<u64>,
}

/// A location of a message already cached under another mailbox, reported by its Gmail id (`X-GM-MSGID`) without
/// headers: the light sync of a Gmail label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KnownLocation {
  /// UID in the mailbox.
  pub uid: u32,
  /// `MODSEQ`, when known.
  pub modseq: Option<u64>,
  /// Flags.
  pub flags: Flags,
  /// `X-GM-MSGID`.
  pub gm_msgid: u64,
}

/// New flags for a known UID.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlagChange {
  /// UID in the mailbox.
  pub uid: u32,
  /// `MODSEQ`, when known.
  pub modseq: Option<u64>,
  /// The full flag set now on the server.
  pub flags: Flags,
}

/// One mailbox's changes from a sync pass, applied in one transaction.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncDelta {
  /// `UIDVALIDITY` of this select. A value different from the stored one drops every location in the mailbox first.
  pub uidvalidity: u32,
  /// `UIDNEXT`, when reported.
  pub uidnext: Option<u32>,
  /// `HIGHESTMODSEQ`, when reported; store it only once the delta is complete.
  pub highestmodseq: Option<u64>,
  /// `EXISTS`, when reported.
  pub exists: Option<u32>,
  /// Messages to add (a known UID only updates its flags).
  pub new_messages: Vec<NewMessage>,
  /// Flag changes for known UIDs (unknown UIDs are ignored).
  pub flag_changes: Vec<FlagChange>,
  /// UIDs gone from the mailbox (`VANISHED` or expunge).
  pub vanished: Vec<u32>,
  /// Every UID the mailbox holds now, for reconciliation without `QRESYNC`: local UIDs missing here are removed.
  pub all_uids: Option<Vec<u32>>,
}

/// What applying a delta did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeltaOutcome {
  /// `true` when `UIDVALIDITY` changed and the mailbox's locations were dropped.
  pub uidvalidity_reset: bool,
  /// `(uid, message row id)` for each entry of `new_messages`, in order.
  pub messages: Vec<(u32, i64)>,
  /// Message rows created (not matched to a known message by identity).
  pub created: usize,
  /// Locations removed.
  pub removed: usize,
  /// Locations whose flags changed.
  pub flags_updated: usize,
}

/// How much of a message's content is cached.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BodyState {
  /// Only the envelope.
  Missing,
  /// Text parts; attachments fetched on demand.
  Text,
  /// The whole message was fetched and parsed.
  Full,
  /// Fetching or parsing failed; skipped by [`crate::Store::messages_needing_body`].
  Failed,
}

impl BodyState {
  pub(crate) const fn to_db(self) -> i64 {
    match self {
      Self::Missing => 0,
      Self::Text => 1,
      Self::Full => 2,
      Self::Failed => 3,
    }
  }

  pub(crate) const fn from_db(value: i64) -> Self {
    match value {
      1 => Self::Text,
      2 => Self::Full,
      3 => Self::Failed,
      _ => Self::Missing,
    }
  }
}

/// Which part the body came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BodySource {
  /// HTML converted to Markdown.
  Html,
  /// The plain text part.
  Plain,
}

impl BodySource {
  pub(crate) const fn as_str(self) -> &'static str {
    match self {
      Self::Html => "html",
      Self::Plain => "plain",
    }
  }

  pub(crate) fn parse(value: &str) -> Option<Self> {
    match value {
      "html" => Some(Self::Html),
      "plain" => Some(Self::Plain),
      _ => None,
    }
  }
}

/// A parsed body to cache.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BodyInput {
  /// [`BodyState::Text`] or [`BodyState::Full`].
  pub state: BodyState,
  /// New text as Markdown.
  pub markdown: String,
  /// Quoted history, hidden by default.
  pub quoted_markdown: Option<String>,
  /// Signature block.
  pub signature: Option<String>,
  /// Source part.
  pub source: BodySource,
  /// Short preview.
  pub snippet: Option<String>,
  /// The message's attachments; parts already stored keep their row id and cached bytes/text unless replaced.
  pub attachments: Vec<AttachmentInput>,
}

/// An attachment part of a parsed message.
#[derive(Clone, PartialEq, Eq)]
pub struct AttachmentInput {
  /// MIME part path (`2`, `1.3`).
  pub part_path: String,
  /// File name.
  pub filename: Option<String>,
  /// MIME type.
  pub mime_type: String,
  /// Decoded size in bytes.
  pub size: Option<u64>,
  /// `Content-ID` without angle brackets.
  pub content_id: Option<String>,
  /// `Content-Disposition: inline` or a referenced cid part.
  pub inline: bool,
  /// Decoded bytes, when fetched with the message.
  pub bytes: Option<Vec<u8>>,
  /// Extracted text, when already converted.
  pub extracted_text: Option<String>,
}

impl std::fmt::Debug for AttachmentInput {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("AttachmentInput")
      .field("part_path", &self.part_path)
      .field("mime_type", &self.mime_type)
      .field("size", &self.size)
      .field("inline", &self.inline)
      .field("bytes", &self.bytes.as_ref().map(Vec::len))
      .field("has_text", &self.extracted_text.is_some())
      .finish_non_exhaustive()
  }
}

/// One place a message is stored on the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
  /// Mailbox row id.
  pub mailbox_id: i64,
  /// Mailbox path.
  pub mailbox_path: String,
  /// Mailbox role.
  pub mailbox_role: Option<MailboxRole>,
  /// Mailbox `UIDVALIDITY` the UID belongs to.
  pub uidvalidity: Option<u32>,
  /// UID.
  pub uid: u32,
  /// `MODSEQ`.
  pub modseq: Option<u64>,
  /// Flags here.
  pub flags: Flags,
}

/// Attachment metadata (no bytes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttachmentInfo {
  /// Row id (`<account>.f<id>`).
  pub id: i64,
  /// Owning message row id.
  pub message_id: i64,
  /// MIME part path.
  pub part_path: String,
  /// File name.
  pub filename: Option<String>,
  /// MIME type.
  pub mime_type: String,
  /// Decoded size.
  pub size: Option<u64>,
  /// `Content-ID`.
  pub content_id: Option<String>,
  /// Inline part.
  pub inline: bool,
  /// Bytes are cached.
  pub has_bytes: bool,
  /// Extracted text is cached.
  pub has_text: bool,
}

/// An attachment with its cached content.
#[derive(Clone, PartialEq, Eq)]
pub struct Attachment {
  /// Metadata.
  pub info: AttachmentInfo,
  /// Decoded bytes, once fetched.
  pub bytes: Option<Vec<u8>>,
  /// Extracted text, once converted.
  pub extracted_text: Option<String>,
}

impl std::fmt::Debug for Attachment {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("Attachment")
      .field("info", &self.info)
      .field("bytes", &self.bytes.as_ref().map(Vec::len))
      .field("text_chars", &self.extracted_text.as_ref().map(String::len))
      .finish()
  }
}

/// A cached body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredBody {
  /// New text as Markdown.
  pub markdown: String,
  /// Quoted history.
  pub quoted_markdown: Option<String>,
  /// Signature.
  pub signature: Option<String>,
  /// Source part.
  pub source: Option<BodySource>,
}

/// One message in full.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageDetail {
  /// Row id (`<account>.m<id>`), stable across moves.
  pub id: i64,
  /// Thread row id.
  pub thread_id: i64,
  /// Header fields (`message_id` without angle brackets).
  pub envelope: Envelope,
  /// `INTERNALDATE` of the first location seen.
  pub internal_date: Option<i64>,
  /// Size in bytes.
  pub size: Option<u64>,
  /// Preview.
  pub snippet: Option<String>,
  /// Content state.
  pub body_state: BodyState,
  /// Body, when cached.
  pub body: Option<StoredBody>,
  /// Merged flags: `seen` when every location is seen, others when any location has them.
  pub flags: Flags,
  /// Where the message is.
  pub locations: Vec<Location>,
  /// Attachments in part order.
  pub attachments: Vec<AttachmentInfo>,
}

/// A thread row in a mailbox listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadSummary {
  /// Thread row id (`<account>.t<id>`).
  pub id: i64,
  /// Subject of the thread's first message.
  pub subject: String,
  /// Newest message date in the listed mailbox (or the whole thread for [`crate::Store::thread`]).
  pub last_date: i64,
  /// Messages in the listed mailbox.
  pub message_count: u64,
  /// Unread messages in the listed mailbox.
  pub unread_count: u64,
  /// Flagged messages in the listed mailbox.
  pub flagged_count: u64,
  /// Messages in the whole thread.
  pub thread_message_count: u64,
  /// Any message of the thread has attachments.
  pub has_attachments: bool,
  /// Distinct senders, newest first, at most [`THREAD_PARTICIPANT_LIMIT`].
  pub participants: Vec<Address>,
  /// Newest message row id in the thread.
  pub latest_message_id: i64,
  /// Newest message's preview.
  pub latest_snippet: Option<String>,
}

/// Most senders a [`ThreadSummary`] lists.
pub const THREAD_PARTICIPANT_LIMIT: usize = 6;

/// Thread listing request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThreadListQuery {
  /// Mailbox row ids; a thread is listed when it has messages in any of them. Empty lists nothing.
  pub mailbox_ids: Vec<i64>,
  /// Only threads with unread messages in those mailboxes.
  pub unread_only: bool,
  /// Only threads whose newest message in those mailboxes is at or after this (Unix seconds).
  pub after: Option<i64>,
  /// Only threads whose newest message in those mailboxes is before this (Unix seconds).
  pub before: Option<i64>,
  /// Only threads with at least this many messages in the whole thread.
  pub min_message_count: Option<u64>,
  /// Leave out threads with any message in one of these mailboxes (Gmail's archive: All Mail minus INBOX).
  pub absent_from_mailbox_ids: Vec<i64>,
  /// Page size (capped at [`MAX_PAGE_LIMIT`]).
  pub limit: usize,
  /// Rows to skip.
  pub offset: usize,
}

/// A page of threads, newest first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadPage {
  /// Threads on this page.
  pub threads: Vec<ThreadSummary>,
  /// Threads matching the query in total.
  pub total: u64,
}

/// A thread with its messages, oldest first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadDetail {
  /// Summary over the whole thread.
  pub summary: ThreadSummary,
  /// Messages, oldest first.
  pub messages: Vec<MessageDetail>,
}

/// A message whose body the sync engine should fetch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BodyFetchTarget {
  /// Message row id.
  pub message_id: i64,
  /// Mailbox to fetch from.
  pub mailbox_id: i64,
  /// Its path.
  pub mailbox_path: String,
  /// UID there.
  pub uid: u32,
  /// `UIDVALIDITY` the UID belongs to.
  pub uidvalidity: Option<u32>,
  /// Size, when known.
  pub size: Option<u64>,
  /// Message date.
  pub date: i64,
}

/// How text terms combine in a search.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TermMatch {
  /// Every term must match (prefix match per term).
  #[default]
  All,
  /// Any term may match (wider recall for a fuzzy re-ranker).
  Any,
}

/// Candidate search request. An empty `text` with no `from`/`to` runs on structured filters alone, newest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchQuery {
  /// Free text: words match as prefixes; a double-quoted segment is one phrase.
  pub text: String,
  /// How terms combine.
  pub term_match: TermMatch,
  /// Only messages with a location in one of these mailboxes (empty: any).
  pub mailbox_ids: Vec<i64>,
  /// Ignore locations in these mailboxes (for example Trash and Junk).
  pub exclude_mailbox_ids: Vec<i64>,
  /// Leave out messages with a live location in any of these mailboxes (Gmail's archive: All Mail minus INBOX).
  pub absent_from_mailbox_ids: Vec<i64>,
  /// Sender name/address words.
  pub from: Option<String>,
  /// Recipient (`To`/`Cc`/`Bcc`) name/address words.
  pub to: Option<String>,
  /// `date >= after` (Unix seconds).
  pub after: Option<i64>,
  /// `date < before` (Unix seconds).
  pub before: Option<i64>,
  /// `Some(true)`: unread; `Some(false)`: read.
  pub unread: Option<bool>,
  /// Flagged state.
  pub flagged: Option<bool>,
  /// Attachment presence.
  pub has_attachment: Option<bool>,
  /// Only messages with a non-inline attachment whose MIME type starts with one of `mime_prefixes` or whose file
  /// name ends in `.<extension>` for one of `extensions` (both empty: any non-inline attachment). A coarse
  /// pre-filter; callers refine it.
  pub attachment_like: Option<AttachmentLike>,
  /// Most candidates (capped at [`MAX_PAGE_LIMIT`]).
  pub limit: usize,
  /// With `text`: keep the newest matching candidates (date order) instead of the best full-text ranks, for a
  /// newest-first page.
  pub newest_first: bool,
  /// Candidates to skip, for walking every match page by page (with `newest_first` or without `text`, the order is
  /// stable: newest first).
  pub offset: usize,
  /// Words (prefix) or a quoted phrase that must appear in the subject.
  pub subject: Option<String>,
}

/// A coarse attachment type filter (see [`SearchQuery::attachment_like`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AttachmentLike {
  /// Lowercase MIME type prefixes (`image/`, `application/pdf`).
  pub mime_prefixes: Vec<String>,
  /// Lowercase file name extensions without the dot (`pdf`).
  pub extensions: Vec<String>,
}

/// Attachment text a re-ranker can match, with what a result card shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CandidateAttachment {
  /// Attachment row id.
  pub id: i64,
  /// MIME part path.
  pub part_path: String,
  /// File name.
  pub filename: Option<String>,
  /// MIME type.
  pub mime_type: String,
  /// Decoded size in bytes (estimated until the bytes are cached).
  pub size: Option<u64>,
  /// Shown inside the body rather than as a file.
  pub inline: bool,
  /// Extracted text, when cached.
  pub extracted_text: Option<String>,
}

/// A search candidate with every indexed text field and the structured columns.
#[derive(Clone, Debug, PartialEq)]
pub struct SearchCandidate {
  /// Message row id.
  pub message_id: i64,
  /// Thread row id.
  pub thread_id: i64,
  /// FTS5 bm25 rank (lower is better); `None` for structured-only queries.
  pub rank: Option<f64>,
  /// Message date.
  pub date: i64,
  /// Subject.
  pub subject: String,
  /// `From`.
  pub from: Vec<Address>,
  /// `To`.
  pub to: Vec<Address>,
  /// `Cc`.
  pub cc: Vec<Address>,
  /// `Bcc`.
  pub bcc: Vec<Address>,
  /// Preview.
  pub snippet: Option<String>,
  /// Body Markdown, when cached.
  pub body_markdown: Option<String>,
  /// Attachments with names and text.
  pub attachments: Vec<CandidateAttachment>,
  /// Merged flags.
  pub flags: Flags,
  /// Attachment presence.
  pub has_attachments: bool,
  /// Mailbox row ids holding the message.
  pub mailbox_ids: Vec<i64>,
}

/// A queued local operation (outbox) for the sync engine.
#[derive(Clone, PartialEq, Eq)]
pub struct PendingOperation {
  /// Row id.
  pub id: i64,
  /// Caller-defined kind (`append_draft`, `store_flags`, …).
  pub kind: String,
  /// Caller-encoded payload.
  pub payload: Vec<u8>,
  /// Unix seconds when queued.
  pub created_at: i64,
  /// Attempts so far.
  pub attempts: u32,
  /// Last failure's message.
  pub last_error: Option<String>,
  /// Unix seconds before which it should not be retried.
  pub next_attempt_at: i64,
}

impl std::fmt::Debug for PendingOperation {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("PendingOperation")
      .field("id", &self.id)
      .field("kind", &self.kind)
      .field("payload_len", &self.payload.len())
      .field("attempts", &self.attempts)
      .field("next_attempt_at", &self.next_attempt_at)
      .finish_non_exhaustive()
  }
}

/// Whole-store counts for status reporting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StoreStats {
  /// Messages with at least one location.
  pub message_count: u64,
  /// Of those, messages whose body is cached and indexed.
  pub indexed_count: u64,
  /// Threads.
  pub thread_count: u64,
  /// Attachments.
  pub attachment_count: u64,
}
