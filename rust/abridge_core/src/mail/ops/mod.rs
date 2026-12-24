//! What tool calls use, on one account. Every public method here blocks: call it from a blocking thread (tool calls
//! already run in `spawn_blocking`), never from async code. Reads come from the cache; what the cache lacks is
//! fetched through the account's own on-demand session and cached. Writes go to the server first, then the cache is
//! updated from the server's answer.
//!
//! - `read`: cached reads, [`MailAccount::ensure_body`], [`MailAccount::fetch_attachment`],
//!   [`MailAccount::fetch_raw`].
//! - `write`: [`MailAccount::set_flags`] and batch outcomes; `moves`: [`MailAccount::move_messages`],
//!   [`MailAccount::trash_messages`].
//! - `compose`: [`MailAccount::save_draft`], [`MailAccount::delete_draft`]; `send`: [`MailAccount::send_message`],
//!   [`MailAccount::send_draft`]; `filing`: storing written messages in Drafts/Sent and the cache.

pub(crate) mod approval;
pub(crate) mod compose;
pub(crate) mod draft_review;
mod filing;
pub(crate) mod locate;
mod moves;
pub(crate) mod prefetch;
mod read;
pub(crate) mod send;
pub(crate) mod write;

use abridge_mail_net::MailNetError;
use abridge_mail_store::Location;

use super::account::MailAccount;
use super::error::{MailError, MailResult};
use super::sync::{SyncError, cancelled};
use super::transport::Session;

impl MailAccount {
  /// Runs `work` on the server runtime from a blocking thread; shutdown interrupts it.
  pub(crate) fn block_on<T>(&self, work: impl Future<Output = MailResult<T>>) -> MailResult<T> {
    if self.is_cancelled() {
      return Err(MailError::shutting_down());
    }
    let cancel = self.cancel.clone();
    self.runtime.block_on(async move {
      tokio::select! {
        result = work => result,
        () = cancelled(cancel) => Err(MailError::shutting_down()),
      }
    })
  }

  /// The on-demand session, connected (or reconnected) when needed.
  pub(crate) async fn connected_session(&self) -> MailResult<tokio::sync::MutexGuard<'_, Option<Session>>> {
    let mut guard = self.ops_session.lock().await;
    // After the wait: the previous holder's login may have been rejected.
    if self.auth_failed() {
      return Err(MailError::auth_failed());
    }
    if guard.as_ref().is_none_or(|session| !session.is_usable()) {
      *guard = None;
      match self.transport.connect(&self.settings).await {
        Ok(session) => {
          self.note_gmail(session.capabilities().gmail());
          *guard = Some(session);
        }
        Err(error @ MailNetError::AuthFailed) => {
          self.status.set_network_failure(&error);
          return Err(MailError::auth_failed());
        }
        Err(error) => return Err(MailError::net(&error)),
      }
    }
    Ok(guard)
  }
}

/// Maps a sync-engine failure of an on-demand read.
pub(crate) fn read_error(error: &SyncError) -> MailError {
  match error {
    SyncError::Net(error) => MailError::net(error),
    SyncError::Cache(error) => error.to_mail(),
    SyncError::Task => MailError::new("internal_error", "a background mail task stopped; nothing was changed"),
  }
}

/// The session out of a guard returned by [`MailAccount::connected_session`].
pub(crate) fn session(guard: &mut Option<Session>) -> MailResult<&mut Session> {
  guard.as_mut().ok_or_else(|| {
    MailError::new(
      "connection_closed",
      "the mail connection closed; try again. Nothing was changed",
    )
  })
}

/// Selects the location's mailbox and checks its UIDVALIDITY still matches the cache.
pub(crate) async fn select_location(session: &mut Session, location: &Location) -> MailResult<u32> {
  let selected = session
    .select(&location.mailbox_path, None)
    .await
    .map_err(|error| MailError::net(&error))?;
  if location
    .uidvalidity
    .is_some_and(|expected| expected != selected.uidvalidity)
  {
    return Err(MailError::mailbox_changed(&location.mailbox_path));
  }
  Ok(selected.uidvalidity)
}
