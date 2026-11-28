//! On-demand reads: a body the background pass has not fetched yet, an attachment's bytes (cached, with text for
//! search), and a message's raw source for exports.

use std::sync::Arc;

use abridge_mail_content as content;
use abridge_mail_net::MailNetError;
use abridge_mail_net::imap::UidSet;
use abridge_mail_store::{Attachment, BodyFetchTarget, BodyState, MessageDetail};

use super::locate::{find_part, primary_location};
use super::{read_error, select_location, session};
use crate::mail::account::MailAccount;
use crate::mail::error::{MailError, MailResult};
use crate::mail::extract;
use crate::mail::sync::{BodyLoad, load_body};

impl MailAccount {
  /// The message with its body cached, fetching it now when needed. A message that cannot be parsed comes back
  /// with `body_state` `Failed`.
  pub(crate) fn ensure_body(self: &Arc<Self>, message_id: i64) -> MailResult<MessageDetail> {
    let detail = self.message_detail(message_id)?;
    if matches!(detail.body_state, BodyState::Text | BodyState::Full) {
      return Ok(detail);
    }
    let location = primary_location(&detail)?;
    let target = BodyFetchTarget {
      message_id,
      mailbox_id: location.mailbox_id,
      mailbox_path: location.mailbox_path.clone(),
      uid: location.uid,
      uidvalidity: location.uidvalidity,
      size: detail.size,
      date: detail.envelope.date,
    };
    let loaded = self.block_on(async {
      let mut guard = self.connected_session().await?;
      let session = session(&mut guard)?;
      let mut selection = None;
      load_body(self, session, &mut selection, &target)
        .await
        .map_err(|error| read_error(&error))
    })?;
    match loaded {
      BodyLoad::Gone => Err(MailError::not_on_server()),
      BodyLoad::Stored | BodyLoad::Failed => self.message_detail(message_id),
    }
  }

  /// An attachment with its bytes, fetching and caching them (and their text for search) when needed.
  pub(crate) fn fetch_attachment(self: &Arc<Self>, attachment_id: i64) -> MailResult<Attachment> {
    let attachment = self
      .read(|store| store.attachment(attachment_id))?
      .ok_or_else(|| MailError::attachment_not_found(self.identifier(), attachment_id))?;
    if attachment.bytes.is_some() {
      return Ok(attachment);
    }
    let detail = self.message_detail(attachment.info.message_id)?;
    let location = primary_location(&detail)?.clone();
    let part_path = attachment.info.part_path.clone();
    let max = self.tuning.attachment_max;
    let encoded = self.block_on(async {
      let mut guard = self.connected_session().await?;
      let session = session(&mut guard)?;
      select_location(session, &location).await?;
      let metadata = session
        .fetch_metadata(&UidSet::single(location.uid), None)
        .await
        .map_err(|error| MailError::net(&error))?;
      let encoding = metadata
        .iter()
        .find(|meta| meta.uid == location.uid)
        .and_then(|meta| meta.structure.as_ref())
        .and_then(|structure| find_part(structure, &part_path))
        .map(|part| part.transfer_encoding.clone())
        .ok_or_else(MailError::not_on_server)?;
      let raw = session
        .fetch_part(location.uid, &part_path, max)
        .await
        .map_err(|error| match error {
          MailNetError::MessageNotFound { .. } => MailError::not_on_server(),
          other => MailError::net(&other),
        })?;
      Ok((raw, encoding))
    })?;
    let (raw, encoding) = encoded;
    let encoding = Some(encoding.as_str()).filter(|te| !te.is_empty());
    let bytes = content::decode_transfer(&raw, encoding).map_err(|error| MailError::content(&error))?;
    let text = if attachment.info.inline {
      None
    } else {
      extract::attachment_text(
        &bytes,
        &attachment.info.mime_type,
        attachment.info.filename.as_deref().unwrap_or_default(),
      )
    };
    self
      .cache
      .write(|store| {
        store.set_attachment_bytes(attachment_id, &bytes)?;
        if let Some(text) = &text {
          store.set_attachment_text(attachment_id, text)?;
        }
        Ok(())
      })
      .map_err(|error| error.to_mail())?;
    self
      .read(|store| store.attachment(attachment_id))?
      .ok_or_else(|| MailError::attachment_not_found(self.identifier(), attachment_id))
  }

  /// The message's raw RFC 5322 source from the server, at most `max_bytes`.
  pub(crate) fn fetch_raw(self: &Arc<Self>, message_id: i64, max_bytes: usize) -> MailResult<Vec<u8>> {
    let detail = self.message_detail(message_id)?;
    let location = primary_location(&detail)?.clone();
    self.block_on(async {
      let mut guard = self.connected_session().await?;
      let session = session(&mut guard)?;
      select_location(session, &location).await?;
      session
        .fetch_full(location.uid, max_bytes)
        .await
        .map_err(|error| match error {
          MailNetError::MessageNotFound { .. } => MailError::not_on_server(),
          other => MailError::net(&other),
        })
    })
  }

  /// The message's complete header block from the server (`BODY.PEEK[HEADER]`: reading never sets `\Seen`), at
  /// most `max_bytes`, and whether it was cut. Works whether or not the body is cached.
  pub(crate) fn fetch_header(self: &Arc<Self>, message_id: i64, max_bytes: usize) -> MailResult<(Vec<u8>, bool)> {
    let detail = self.message_detail(message_id)?;
    let location = primary_location(&detail)?.clone();
    self.block_on(async {
      let mut guard = self.connected_session().await?;
      let session = session(&mut guard)?;
      select_location(session, &location).await?;
      session
        .fetch_header(location.uid, max_bytes)
        .await
        .map_err(|error| match error {
          MailNetError::MessageNotFound { .. } => MailError::not_on_server(),
          other => MailError::net(&other),
        })
    })
  }
}
