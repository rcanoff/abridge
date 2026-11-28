//! Storing a message ABridge wrote (draft or sent copy) in a mailbox and recording it in the cache from the bytes
//! the server stored and the UID it reported. Drafts and Sent are created when the account has none.

use abridge_mail_content::{self as content, Limits};
use abridge_mail_net::MailNetError;
use abridge_mail_net::imap::{Flag, UidSet};
use abridge_mail_store::{Mailbox, MailboxRole, NewMessage, SyncDelta};

use super::compose::SavedMessage;
use crate::mail::account::MailAccount;
use crate::mail::convert;
use crate::mail::error::{MailError, MailResult};
use crate::mail::status::now_utc;
use crate::mail::transport::Session;

impl MailAccount {
  /// The mailbox with `role`, creating Drafts or Sent on the server when the account has none.
  pub(super) async fn role_mailbox(&self, session: &mut Session, role: MailboxRole) -> MailResult<Mailbox> {
    if let Some(mailbox) = self.read(|store| store.mailbox_by_role(role))? {
      return Ok(mailbox);
    }
    let name = match role {
      MailboxRole::Drafts => "Drafts",
      MailboxRole::Sent => "Sent",
      _ => {
        return Err(MailError::new(
          "mailbox_not_found",
          format!("this account has no {} mailbox", role.as_str()),
        ));
      }
    };
    self.create_on_server(session, name, Some(role)).await
  }

  /// Creates `path` on the server (with `role` when it is a special-use mailbox) and caches it.
  pub(super) async fn create_on_server(
    &self,
    session: &mut Session,
    name: &str,
    role: Option<MailboxRole>,
  ) -> MailResult<Mailbox> {
    session
      .create_mailbox(name, role.map(convert::net_role))
      .await
      .map_err(|error| MailError::net_write(&error))?;
    let listed = session.list_mailboxes().await.map_err(|error| MailError::net(&error))?;
    let created = listed
      .iter()
      .find(|mailbox| {
        mailbox.name == name
          || mailbox
            .name
            .ends_with(&format!("{}{name}", mailbox.delimiter.as_deref().unwrap_or("/")))
      })
      .ok_or_else(|| {
        MailError::new(
          "mailbox_not_found",
          format!("the server did not list the new {name} mailbox; nothing was moved"),
        )
      })?;
    let mut input = convert::mailbox_input(created);
    if role.is_some() {
      input.role = role;
    }
    tracing::info!(role = role.map(MailboxRole::as_str), "created a mailbox");
    self
      .cache
      .write(|store| store.upsert_mailbox(&input))
      .map_err(|error| error.to_mail())
  }

  /// The mailbox `path` names, created on the server when the account has none (`create_mailbox: true`).
  pub(crate) fn ensure_mailbox(self: &std::sync::Arc<Self>, path: &str) -> MailResult<Mailbox> {
    self.require_write()?;
    if let Some(found) = self.resolve_mailbox(path)? {
      return Ok(found);
    }
    let name = path.trim();
    if name.is_empty() || name.chars().any(char::is_control) {
      return Err(MailError::new(
        "invalid_arguments",
        "pass mailbox as a path without control characters; nothing was created or moved",
      ));
    }
    self.block_on(async {
      let mut guard = self.connected_session().await?;
      let session = super::session(&mut guard)?;
      self.create_on_server(session, name, None).await
    })
  }

  /// Stores `message` in `mailbox` (or finds the copy the server already filed when `find_first`) and records it in
  /// the cache. Returns the saved message and whether it was already there.
  pub(super) async fn file_message(
    &self,
    session: &mut Session,
    mailbox: &Mailbox,
    message: &[u8],
    flags: &[Flag],
    find_first: bool,
  ) -> MailResult<(SavedMessage, bool)> {
    let limits = Limits::default();
    let parsed = content::parse(message, &limits).map_err(|error| MailError::content(&error))?;
    let message_id = parsed.headers.message_id.clone();
    let net = |error: MailNetError| MailError::net_write(&error);
    let mut found = None;
    if find_first && let Some(id) = message_id.as_deref() {
      session.select(&mailbox.path, None).await.map_err(net)?;
      found = session.find_by_message_id(id).await.map_err(net)?.iter().max();
    }
    let already = found.is_some();
    let (uid, validity) = match found {
      Some(uid) => (Some(uid), None),
      None => {
        let appended = session.append(&mailbox.path, flags, message).await.map_err(net)?;
        (appended.uid, appended.uidvalidity)
      }
    };
    let selected = session.select(&mailbox.path, None).await.map_err(net)?;
    let uid = match (uid, message_id.as_deref()) {
      (Some(uid), _) => Some(uid),
      (None, Some(id)) => session.find_by_message_id(id).await.map_err(net)?.iter().max(),
      (None, None) => None,
    };
    let uidvalidity = validity.unwrap_or(selected.uidvalidity);
    let Some(uid) = uid else {
      return Ok((
        SavedMessage {
          message_id: None,
          mailbox_path: mailbox.path.clone(),
          uid: None,
        },
        already,
      ));
    };
    let has_attachments = parsed.attachments.iter().any(|attachment| !attachment.inline);
    // On Gmail the message's identity and thread are its Gmail ids; take them from the server's copy so the next
    // sync finds this row instead of adding a second one.
    let (gm_msgid, gm_thrid) = if session.capabilities().gmail() {
      session
        .fetch_metadata_with(&UidSet::single(uid), None, false)
        .await
        .ok()
        .and_then(|found| found.into_iter().next())
        .map_or((None, None), |meta| (meta.gm_msgid, meta.gm_thrid))
    } else {
      (None, None)
    };
    let new = NewMessage {
      uid,
      modseq: None,
      flags: abridge_mail_store::Flags {
        seen: flags.contains(&Flag::Seen),
        draft: flags.contains(&Flag::Draft),
        ..abridge_mail_store::Flags::default()
      },
      internal_date: Some(now_utc()),
      size: Some(message.len() as u64),
      envelope: convert::envelope(&parsed.headers, Some(now_utc()), has_attachments),
      gm_msgid,
      gm_thrid,
    };
    let body = convert::full_body(parsed);
    let mailbox_id = mailbox.id;
    let row = self
      .cache
      .write(|store| {
        let delta = SyncDelta {
          uidvalidity,
          new_messages: vec![new],
          ..SyncDelta::default()
        };
        let outcome = store.apply_delta(mailbox_id, &delta)?;
        let row = outcome.messages.first().map(|(_, row)| *row);
        if let Some(row) = row {
          store.set_body(row, &body)?;
        }
        Ok(row)
      })
      .map_err(|error| error.to_mail())?;
    Ok((
      SavedMessage {
        message_id: row,
        mailbox_path: mailbox.path.clone(),
        uid: Some(uid),
      },
      already,
    ))
  }
}
