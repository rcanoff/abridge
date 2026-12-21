//! Cached lookups shared by the on-demand paths: a message's detail and the server location to act on.

use abridge_mail_net::imap::BodyPart;
use abridge_mail_store::{Location, MailboxRole, MessageDetail, Store, StoreError};

use crate::mail::account::MailAccount;
use crate::mail::error::{MailError, MailResult};

impl MailAccount {
  /// Runs `read` on the account's reader connection.
  pub(crate) fn read<T>(&self, read: impl FnOnce(&Store) -> Result<T, StoreError>) -> MailResult<T> {
    self.cache.read(read).map_err(|error| error.to_mail())
  }

  /// A cached message, or `message_not_found`.
  pub(crate) fn message_detail(&self, message_id: i64) -> MailResult<MessageDetail> {
    self
      .read(|store| store.message(message_id))?
      .ok_or_else(|| MailError::message_not_found(self.identifier(), message_id))
  }

  /// A cached message that still has a live location on the server; one whose last location is gone (a deleted
  /// draft, mail expunged elsewhere) is `message_not_found`, even while its row waits for the orphan purge.
  pub(crate) fn readable_message(&self, message_id: i64) -> MailResult<MessageDetail> {
    let detail = self.message_detail(message_id)?;
    if detail.locations.iter().any(|location| !location.flags.deleted) {
      Ok(detail)
    } else {
      Err(MailError::message_gone(self.identifier(), message_id))
    }
  }
}

/// The location to read or change: not marked deleted, inbox first, else the first one.
pub(crate) fn primary_location(detail: &MessageDetail) -> MailResult<&Location> {
  detail
    .locations
    .iter()
    .filter(|location| !location.flags.deleted)
    .min_by_key(|location| location.mailbox_role != Some(MailboxRole::Inbox))
    .or_else(|| detail.locations.first())
    .ok_or_else(MailError::not_on_server)
}

/// A draft flag can outlive a move to Trash. Never fall back to another mailbox or guess between versions.
pub(super) fn draft_location(detail: &MessageDetail) -> MailResult<&Location> {
  let mut drafts = detail
    .locations
    .iter()
    .filter(|location| location.mailbox_role == Some(MailboxRole::Drafts) && !location.flags.deleted);
  match (drafts.next(), drafts.next()) {
    (Some(location), None) if location.uidvalidity.is_some() => Ok(location),
    (None, _) => Err(MailError::new(
      "not_a_draft",
      "that message is not in Drafts; pass a current draft identifier. Nothing was changed or sent",
    )),
    _ => Err(MailError::new(
      "draft_changed",
      "the draft version is unclear; check Drafts and review the current message. Nothing was changed or sent",
    )),
  }
}

/// The part at `path` in a BODYSTRUCTURE tree.
pub(crate) fn find_part<'a>(part: &'a BodyPart, path: &str) -> Option<&'a BodyPart> {
  if part.part_path == path {
    return Some(part);
  }
  part.children.iter().find_map(|child| find_part(child, path))
}
