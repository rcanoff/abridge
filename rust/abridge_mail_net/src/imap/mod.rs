//! IMAP client: framing (`conn`), session core and login (`session`), mailbox and message
//! commands (`ops`), multi-message body fetches (`batch`), BODYSTRUCTURE conversion (`structure`),
//! role detection (`role`), modified UTF-7 (`utf7`), and UID sets (`uid_set`). Responses are
//! parsed with `imap-proto`.

mod batch;
mod conn;
mod ops;
mod probe;
mod role;
mod session;
mod structure;
mod types;
mod uid_set;
mod utf7;

pub use batch::{BODY_BATCH_BYTES, BODY_BATCH_MESSAGES, BatchOutcome, FetchedMessage, SectionData, size_batches};
pub use conn::{MAX_NESTING, MAX_RESPONSE_BYTES};
pub use ops::{HEADER_FIELDS, MAX_HEADER_BYTES};
pub use probe::{MAX_PROBED_MAILBOXES, ProbeMethod, ProbedMailbox};
pub use session::ImapSession;
pub use types::{
  AppendOutcome, BodyPart, Capabilities, Flag, FlagChanges, FlagUpdate, Flags, GmailEntry, IdleOutcome, Mailbox,
  MailboxRole, MailboxStatus, MessageMetadata, MoveOutcome, QresyncState, Selected,
};
pub use uid_set::UidSet;
