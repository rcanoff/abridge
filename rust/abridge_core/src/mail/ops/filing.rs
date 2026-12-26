//! Storing a message ABridge wrote (draft or sent copy) in a mailbox and recording it in the cache from the bytes
//! the server stored and the UID it reported. Drafts and Sent are created when the account has none.

use abridge_mail_content::{self as content, Limits};
use abridge_mail_net::MailNetError;
use abridge_mail_net::imap::{Flag, UidSet};
use abridge_mail_store::{Mailbox, MailboxRole, NewMessage, SyncDelta};

use super::approval::Destination;
use super::compose::SavedMessage;
use crate::approval::{Execution, Refusal};
use crate::mail::account::MailAccount;
use crate::mail::convert;
use crate::mail::error::{MailError, MailResult};
use crate::mail::status::now_utc;
use crate::mail::transport::Session;

pub(super) enum Filing<'a> {
  Draft(Option<&'a Execution>),
  Sent { reviewed: bool },
  Gmail { uid: u32, reviewed: bool },
}

pub(super) fn created_unconfirmed() -> MailError {
  MailError::new(
    "mailbox_created_unconfirmed",
    "The server created a mailbox but its identity could not be verified. No further action was attempted. Check the mailbox before retrying",
  )
}

impl MailAccount {
  /// The mailbox with `role`, creating Drafts or Sent on the server when the account has none.
  pub(super) async fn role_mailbox(
    &self,
    session: &mut Session,
    role: MailboxRole,
    expected: Option<&Destination>,
    execution: Option<&Execution>,
  ) -> MailResult<Mailbox> {
    let mailbox = self.read(|store| store.mailbox_by_role(role))?;
    if let Some(expected) = expected {
      expected.check_choice(mailbox.as_ref())?;
      expected.check_live(session).await?;
    }
    if let Some(mailbox) = mailbox {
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
    if let Some(execution) = execution {
      execution.start()?;
    }
    let created = self
      .create_on_server(session, name, Some(role), expected.is_some())
      .await?;
    if let Some(expected) = expected {
      expected.check_created(&created)?;
    }
    Ok(created)
  }

  /// Creates `path` on the server (with `role` when it is a special-use mailbox) and caches it.
  pub(super) async fn create_on_server(
    &self,
    session: &mut Session,
    name: &str,
    role: Option<MailboxRole>,
    reviewed: bool,
  ) -> MailResult<Mailbox> {
    session
      .create_mailbox(name, role.map(convert::net_role))
      .await
      .map_err(|error| MailError::net_write(&error))?;
    let listed = session.list_mailboxes().await.map_err(|error| {
      if reviewed {
        created_unconfirmed()
      } else {
        MailError::net(&error)
      }
    })?;
    let created = listed
      .iter()
      .find(|mailbox| {
        mailbox.name == name
          || mailbox
            .name
            .ends_with(&format!("{}{name}", mailbox.delimiter.as_deref().unwrap_or("/")))
      })
      .ok_or_else(|| {
        if reviewed {
          return created_unconfirmed();
        }
        MailError::new(
          "mailbox_not_found",
          format!("the server did not list the new {name} mailbox; nothing was moved"),
        )
      })?;
    let mut input = convert::mailbox_input(created);
    if reviewed && (input.path != name || input.role != role) {
      return Err(created_unconfirmed());
    }
    if role.is_some() {
      input.role = role;
    }
    tracing::info!(role = role.map(MailboxRole::as_str), "created a mailbox");
    let mut mailbox = self
      .cache
      .write(|store| store.upsert_mailbox(&input))
      .map_err(|error| error.to_mail())?;
    if reviewed {
      let status = session.status(&mailbox.path).await.map_err(|_| created_unconfirmed())?;
      mailbox.uidvalidity = Some(status.uidvalidity.ok_or_else(created_unconfirmed)?);
    }
    Ok(mailbox)
  }

  /// The mailbox `path` names, created on the server when the account has none (`create_mailbox: true`).
  pub(crate) fn ensure_mailbox(
    self: &std::sync::Arc<Self>,
    path: &str,
    checked: Option<super::approval::CheckedBatch<'_>>,
  ) -> MailResult<Mailbox> {
    self.require_write()?;
    let expected = checked.and_then(|check| check.scope.destination.as_ref());
    let found = self.resolve_mailbox(path)?;
    if let Some(expected) = expected {
      expected.check_choice(found.as_ref())?;
    }
    if let Some(found) = found {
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
      if let Some(expected) = expected {
        expected.check_live(session).await?;
      }
      if let Some(check) = checked {
        check.scope.check_sources(session).await?;
        check.execution.start()?;
      }
      let created = self.create_on_server(session, name, None, checked.is_some()).await?;
      if let Some(expected) = expected {
        expected.check_created(&created)?;
      }
      Ok(created)
    })
  }

  /// Gmail is lookup-only. For ordinary Sent, search first and append only when missing.
  /// Returns the saved message and whether it was already there.
  pub(super) async fn file_message(
    &self,
    session: &mut Session,
    mailbox: &Mailbox,
    message: &[u8],
    filing: Filing<'_>,
  ) -> MailResult<(SavedMessage, bool)> {
    let limits = Limits::default();
    let parsed = content::parse(message, &limits).map_err(|error| MailError::content(&error))?;
    let message_id = parsed.headers.message_id.clone();
    let net = |error: MailNetError| MailError::net_write(&error);
    let (reviewed, execution, found) = match filing {
      Filing::Draft(execution) => (execution.is_some(), execution, None),
      Filing::Gmail { uid, reviewed } => (reviewed, None, Some(uid)),
      Filing::Sent { reviewed } => {
        let found = if let Some(id) = message_id.as_deref() {
          let selected = session.select(&mailbox.path, None).await.map_err(net)?;
          if reviewed && Some(selected.uidvalidity) != mailbox.uidvalidity {
            return Err(Refusal::Changed.into());
          }
          session.find_by_message_id(id).await.map_err(net)?.iter().max()
        } else {
          None
        };
        (reviewed, None, found)
      }
    };
    let flags: &[Flag] = if matches!(filing, Filing::Draft(_)) {
      &[Flag::Seen, Flag::Draft]
    } else {
      &[Flag::Seen]
    };
    if reviewed {
      Destination::existing(mailbox).check_live(session).await?;
    }
    let already = found.is_some();
    let (uid, validity) = match found {
      Some(uid) => (Some(uid), None),
      None => {
        if let Some(execution) = execution {
          execution.start()?;
        }
        let appended = session.append(&mailbox.path, flags, message).await.map_err(net)?;
        (appended.uid, appended.uidvalidity)
      }
    };
    let selected = session.select(&mailbox.path, None).await.map_err(net)?;
    if reviewed
      && (Some(selected.uidvalidity) != mailbox.uidvalidity
        || validity.is_some_and(|generation| generation != selected.uidvalidity))
    {
      return Err(MailError::new(
        "mailbox_changed",
        "mailbox changed while filing; check the destination before retrying",
      ));
    }
    let uid = match (uid, message_id.as_deref()) {
      (Some(uid), _) => Some(uid),
      (None, Some(id)) => session.find_by_message_id(id).await.map_err(net)?.iter().max(),
      (None, None) => None,
    };
    let uidvalidity = validity.unwrap_or(selected.uidvalidity);
    let unnamed = || {
      (
        SavedMessage {
          message_id: None,
          mailbox_path: mailbox.path.clone(),
          uid: None,
        },
        already,
      )
    };
    let Some(uid) = uid else { return Ok(unnamed()) };
    let has_attachments = parsed.attachments.iter().any(|attachment| !attachment.inline);
    // On Gmail the message's identity and thread are its Gmail ids; take them from the server's copy so the next
    // sync finds this row instead of adding a second one.
    let (gm_msgid, gm_thrid) = if session.capabilities().gmail() {
      let metadata = session
        .fetch_metadata_with(&UidSet::single(uid), None, false)
        .await
        .ok()
        .and_then(|found| found.into_iter().find(|meta| meta.uid == uid))
        .filter(|meta| {
          !already
            || (meta.flags_present
              && !meta.flags.deleted
              && !meta.flags.draft
              && content::parse_headers(&meta.header_bytes, &limits)
                .is_ok_and(|(headers, _)| headers.message_id == message_id))
        });
      // Another client can move the server's copy between SEARCH and FETCH. Never invent a
      // location or append a replacement when the UID we looked up is no longer there.
      if already && metadata.is_none() {
        return Ok(unnamed());
      }
      metadata.map_or((None, None), |meta| (meta.gm_msgid, meta.gm_thrid))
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

#[cfg(test)]
#[test]
fn created_mailbox_with_unexpected_role_is_not_reported_as_untouched() {
  use crate::mail::fake::FakeServer;
  use crate::mail::tests::fixture::{Harness, tuning};

  let server = FakeServer::new(true);
  let h = Harness::new(server.clone(), tuning());
  let mut session = h.session();
  let error = h
    .rt
    .block_on(
      h.account
        .create_on_server(&mut session, "Unassigned", Some(MailboxRole::Drafts), true),
    )
    .unwrap_err();
  assert_eq!(error.code, "mailbox_created_unconfirmed");
  assert!(error.message.contains("created"));
  assert!(server.state().mailbox_mut("Unassigned").is_some());
  assert_eq!(server.commands_matching("APPEND"), 0);
}

#[cfg(test)]
#[test]
fn a_gmail_copy_that_vanishes_after_search_never_enters_the_cache() {
  use crate::mail::fake::{FakeServer, gmail::SENT};
  use crate::mail::tests::fixture::{Harness, JORDAN, message, tuning};

  let server = FakeServer::gmail();
  let h = Harness::new(server.clone(), tuning());
  let mut session = h.session();
  h.full_pass(&mut session);
  let sent = h.mailbox(MailboxRole::Sent);
  let outgoing = message("gone", JORDAN, "Invoice", "Attached.", 12).replace('\n', "\r\n");
  server.gmail_add(&[SENT], &outgoing, &["\\Seen"]);
  let uid = h.rt.block_on(async {
    session.select(SENT, None).await.unwrap();
    session
      .find_by_message_id("gone@example.com")
      .await
      .unwrap()
      .iter()
      .max()
      .unwrap()
  });
  server.expunge(SENT, uid);
  let (saved, by_server) = h
    .rt
    .block_on(h.account.file_message(
      &mut session,
      &sent,
      outgoing.as_bytes(),
      Filing::Gmail { uid, reviewed: true },
    ))
    .unwrap();
  assert!(by_server);
  assert_eq!((saved.uid, saved.message_id), (None, None));
  assert_eq!(h.row(MailboxRole::Sent, uid), None);
  assert_eq!(server.commands_matching("APPEND"), 0);
}
