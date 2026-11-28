//! Drafts: appended to the server's Drafts mailbox (created when the account has none) and removed from it.

use std::sync::Arc;

use abridge_mail_net::MailNetError;
use abridge_mail_net::imap::{Flag, UidSet};
use abridge_mail_store::MailboxRole;

use super::locate::location_with_role;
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

impl MailAccount {
  /// Appends a composed draft (`Purpose::Draft` bytes) to Drafts.
  pub(crate) fn save_draft(self: &Arc<Self>, message: &[u8]) -> MailResult<SavedMessage> {
    self.require_write()?;
    self.block_on(async {
      let mut guard = self.connected_session().await?;
      let session = session(&mut guard)?;
      let drafts = self.role_mailbox(session, MailboxRole::Drafts).await?;
      self
        .file_message(session, &drafts, message, &[Flag::Seen, Flag::Draft], false)
        .await
        .map(|(saved, _)| saved)
    })
  }

  /// Removes a draft from Drafts.
  pub(crate) fn delete_draft(self: &Arc<Self>, message_id: i64) -> MailResult<()> {
    self.require_write()?;
    let detail = self.message_detail(message_id)?;
    let location = location_with_role(&detail, MailboxRole::Drafts)?.clone();
    if location.mailbox_role != Some(MailboxRole::Drafts) && !detail.flags.draft {
      return Err(MailError::new(
        "not_a_draft",
        "that message is not a draft; use mail_delete_messages for other mail. Nothing was changed",
      ));
    }
    self.block_on(async {
      let mut guard = self.connected_session().await?;
      let session = session(&mut guard)?;
      select_location(session, &location).await?;
      self.remove_draft(session, location.mailbox_id, location.uid).await
    })
  }

  /// Expunges a draft (UIDPLUS), else moves it to Trash, else marks it deleted; then updates the cache.
  pub(super) async fn remove_draft(&self, session: &mut Session, mailbox_id: i64, uid: u32) -> MailResult<()> {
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
