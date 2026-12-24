//! Per-message outcomes and live flag changes. One cached message may have several independent IMAP copies.

pub(super) mod groups;

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use abridge_mail_net::imap::{Flag, UidSet};
use abridge_mail_store::{FlagEdit, Flags, Location};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use self::groups::{Group, Groups};
use crate::mail::account::{MailAccount, MessageGuard};
use crate::mail::convert;
use crate::mail::error::{MailError, MailResult};
use crate::mail::transport::Session;

/// Flags to set; `None` leaves a flag as it is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct FlagWrite {
  pub(crate) seen: Option<bool>,
  pub(crate) flagged: Option<bool>,
}

impl FlagWrite {
  fn restore(self, prior: Flags) -> Self {
    Self {
      seen: self.seen.filter(|value| *value != prior.seen).map(|_| prior.seen),
      flagged: self
        .flagged
        .filter(|value| *value != prior.flagged)
        .map(|_| prior.flagged),
    }
  }
}

/// An undo must not target a replacement copy with the same Message-ID, even after a mailbox reset.
#[derive(Clone, Copy)]
pub(crate) struct Source<'a> {
  pub(crate) path: &'a str,
  pub(crate) copies: Option<&'a HashSet<&'a str>>,
}

impl Source<'_> {
  pub(super) fn matches(self, account: &MailAccount, id: i64, location: &Location) -> bool {
    self.path == location.mailbox_path
      && self.copies.is_none_or(|copies| {
        location.uidvalidity.is_some_and(|generation| {
          copies.contains(copy_identifier(account, id, location.mailbox_id, generation, location.uid).as_str())
        })
      })
  }
}

pub(super) fn copy_identifier(account: &MailAccount, id: i64, mailbox: i64, generation: u32, uid: u32) -> String {
  URL_SAFE_NO_PAD.encode(format!("{}/{id}/{mailbox}/{generation}/{uid}", account.identifier()))
}

/// The exact mailbox copy to reverse, not a search or a guess at the next primary location.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Undo {
  Move {
    source: String,
    destination: String,
    drops_labels: bool,
  },
  Flags {
    source: String,
    write: FlagWrite,
  },
}

/// A failed copy does not erase successful changes to other copies of the same message.
#[derive(Debug)]
pub(crate) struct ItemOutcome {
  pub(crate) message_id: i64,
  pub(crate) changes: Vec<(Undo, String)>,
  pub(crate) would_change: bool,
  pub(crate) error: Option<MailError>,
}

pub(super) type Outcomes = BTreeMap<i64, ItemOutcome>;

pub(super) fn guarded<'a>(account: &'a MailAccount, ids: &[i64]) -> (Outcomes, Vec<MessageGuard<'a>>) {
  let mut guards = Vec::with_capacity(ids.len());
  let mut results: Outcomes = ids
    .iter()
    .map(|&message_id| {
      (
        message_id,
        ItemOutcome {
          message_id,
          changes: Vec::new(),
          would_change: false,
          error: None,
        },
      )
    })
    .collect();
  for (&id, item) in &mut results {
    match account.guard_message(id) {
      Ok(guard) => guards.push(guard),
      Err(error) => item.error = Some(error),
    }
  }
  (results, guards)
}

pub(super) fn ordered(ids: &[i64], mut outcomes: Outcomes) -> Vec<ItemOutcome> {
  ids.iter().filter_map(|id| outcomes.remove(id)).collect()
}

pub(super) fn source_changed() -> MailError {
  MailError::new(
    "source_mailbox_changed",
    "the original copy in source_mailbox is missing, replaced, or ambiguous; check its current location. Nothing was changed",
  )
}

fn unconfirmed() -> MailError {
  MailError::new(
    "flags_unconfirmed",
    "the server did not confirm these flags; they may have changed. Check before retrying",
  )
}

impl MailAccount {
  pub(super) fn flag_source<'a>(
    &self,
    detail: &'a abridge_mail_store::MessageDetail,
    source: Option<Source<'_>>,
  ) -> Option<&'a Location> {
    match source {
      Some(source) => detail
        .locations
        .iter()
        .find(|l| !l.flags.deleted && source.matches(self, detail.id, l)),
      None => super::locate::primary_location(detail).ok(),
    }
  }

  /// Gmail shares flags across labels. Other servers can have a different prior state in each mailbox.
  pub(crate) fn set_flags(
    self: &Arc<Self>,
    message_ids: &[i64],
    write: FlagWrite,
    source: Option<Source<'_>>,
    dry_run: bool,
    scope: Option<super::approval::CheckedBatch<'_>>,
  ) -> MailResult<Vec<ItemOutcome>> {
    self.require_write()?;
    if write == FlagWrite::default() {
      return Err(MailError::new(
        "invalid_arguments",
        "pass read and/or flagged; nothing was changed",
      ));
    }
    let (mut results, _guards) = guarded(self, message_ids);
    if let Some(check) = scope {
      check.scope.recheck(self)?;
    }
    let mut groups = Groups::new();
    let gmail = self.is_gmail();
    let mut mirrors = Vec::new();
    for (&id, item) in &mut results {
      if item.error.is_some() {
        continue;
      }
      let detail = match self.readable_message(id) {
        Ok(detail) => detail,
        Err(error) => {
          item.error = Some(error);
          continue;
        }
      };
      if let Some(check) = scope {
        check.scope.check_message(&detail)?;
      }
      let primary = self.flag_source(&detail, source);
      let Some(primary) = primary else {
        item.error = Some(source_changed());
        continue;
      };
      for location in detail.locations.iter().filter(|l| !l.flags.deleted) {
        if gmail && location != primary {
          mirrors.push((id, location.mailbox_id, location.uid));
        } else if gmail || source.is_none_or(|source| source.matches(self, id, location)) {
          Group::add(&mut groups, location, id);
        }
      }
    }
    for group in groups.into_values().flatten() {
      group.execute(self, &mut results, unconfirmed, async |session, group, results| {
        self.flags_at(session, group, write, dry_run, results, scope).await
      });
    }
    if !dry_run && !mirrors.is_empty() {
      let edit = FlagEdit {
        seen: write.seen,
        flagged: write.flagged,
        ..FlagEdit::default()
      };
      for (id, mailbox_id, uid) in mirrors {
        if let Some(item) = results.get_mut(&id)
          && item.error.is_none()
          && let Err(error) = self.cache.write(|store| store.edit_flags(mailbox_id, &[uid], edit))
        {
          item.error = Some(error.to_mail());
        }
      }
    }
    Ok(ordered(message_ids, results))
  }

  async fn flags_at(
    &self,
    session: &mut Session,
    group: &mut Group,
    write: FlagWrite,
    dry_run: bool,
    results: &mut Outcomes,
    scope: Option<super::approval::CheckedBatch<'_>>,
  ) -> MailResult<()> {
    let mut current = group.live(session, results).await?;
    let generation = group.location.uidvalidity.ok_or_else(source_changed)?;
    if dry_run {
      for &(uid, id) in &group.uids {
        if let Some(prior) = current.get(&uid)
          && write.restore(prior.flags) != FlagWrite::default()
          && let Some(item) = results.get_mut(&id)
        {
          item.would_change = true;
        }
      }
      return Ok(());
    }
    // A previous client may already have applied this change since our last sync.
    let unchanged: Vec<_> = current
      .values()
      .filter(|prior| write.restore(prior.flags) == FlagWrite::default())
      .copied()
      .collect();
    if !unchanged.is_empty() {
      self
        .cache
        .write(|store| store.set_flags(group.location.mailbox_id, &unchanged))
        .map_err(|error| error.to_mail())?;
    }
    // +FLAGS and -FLAGS are separate commands. Publish and cache each before awaiting the other.
    for adding in [true, false] {
      let part = FlagWrite {
        seen: write.seen.filter(|value| *value == adding),
        flagged: write.flagged.filter(|value| *value == adding),
      };
      if part == FlagWrite::default() {
        continue;
      }
      let mut pending = BTreeMap::new();
      for &(uid, id) in &group.uids {
        if let Some(prior) = current.get(&uid) {
          let restore = part.restore(prior.flags);
          if restore != FlagWrite::default() {
            pending.insert(uid, (id, restore));
          }
        }
      }
      if pending.is_empty() {
        continue;
      }
      let flags: &[Flag] = match (part.seen, part.flagged) {
        (Some(_), Some(_)) => &[Flag::Seen, Flag::Flagged],
        (Some(_), None) => &[Flag::Seen],
        (None, Some(_)) => &[Flag::Flagged],
        (None, None) => continue,
      };
      let (add, remove): (&[Flag], &[Flag]) = if adding { (flags, &[]) } else { (&[], flags) };
      if let Some(check) = scope {
        check.execution.start()?;
      }
      group.writing = UidSet::from_uids(pending.keys().copied());
      let updates = session.store_flags(&group.writing, add, remove).await;
      group.writing = UidSet::new();
      let updates = match updates {
        Ok(updates) => updates,
        Err(error) => {
          for (_, (id, _)) in pending {
            if let Some(item) = results.get_mut(&id) {
              item.error = Some(match error {
                abridge_mail_net::MailNetError::CommandRejected { .. } => MailError::net_write(&error),
                _ => unconfirmed(),
              });
            }
          }
          continue;
        }
      };
      let mut changes = Vec::new();
      for update in &updates {
        let change = convert::flag_change(update);
        if let Some((id, restore)) = pending.remove(&change.uid)
          && let Some(item) = results.get_mut(&id)
        {
          if !change.flags.deleted && part.restore(change.flags) == FlagWrite::default() {
            let undo = Undo::Flags {
              source: group.location.mailbox_path.clone(),
              write: restore,
            };
            item.changes.push((
              undo,
              copy_identifier(self, id, group.location.mailbox_id, generation, change.uid),
            ));
          } else {
            item.error = Some(unconfirmed());
          }
          if change.flags.deleted {
            current.remove(&change.uid);
          } else {
            current.insert(change.uid, change);
          }
          changes.push(change);
        }
      }
      for (uid, (id, _)) in pending {
        current.remove(&uid);
        if let Some(item) = results.get_mut(&id) {
          item.error = Some(unconfirmed());
        }
      }
      self
        .cache
        .write(|store| store.set_flags(group.location.mailbox_id, &changes))
        .map_err(|error| error.to_mail())?;
    }
    Ok(())
  }
}
