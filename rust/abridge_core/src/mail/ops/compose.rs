//! Drafts: appended to the server's Drafts mailbox (created when the account has none) and removed from it.

use std::sync::Arc;

use abridge_mail_net::MailNetError;
use abridge_mail_net::imap::{Flag, UidSet};
use abridge_mail_store::{Location, MailboxRole};

use super::locate::draft_location;
use super::{select_location, session};
use crate::mail::account::MailAccount;
use crate::mail::error::{MailError, MailResult};
use crate::mail::transport::Session;

/// A message stored in a mailbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SavedMessage {
  /// Cache row id (`<account>.m<n>`); `None` when the server reported no UID and the message was not found by its
  /// Message-ID (the next sync adds it).
  pub(crate) message_id: Option<i64>,
  pub(crate) mailbox_path: String,
  pub(crate) uid: Option<u32>,
}

/// Recheck the live role as well as UIDVALIDITY: the cached path could now name an ordinary folder.
pub(super) async fn select_draft(session: &mut Session, location: &Location) -> MailResult<()> {
  require_drafts_role(session, &location.mailbox_path).await?;
  select_location(session, location).await?;
  Ok(())
}

async fn require_drafts_role(session: &mut Session, path: &str) -> MailResult<()> {
  let listed = session.list_mailboxes().await.map_err(|error| MailError::net(&error))?;
  if !listed
    .iter()
    .any(|mailbox| mailbox.name == path && mailbox.role == Some(abridge_mail_net::imap::MailboxRole::Drafts))
  {
    return Err(MailError::new(
      "not_a_draft",
      "that mailbox is no longer Drafts; check the current draft. Nothing was changed or sent",
    ));
  }
  Ok(())
}

/// An IMAP command can succeed for a UID that vanished, or one still present with `\Deleted`.
pub(super) async fn require_live_uid(session: &mut Session, uid: u32) -> MailResult<()> {
  let flags = session
    .fetch_flags(&UidSet::single(uid), None)
    .await
    .map_err(|error| MailError::net(&error))?;
  if flags
    .updates
    .iter()
    .rev()
    .find(|update| update.uid == uid)
    .is_some_and(|update| !update.flags.deleted)
  {
    Ok(())
  } else {
    Err(MailError::not_on_server())
  }
}

impl MailAccount {
  /// Appends a composed draft (`Purpose::Draft` bytes) to Drafts.
  pub(crate) fn save_draft(self: &Arc<Self>, message: &[u8]) -> MailResult<SavedMessage> {
    self.require_write()?;
    self.block_on(async {
      let mut guard = self.connected_session().await?;
      let session = session(&mut guard)?;
      let drafts = self.role_mailbox(session, MailboxRole::Drafts).await?;
      require_drafts_role(session, &drafts.path).await?;
      let (saved, _) = self
        .file_message(session, &drafts, message, &[Flag::Seen, Flag::Draft], false)
        .await?;
      if let Some(id) = saved.message_id {
        self
          .cache
          .write(|store| store.remember_draft(id, message))
          .map_err(|error| MailError::new(
            error.to_mail().code,
            "the draft was saved but its version could not be recorded. Check Drafts before creating another; nothing was sent",
          ))?;
      }
      Ok(saved)
    })
  }

  /// Removes a draft from Drafts.
  pub(crate) fn delete_draft(self: &Arc<Self>, message_id: i64) -> MailResult<()> {
    self.require_write()?;
    let _draft = self.guard_message(message_id)?;
    let detail = self.message_detail(message_id)?;
    let location = draft_location(&detail)?;
    self.block_on(async {
      let mut guard = self.connected_session().await?;
      let session = session(&mut guard)?;
      select_draft(session, location).await?;
      self.remove_draft(session, location.mailbox_id, location.uid).await
    })
  }

  /// Expunges a draft (UIDPLUS), else moves it to Trash, else marks it deleted; then updates the cache.
  pub(super) async fn remove_draft(&self, session: &mut Session, mailbox_id: i64, uid: u32) -> MailResult<()> {
    require_live_uid(session, uid).await?;
    let uids = UidSet::single(uid);
    let net = |error: MailNetError| MailError::net_write(&error);
    if session.capabilities().uidplus() {
      session.expunge_messages(&uids).await.map_err(net)?;
    } else if let Some(trash) = self.read(|store| store.mailbox_by_role(MailboxRole::Trash))? {
      session.move_messages(&uids, &trash.path).await.map_err(net)?;
    } else {
      session.store_flags(&uids, &[Flag::Deleted], &[]).await.map_err(net)?;
    }
    let gmail = self.is_gmail();
    self
      .cache
      .write(|store| {
        let message = store.message_at(mailbox_id, uid)?;
        store.remove_locations(mailbox_id, &[uid])?;
        // Gmail deletes an expunged draft everywhere, All Mail included.
        if gmail
          && let Some(message) = message
          && let Some(detail) = store.message(message)?
        {
          for location in detail.locations {
            store.remove_locations(location.mailbox_id, &[location.uid])?;
          }
        }
        Ok(())
      })
      .map_err(|error| error.to_mail())
  }
}
