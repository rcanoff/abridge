//! Flag changes and the per-message outcomes batch writes report. The server answers first; the cache then takes
//! the flags the server reported.

use std::collections::BTreeMap;
use std::sync::Arc;

use abridge_mail_net::imap::{Flag, UidSet};
use abridge_mail_store::FlagEdit;

use super::{select_location, session};
use crate::mail::account::MailAccount;
use crate::mail::convert;
use crate::mail::error::{MailError, MailResult};
use crate::mail::transport::Session;

/// Flags to set; `None` leaves a flag as it is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct FlagWrite {
  pub(crate) seen: Option<bool>,
  pub(crate) flagged: Option<bool>,
}

/// What happened to one message of a batch: `Ok(true)` changed, `Ok(false)` already so, or why it failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ItemOutcome {
  pub(crate) message_id: i64,
  pub(crate) result: MailResult<bool>,
}

/// Messages of a batch at one source mailbox.
pub(super) struct Group {
  pub(super) location: abridge_mail_store::Location,
  pub(super) uids: Vec<(u32, i64)>,
}

impl MailAccount {
  /// Sets `\Seen` and/or `\Flagged` on every location of each message. Gmail keeps one flag set per message across
  /// its labels: the server is told once (at the primary location) and every cached location takes the change.
  pub(crate) fn set_flags(self: &Arc<Self>, message_ids: &[i64], write: FlagWrite) -> MailResult<Vec<ItemOutcome>> {
    self.require_write()?;
    if write.seen.is_none() && write.flagged.is_none() {
      return Err(MailError::new(
        "invalid_arguments",
        "pass read and/or flagged; nothing was changed",
      ));
    }
    let mut outcomes = BTreeMap::new();
    let mut groups: BTreeMap<i64, Group> = BTreeMap::new();
    let gmail = self.is_gmail();
    let mut mirrors: Vec<(i64, i64, u32)> = Vec::new();
    for &message_id in message_ids {
      match self.message_detail(message_id) {
        Ok(detail) if detail.locations.is_empty() => {
          outcomes.insert(message_id, Err(MailError::not_on_server()));
        }
        Ok(detail) => {
          outcomes.insert(message_id, Ok(true));
          let primary = super::locate::primary_location(&detail).ok().map(|l| l.mailbox_id);
          for location in detail.locations {
            if gmail && primary.is_some_and(|primary| primary != location.mailbox_id) {
              mirrors.push((message_id, location.mailbox_id, location.uid));
              continue;
            }
            let uid = location.uid;
            groups
              .entry(location.mailbox_id)
              .or_insert_with(|| Group {
                location,
                uids: Vec::new(),
              })
              .uids
              .push((uid, message_id));
          }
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
        if let Err(error) = self.flags_at(session, group, write).await {
          failures.extend(group.uids.iter().map(|(_, id)| (*id, error.clone())));
        }
      }
      Ok(failures)
    })?;
    for (message_id, error) in failures {
      outcomes.insert(message_id, Err(error));
    }
    let edit = FlagEdit {
      seen: write.seen,
      flagged: write.flagged,
      ..FlagEdit::default()
    };
    for (message_id, mailbox_id, uid) in mirrors {
      if matches!(outcomes.get(&message_id), Some(Ok(_))) {
        self
          .cache
          .write(|store| store.edit_flags(mailbox_id, &[uid], edit))
          .map_err(|error| error.to_mail())?;
      }
    }
    Ok(ordered(message_ids, outcomes))
  }

  async fn flags_at(&self, session: &mut Session, group: &Group, write: FlagWrite) -> MailResult<()> {
    select_location(session, &group.location).await?;
    let mut add = Vec::new();
    let mut remove = Vec::new();
    for (wanted, flag) in [(write.seen, Flag::Seen), (write.flagged, Flag::Flagged)] {
      match wanted {
        Some(true) => add.push(flag),
        Some(false) => remove.push(flag),
        None => {}
      }
    }
    let uids: Vec<u32> = group.uids.iter().map(|(uid, _)| *uid).collect();
    let updates = session
      .store_flags(&UidSet::from_uids(uids.iter().copied()), &add, &remove)
      .await
      .map_err(|error| MailError::net_write(&error))?;
    let changes: Vec<_> = updates.iter().map(convert::flag_change).collect();
    let unreported: Vec<u32> = uids
      .iter()
      .copied()
      .filter(|uid| !updates.iter().any(|update| update.uid == *uid))
      .collect();
    let mailbox_id = group.location.mailbox_id;
    let edit = FlagEdit {
      seen: write.seen,
      flagged: write.flagged,
      ..FlagEdit::default()
    };
    self
      .cache
      .write(|store| {
        store.set_flags(mailbox_id, &changes)?;
        store.edit_flags(mailbox_id, &unreported, edit)
      })
      .map(|_| ())
      .map_err(|error| error.to_mail())
  }
}

pub(super) fn ordered(message_ids: &[i64], mut outcomes: BTreeMap<i64, MailResult<bool>>) -> Vec<ItemOutcome> {
  let mut seen = std::collections::HashSet::new();
  message_ids
    .iter()
    .filter(|id| seen.insert(**id))
    .filter_map(|id| {
      outcomes.remove(id).map(|result| ItemOutcome {
        message_id: *id,
        result,
      })
    })
    .collect()
}
