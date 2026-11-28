//! Moves and moving to Trash. The server moves first; the cache then takes the UIDs the server reported (COPYUID).
//! Nothing is ever expunged except the moved copies themselves.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use abridge_mail_net::imap::UidSet;
use abridge_mail_store::{FlagEdit, LocationMove, Mailbox, MailboxRole};

use super::locate::primary_location;
use super::write::{Group, ItemOutcome, ordered};
use super::{select_location, session};
use crate::mail::account::MailAccount;
use crate::mail::error::{MailError, MailResult};
use crate::mail::transport::Session;

impl MailAccount {
  /// Moves each message to `destination` (a path or role word). Never expunges anything else.
  pub(crate) fn move_messages(
    self: &Arc<Self>,
    message_ids: &[i64],
    destination: &str,
  ) -> MailResult<Vec<ItemOutcome>> {
    self.require_write()?;
    let target = self.resolve_mailbox(destination)?.ok_or_else(|| {
      let known: Vec<String> = self
        .read(|store| store.mailboxes())
        .map(|boxes| boxes.into_iter().map(|mailbox| mailbox.path).collect())
        .unwrap_or_default();
      crate::mail::mailbox_ref::mailbox_not_found(&known, destination)
    })?;
    self.move_into(message_ids, &target)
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
    self.move_into(message_ids, &trash)
  }

  fn move_into(self: &Arc<Self>, message_ids: &[i64], target: &Mailbox) -> MailResult<Vec<ItemOutcome>> {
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
      if detail
        .locations
        .iter()
        .any(|l| l.mailbox_id == target.id && !l.flags.deleted)
      {
        outcomes.insert(message_id, Ok(false));
        continue;
      }
      match primary_location(&detail) {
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
    let moves: Vec<LocationMove> = uids
      .iter()
      .map(|uid| LocationMove {
        uid: *uid,
        new_uid: map.get(uid).copied().filter(|_| known_validity),
      })
      .collect();
    let source = group.location.mailbox_id;
    self
      .cache
      .write(|store| {
        if outcome.removed_from_source {
          store.move_locations(source, target.id, &moves)
        } else {
          let deleted = FlagEdit {
            deleted: Some(true),
            ..FlagEdit::default()
          };
          store.edit_flags(source, &uids, deleted)
        }
      })
      .map(|_| ())
      .map_err(|error| error.to_mail())
  }
}
