//! Encrypted local mail cache and search index for one mail account (SQLCipher + FTS5, blocking `rusqlite`).
//!
//! One [`Store`] is one account's database. Everything (envelopes, bodies, attachments, the FTS5 index, sync state,
//! the outbox) lives inside the encrypted file; SQLCipher also encrypts its WAL. Temp storage is in memory.
//!
//! Module map:
//! - `store`: [`Store::open`] (open/create, raw-key pragma, `cipher_memory_security`, `secure_delete`, WAL, checks
//!   that SQLCipher and FTS5 are present), [`Store::destroy`].
//! - `files`: `0700` directory, `0600` files, Time Machine exclusion (`com.apple.metadata:com_apple_backup_excludeItem`)
//!   on the directory, database, `-wal`, and `-shm`.
//! - `key`: [`DatabaseKey`], a zeroizing 32-byte key with a redacting `Debug`.
//! - `schema`: migrations tracked by `PRAGMA user_version`.
//! - `model`: the plain types of the API (no dependency on the other mail crates).
//! - `write`: transaction-scoped writes ([`Store::sync_mailboxes`], [`Store::apply_delta`], [`Store::set_body`], …).
//! - `threading`: thread assignment by `References`/`In-Reply-To`, then subject + participant fallback.
//! - `fts`: the `message_fts` index kept in sync by every write, and query term building.
//! - `read`: mailbox, thread, message, attachment, body-fetch, and status queries.
//! - `search`: FTS/structured candidate search returning the fields a fuzzy re-ranker needs.
//! - `ident`: agent-facing identifiers (`<account>.m<n>`, `.t<n>`, `.f<n>`).
//! - `subject`: subject normalization used by threading.
//!
//! Identity: a message row is keyed by its `Message-ID` (or a content hash without one); its locations are
//! `(mailbox, uid)` rows, so moving a message keeps its row id and identifier. A message that loses its last location
//! is kept as an orphan until [`Store::purge_orphans`], so a move seen as "vanished here, new there" keeps it too.

mod bodies;
mod error;
mod files;
mod fts;
mod ident;
mod key;
mod model;
mod read;
mod rows;
mod schema;
mod search;
mod store;
mod subject;
mod thread_list;
mod threading;
mod write;

pub use bodies::BodyWrite;
pub use error::{StoreError, StoreResult};
pub use files::{BACKUP_EXCLUDE_XATTR, DIR_MODE, FILE_MODE};
pub use fts::MAX_QUERY_TERMS;
pub use ident::{ACCOUNT_IDENTIFIER_LEN, Identifier, IdentifierKind, is_account_identifier};
pub use key::{DatabaseKey, KEY_LEN};
pub use model::{
  Address, Attachment, AttachmentInfo, AttachmentInput, AttachmentLike, BodyFetchTarget, BodyInput, BodySource,
  BodyState, CandidateAttachment, DeltaOutcome, Envelope, FlagChange, FlagEdit, Flags, KnownLocation, Location,
  MAX_PAGE_LIMIT, Mailbox, MailboxInput, MailboxRole, MessageDetail, NewMessage, PendingOperation, SearchCandidate,
  SearchQuery, StoreStats, StoredBody, SyncDelta, THREAD_PARTICIPANT_LIMIT, TermMatch, ThreadDetail, ThreadListQuery,
  ThreadPage, ThreadSummary,
};
pub use schema::SCHEMA_VERSION;
pub use store::{BUSY_TIMEOUT, Store};
pub use subject::{NormalizedSubject, normalize_subject};
pub use threading::SUBJECT_THREAD_WINDOW_SECS;
pub use write::{DraftClaim, LocationMove};

#[cfg(test)]
mod plan_tests;
