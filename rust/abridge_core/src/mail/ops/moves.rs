//! Moves and moving to Trash. COPYUID binds the selected source to its new destination UID; never reconstruct a
//! move from matching subjects or from the position of a message in the destination.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use abridge_mail_store::{LocationMove, Mailbox, MailboxRole, SyncDelta};

use super::approval::{CheckedBatch, Destination};
use super::locate::primary_location;
use super::write::groups::{Group, Groups};
use super::write::{ItemOutcome, Outcomes, Source, Undo, copy_identifier, guarded, ordered, source_changed};
use crate::mail::account::MailAccount;
use crate::mail::error::{MailError, MailResult};
use crate::mail::transport::Session;

struct MovePlan<'a> {
  target: Option<&'a Mailbox>,
  source: Option<Source<'a>>,
  archive: bool,
  dry_run: bool,
  scope: Option<CheckedBatch<'a>>,
}

impl MailAccount {
  pub(super) fn move_source<'a>(
    &self,
    detail: &'a abridge_mail_store::MessageDetail,
    source: Option<Source<'_>>,
    archive: bool,
  ) -> Option<&'a abridge_mail_store::Location> {
    let mut live = detail.locations.iter().filter(|l| !l.flags.deleted);
    if archive {
      live
        .find(|l| l.mailbox_role == Some(MailboxRole::Inbox))
        .filter(|l| source.is_none_or(|s| s.matches(self, detail.id, l)))
    } else if let Some(source) = source {
      let mut matches = live.filter(|l| source.matches(self, detail.id, l));
      matches.next().filter(|_| matches.next().is_none())
    } else if self.is_gmail() {
      live.min_by_key(|l| {
        (
          l.mailbox_role != Some(MailboxRole::Inbox),
          l.mailbox_role == Some(MailboxRole::AllMail),
        )
      })
    } else {
      primary_location(detail).ok()
    }
  }

  pub(crate) fn move_destination(&self, destination: &str, source: Option<Source<'_>>) -> MailResult<Option<Mailbox>> {
    let restoring = source.is_some_and(|source| source.copies.is_some());
    if !restoring && self.is_gmail() && destination.trim().eq_ignore_ascii_case("archive") {
      return self
        .read(|store| store.mailbox_by_role(MailboxRole::AllMail))?
        .map(Some)
        .ok_or_else(|| {
          MailError::new(
            "mailbox_not_found",
            "this Gmail account lists no All Mail mailbox yet; try again after the next sync. Nothing was changed",
          )
        });
    }
    // An old path must not resolve to a different mailbox by role or case folding.
    Ok(
      self
        .resolve_mailbox(destination)?
        .filter(|target| !restoring || target.path == destination),
    )
  }

  pub(crate) fn move_messages(
    self: &Arc<Self>,
    message_ids: &[i64],
    destination: &str,
    source: Option<Source<'_>>,
    create: bool,
    dry_run: bool,
    scope: Option<CheckedBatch<'_>>,
  ) -> MailResult<Vec<ItemOutcome>> {
    self.require_write()?;
    let (results, guards) = guarded(self, message_ids);
    if guards.is_empty() {
      return Ok(ordered(message_ids, results));
    }
    let restoring = source.is_some_and(|source| source.copies.is_some());
    if let Some(check) = scope {
      check.scope.recheck(self)?;
    }
    let expected = scope.and_then(|check| check.scope.destination.as_ref());
    let mut target = self.move_destination(destination, source)?;
    if let Some(expected) = expected {
      expected.check_choice(target.as_ref())?;
    }
    if target.is_none() && create && !dry_run && !restoring {
      target = Some(self.ensure_mailbox(destination, scope)?);
    }
    if target.is_none() {
      if !create || restoring {
        let known: Vec<_> = self
          .read(|store| store.mailboxes())?
          .into_iter()
          .map(|mailbox| mailbox.path)
          .collect();
        return Err(crate::mail::mailbox_ref::mailbox_not_found(&known, destination));
      }
      if destination.trim().is_empty() || destination.trim().chars().any(char::is_control) {
        return Err(MailError::new(
          "invalid_arguments",
          "pass mailbox as a path without control characters; nothing was created or moved",
        ));
      }
    }
    let archive = self.is_gmail()
      && !restoring
      && target
        .as_ref()
        .is_some_and(|mailbox| mailbox.role == Some(MailboxRole::AllMail));
    self.move_into(
      message_ids,
      results,
      MovePlan {
        target: target.as_ref(),
        source,
        archive,
        dry_run,
        scope,
      },
    )
  }

  /// Moves to the account's Trash role, not a similarly named folder.
  pub(crate) fn trash_messages(
    self: &Arc<Self>,
    message_ids: &[i64],
    dry_run: bool,
    scope: Option<CheckedBatch<'_>>,
  ) -> MailResult<Vec<ItemOutcome>> {
    self.require_write()?;
    let (results, guards) = guarded(self, message_ids);
    if guards.is_empty() {
      return Ok(ordered(message_ids, results));
    }
    if let Some(check) = scope {
      check.scope.recheck(self)?;
    }
    let trash = self
      .read(|store| store.mailbox_by_role(MailboxRole::Trash))?
      .ok_or_else(|| {
        MailError::new(
          "no_trash_mailbox",
          "this account has no Trash mailbox; move the messages to another mailbox instead. Nothing was changed",
        )
      })?;
    if let Some(expected) = scope.and_then(|check| check.scope.destination.as_ref()) {
      expected.check_choice(Some(&trash))?;
    }
    self.move_into(
      message_ids,
      results,
      MovePlan {
        target: Some(&trash),
        source: None,
        archive: false,
        dry_run,
        scope,
      },
    )
  }

  fn move_into(
    self: &Arc<Self>,
    message_ids: &[i64],
    mut results: Outcomes,
    plan: MovePlan<'_>,
  ) -> MailResult<Vec<ItemOutcome>> {
    let MovePlan {
      target,
      source,
      archive,
      dry_run,
      scope,
    } = plan;
    let mut groups = Groups::new();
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
      let mut live = detail.locations.iter().filter(|l| !l.flags.deleted);
      if archive && !live.clone().any(|l| l.mailbox_role == Some(MailboxRole::Inbox)) {
        continue;
      }
      let location = self.move_source(&detail, source, archive);
      let Some(location) = location else {
        item.error = Some(source_changed());
        continue;
      };
      // Restoring one of two ordinary IMAP copies may legitimately put it alongside its twin.
      let restore_copy = !self.is_gmail() && source.is_some_and(|source| source.copies.is_some());
      if !archive
        && target.is_some_and(|target| {
          target.id == location.mailbox_id || (!restore_copy && live.any(|l| l.mailbox_id == target.id))
        })
      {
        continue;
      }
      Group::add(&mut groups, location, id);
    }
    for group in groups.into_values().flatten() {
      group.execute(self, &mut results, unconfirmed, async |session, group, results| {
        self.move_group(session, group, target, dry_run, results, scope).await
      });
    }
    Ok(ordered(message_ids, results))
  }

  async fn move_group(
    &self,
    session: &mut Session,
    group: &mut Group,
    target: Option<&Mailbox>,
    dry_run: bool,
    results: &mut Outcomes,
    scope: Option<CheckedBatch<'_>>,
  ) -> MailResult<()> {
    group.live(session, results).await?;
    if dry_run || group.uids.is_empty() {
      for (_, id) in &group.uids {
        if let Some(item) = results.get_mut(id) {
          item.would_change = true;
        }
      }
      return Ok(());
    }
    let destination = target.ok_or_else(unconfirmed)?;
    let drops_labels = self.is_gmail() && matches!(destination.role, Some(MailboxRole::Trash | MailboxRole::Junk));
    if let Some(check) = scope {
      Destination::existing(destination).check_live(session).await?;
      check.scope.check_labels(session, group).await?;
      check.execution.start()?;
    }
    group.writing = group.set();
    let outcome = session.move_messages(&group.writing, &destination.path).await;
    group.writing = Default::default();
    let outcome = outcome.map_err(|error| match error {
      abridge_mail_net::MailNetError::MailboxNotFound { .. }
      | abridge_mail_net::MailNetError::CommandRejected {
        command: "MOVE" | "COPY",
        ..
      } => MailError::net_write(&error),
      // COPY can already have succeeded when a later STORE or EXPUNGE fails.
      _ => unconfirmed(),
    })?;
    let validity = outcome
      .destination_uidvalidity
      .filter(|v| destination.uidvalidity.is_none_or(|cached| cached == *v))
      .ok_or_else(unconfirmed)?;
    if !outcome.removed_from_source {
      return Err(unconfirmed());
    }
    let uids: HashMap<_, _> = outcome.uid_map.into_iter().collect();
    let confirmed = self.cache_move(group, destination, validity, &uids, drops_labels)?;
    for &(uid, id) in &group.uids {
      if let Some(item) = results.get_mut(&id) {
        if let Some(&new_uid) = uids.get(&uid).filter(|_| confirmed.contains(&uid)) {
          let undo = Undo::Move {
            source: destination.path.clone(),
            destination: group.location.mailbox_path.clone(),
            drops_labels,
          };
          item
            .changes
            .push((undo, copy_identifier(self, id, destination.id, validity, new_uid)));
        } else {
          item.error = Some(unconfirmed());
        }
      }
    }
    Ok(())
  }

  fn cache_move(
    &self,
    group: &Group,
    target: &Mailbox,
    validity: u32,
    uids: &HashMap<u32, u32>,
    drops_labels: bool,
  ) -> MailResult<HashSet<u32>> {
    let source = &group.location;
    self
      .cache
      .write(|store| {
        let Some(current) = store.resolve_mailbox(&target.path)? else {
          return Ok(HashSet::new());
        };
        if current.id != target.id || current.uidvalidity.is_some_and(|v| v != validity) {
          return Ok(HashSet::new());
        }
        // A newly created mailbox has not been selected yet. Its first COPYUID establishes the generation.
        if current.uidvalidity.is_none() {
          store.apply_delta(
            target.id,
            &SyncDelta {
              uidvalidity: validity,
              ..SyncDelta::default()
            },
          )?;
        }
        let mut moves = Vec::new();
        let mut dropped = Vec::new();
        for &(uid, id) in &group.uids {
          let Some(&new_uid) = uids.get(&uid) else { continue };
          if store.message_at(source.mailbox_id, uid)? != Some(id) {
            continue;
          }
          match store.message_at(target.id, new_uid)? {
            // Gmail's All Mail already has this message. Only remove the old label.
            Some(existing) if existing == id => dropped.push(uid),
            Some(_) => continue,
            None => moves.push(LocationMove {
              uid,
              new_uid: Some(new_uid),
            }),
          }
        }
        store.remove_locations(source.mailbox_id, &dropped)?;
        store.move_locations(source.mailbox_id, target.id, &moves)?;
        let mut confirmed = HashSet::new();
        for &(uid, id) in &group.uids {
          let Some(&new_uid) = uids.get(&uid) else { continue };
          if store.message_at(target.id, new_uid)? != Some(id) {
            continue;
          }
          confirmed.insert(uid);
          if drops_labels && let Some(detail) = store.message(id)? {
            for location in detail.locations.iter().filter(|l| l.mailbox_id != target.id) {
              store.remove_locations(location.mailbox_id, &[location.uid])?;
            }
          }
        }
        Ok(confirmed)
      })
      .map_err(|_| unconfirmed())
  }
}

fn unconfirmed() -> MailError {
  MailError::new(
    "move_unconfirmed",
    "the server may have moved this message, but its destination could not be confirmed; check after sync before retrying",
  )
}
