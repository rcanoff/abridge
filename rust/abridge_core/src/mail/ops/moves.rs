//! Moves and moving to Trash. The server moves first; the cache then takes the UIDs the server reported (COPYUID).
//! Nothing is ever expunged except the moved copies themselves.
//!
//! Gmail: labels are mailboxes over one All Mail. Archiving removes the Inbox label (`MOVE` from INBOX to All Mail;
//! the message stays in All Mail), so a message not in INBOX is already archived. Moving to Trash or Spam takes the
//! message out of every label, so the cache drops all its other locations.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use abridge_mail_net::imap::UidSet;
use abridge_mail_store::{FlagEdit, Location, LocationMove, Mailbox, MailboxRole, MessageDetail};

use super::locate::primary_location;
use super::write::{Group, ItemOutcome, ordered};
use super::{select_location, session};
use crate::mail::account::MailAccount;
use crate::mail::error::{MailError, MailResult};
use crate::mail::transport::Session;

/// The role word that archives.
const ARCHIVE_WORD: &str = "archive";

impl MailAccount {
  /// Moves each message to `destination` (a path or role word). Never expunges anything else. On Gmail,
  /// `archive` removes the Inbox label: `Ok(false)` for a message not in INBOX (already archived).
  pub(crate) fn move_messages(
    self: &Arc<Self>,
    message_ids: &[i64],
    destination: &str,
  ) -> MailResult<Vec<ItemOutcome>> {
    self.require_write()?;
    if self.is_gmail() && destination.trim().eq_ignore_ascii_case(ARCHIVE_WORD) {
      return self.gmail_archive(message_ids);
    }
    let target = self.resolve_mailbox(destination)?.ok_or_else(|| {
      let known: Vec<String> = self
        .read(|store| store.mailboxes())
        .map(|boxes| boxes.into_iter().map(|mailbox| mailbox.path).collect())
        .unwrap_or_default();
      crate::mail::mailbox_ref::mailbox_not_found(&known, destination)
    })?;
    self.move_into(message_ids, &target, primary_location)
  }

  /// Moves each message to the Trash mailbox; nothing is expunged.
  pub(crate) fn trash_messages(self: &Arc<Self>, message_ids: &[i64]) -> MailResult<Vec<ItemOutcome>> {
    self.require_write()?;
    let trash = self
      .read(|store| store.mailbox_by_role(MailboxRole::Trash))?
      .ok_or_else(|| {
        MailError::new(
          "no_trash_mailbox",
          "this account has no Trash mailbox; move the messages to another mailbox instead. Nothing was changed",
        )
      })?;
    self.move_into(message_ids, &trash, primary_location)
  }

  /// Gmail's archive: `MOVE` from INBOX to All Mail for messages in INBOX.
  fn gmail_archive(self: &Arc<Self>, message_ids: &[i64]) -> MailResult<Vec<ItemOutcome>> {
    let all_mail = self
      .read(|store| store.mailbox_by_role(MailboxRole::AllMail))?
      .ok_or_else(|| {
        MailError::new(
          "mailbox_not_found",
          "this Gmail account lists no All Mail mailbox yet; try again after the next sync. Nothing was changed",
        )
      })?;
    self.move_into(message_ids, &all_mail, inbox_location)
  }

  fn move_into(
    self: &Arc<Self>,
    message_ids: &[i64],
    target: &Mailbox,
    source_of: impl Fn(&MessageDetail) -> MailResult<&Location>,
  ) -> MailResult<Vec<ItemOutcome>> {
    let gmail = self.is_gmail();
    let mut outcomes = BTreeMap::new();
    let mut groups: BTreeMap<i64, Group> = BTreeMap::new();
    for &message_id in message_ids {
      let detail = match self.message_detail(message_id) {
        Ok(detail) => detail,
        Err(error) => {
          outcomes.insert(message_id, Err(error));
          continue;
        }
      };
      let archiving = gmail && target.role == Some(MailboxRole::AllMail);
      let in_inbox = detail
        .locations
        .iter()
        .any(|l| l.mailbox_role == Some(MailboxRole::Inbox) && !l.flags.deleted);
      let already_there = detail
        .locations
        .iter()
        .any(|l| l.mailbox_id == target.id && !l.flags.deleted);
      // On Gmail every message is in All Mail; archiving only applies to messages still in INBOX.
      if (archiving && !in_inbox) || (!archiving && already_there) {
        outcomes.insert(message_id, Ok(false));
        continue;
      }
      match source_of(&detail) {
        Ok(location) => {
          outcomes.insert(message_id, Ok(true));
          groups
            .entry(location.mailbox_id)
            .or_insert_with(|| Group {
              location: location.clone(),
              uids: Vec::new(),
            })
            .uids
            .push((location.uid, message_id));
        }
        Err(error) => {
          outcomes.insert(message_id, Err(error));
        }
      }
    }
    let failures = self.block_on(async {
      let mut guard = self.connected_session().await?;
      let session = session(&mut guard)?;
      let mut failures = Vec::new();
      for group in groups.values() {
        if let Err(error) = self.move_group(session, group, target).await {
          failures.extend(group.uids.iter().map(|(_, id)| (*id, error.clone())));
        }
      }
      Ok(failures)
    })?;
    for (message_id, error) in failures {
      outcomes.insert(message_id, Err(error));
    }
    Ok(ordered(message_ids, outcomes))
  }

  async fn move_group(&self, session: &mut Session, group: &Group, target: &Mailbox) -> MailResult<()> {
    select_location(session, &group.location).await?;
    let uids: Vec<u32> = group.uids.iter().map(|(uid, _)| *uid).collect();
    let outcome = session
      .move_messages(&UidSet::from_uids(uids.iter().copied()), &target.path)
      .await
      .map_err(|error| MailError::net_write(&error))?;
    let known_validity =
      outcome.destination_uidvalidity.is_some() && outcome.destination_uidvalidity == target.uidvalidity;
    let map: HashMap<u32, u32> = outcome.uid_map.iter().copied().collect();
    let source = group.location.mailbox_id;
    let gmail = self.is_gmail();
    let message_ids: Vec<i64> = group.uids.iter().map(|(_, id)| *id).collect();
    self
      .cache
      .write(|store| {
        if !outcome.removed_from_source {
          let deleted = FlagEdit {
            deleted: Some(true),
            ..FlagEdit::default()
          };
          return store.edit_flags(source, &uids, deleted);
        }
        // A copy already located in the destination (Gmail's All Mail always is) only loses its source location.
        let mut moves = Vec::new();
        let mut dropped = Vec::new();
        for (uid, message_id) in &group.uids {
          let present = store
            .message(*message_id)?
            .is_some_and(|detail| detail.locations.iter().any(|l| l.mailbox_id == target.id));
          if present {
            dropped.push(*uid);
          } else {
            moves.push(LocationMove {
              uid: *uid,
              new_uid: map.get(uid).copied().filter(|_| known_validity),
            });
          }
        }
        let mut changed = store.remove_locations(source, &dropped)?;
        changed += store.move_locations(source, target.id, &moves)?;
        // Gmail: Trash and Spam take the message out of every label.
        if gmail && matches!(target.role, Some(MailboxRole::Trash | MailboxRole::Junk)) {
          for message_id in &message_ids {
            let Some(detail) = store.message(*message_id)? else {
              continue;
            };
            for location in detail.locations.iter().filter(|l| l.mailbox_id != target.id) {
              changed += store.remove_locations(location.mailbox_id, &[location.uid])?;
            }
          }
        }
        Ok(changed)
      })
      .map(|_| ())
      .map_err(|error| error.to_mail())
  }
}

/// The message's live INBOX location (the label Gmail's archive removes).
fn inbox_location(detail: &MessageDetail) -> MailResult<&Location> {
  detail
    .locations
    .iter()
    .find(|l| l.mailbox_role == Some(MailboxRole::Inbox) && !l.flags.deleted)
    .ok_or_else(MailError::not_on_server)
}
