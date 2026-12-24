//! Mail pins refer to resolved server objects, not a mutable search, display label or mailbox role.
//! None of the cache, session or message locks may be held while the user is deciding.
use std::collections::HashMap;

use abridge_mail_store::{Envelope, Location, Mailbox, MailboxRole, MessageDetail};
use serde_json::{Value, json};

use super::session;
use super::write::{
  Source,
  groups::{Group, Groups},
};
use crate::approval::Refusal;
use crate::mail::account::MailAccount;
use crate::mail::convert;
use crate::mail::error::{MailError, MailResult};
use crate::mail::transport::Session;

#[derive(PartialEq, Eq)]
pub(crate) struct Destination {
  path: String,
  role: Option<MailboxRole>,
  existing: Option<(i64, Option<u32>)>,
}

impl Destination {
  pub(super) fn path(&self) -> &str {
    &self.path
  }

  pub(crate) fn existing(mailbox: &Mailbox) -> Self {
    Self {
      path: mailbox.path.clone(),
      role: mailbox.role,
      existing: Some((mailbox.id, mailbox.uidvalidity)),
    }
  }

  pub(crate) fn new(path: &str, role: Option<MailboxRole>) -> Self {
    Self {
      path: path.into(),
      role,
      existing: None,
    }
  }

  pub(crate) fn filing(account: &MailAccount, role: MailboxRole) -> MailResult<Self> {
    let target = match account.read(|store| store.mailbox_by_role(role))? {
      Some(mailbox) => Self::existing(&mailbox),
      None => Self::new(
        match role {
          MailboxRole::Drafts => "Drafts",
          MailboxRole::Sent => "Sent",
          _ => return Err(Refusal::Changed.into()),
        },
        Some(role),
      ),
    };
    target.check(account)?;
    Ok(target)
  }

  pub(crate) fn preview(&self) -> Value {
    json!({"mailbox":self.path, "create":self.existing.is_none(), "role":self.role.map(MailboxRole::as_str)})
  }

  pub(super) fn check_choice(&self, mailbox: Option<&Mailbox>) -> MailResult<()> {
    match mailbox {
      Some(mailbox) if &Self::existing(mailbox) == self => Ok(()),
      None if self.existing.is_none() => Ok(()),
      _ => Err(Refusal::Changed.into()),
    }
  }

  pub(super) fn check_created(&self, mailbox: &Mailbox) -> MailResult<()> {
    if self.existing.is_none() && self.path == mailbox.path && self.role == mailbox.role {
      Ok(())
    } else {
      Err(super::filing::created_unconfirmed())
    }
  }

  pub(crate) fn check(&self, account: &MailAccount) -> MailResult<()> {
    account.block_on(async {
      let mut guard = account.connected_session().await?;
      self.check_live(session(&mut guard)?).await
    })
  }

  // STATUS does not change the selected source mailbox. Check the live role as well as UIDVALIDITY:
  // servers can repurpose a path without the local cache having processed the next LIST yet.
  pub(super) async fn check_live(&self, session: &mut Session) -> MailResult<()> {
    let listed = session.list_mailboxes().await.map_err(|error| MailError::net(&error))?;
    let mailbox = listed.iter().find(|mailbox| mailbox.name == self.path);
    let role = self.role.map(convert::net_role);
    match self.existing {
      None if mailbox.is_none() && (role.is_none() || !listed.iter().any(|m| m.role == role)) => Ok(()),
      Some((_, Some(expected))) if mailbox.is_some_and(|m| m.role == role) => {
        let status = session.status(&self.path).await.map_err(|_| Refusal::Changed)?;
        if status.uidvalidity == Some(expected) {
          Ok(())
        } else {
          Err(Refusal::Changed.into())
        }
      }
      _ => Err(Refusal::Changed.into()),
    }
  }
}

pub(crate) fn message_preview(account: &MailAccount, detail: &MessageDetail) -> Value {
  let copies: Vec<_> = detail
    .locations
    .iter()
    .filter(|l| !l.flags.deleted)
    .map(|location| json!({"mailbox":location.mailbox_path,"uid":location.uid,"generation":location.uidvalidity}))
    .collect();
  json!({"identifier":format!("{}.m{}",account.identifier(),detail.id),"subject":detail.envelope.subject,
    "from":detail.envelope.from.iter().map(|a| &a.address).collect::<Vec<_>>(), "copies":copies})
}

/// Each account keeps its own target set; the first wire command claims the whole batch.
#[derive(Clone, Copy)]
pub(crate) struct CheckedBatch<'a> {
  pub(crate) scope: &'a BatchScope,
  pub(crate) execution: &'a crate::approval::Execution,
}

/// The message body is unnecessary for a flag change or move. Retain only identity and copy information.
pub(crate) struct BatchScope {
  messages: HashMap<i64, (Envelope, Vec<Location>)>,
  pub(crate) destination: Option<Destination>,
  gmail: bool,
  // Message row -> (reviewed source mailbox, all live labels). A move to Gmail Trash or Junk
  // affects the entire message, including labels that have not yet been cached on this Mac.
  labels: HashMap<i64, (i64, Vec<String>)>,
}

impl BatchScope {
  pub(crate) fn capture(
    account: &MailAccount,
    ids: &[i64],
    destination: Option<Destination>,
    source: Option<Source<'_>>,
  ) -> MailResult<(Self, Value)> {
    account.require_write()?;
    if let Some(target) = &destination {
      target.check(account)?;
    }
    let mut messages = HashMap::with_capacity(ids.len());
    let mut displayed = Vec::with_capacity(ids.len());
    let drops_labels = account.is_gmail()
      && destination
        .as_ref()
        .is_some_and(|target| matches!(target.role, Some(MailboxRole::Trash | MailboxRole::Junk)));
    let mut label_sources = Groups::new();
    for &id in ids {
      let detail = account.readable_message(id)?;
      if detail
        .locations
        .iter()
        .any(|l| !l.flags.deleted && l.uidvalidity.is_none())
      {
        return Err(Refusal::Changed.into());
      }
      let mut message = message_preview(account, &detail);
      let selected = if let Some(target) = &destination {
        let archive =
          account.is_gmail() && source.is_none_or(|s| s.copies.is_none()) && target.role == Some(MailboxRole::AllMail);
        let chosen = account.move_source(&detail, source, archive);
        if chosen.is_none() && !archive {
          return Err(Refusal::Changed.into());
        }
        chosen
      } else if account.is_gmail() {
        message["flags_apply_across_labels"] = json!(true);
        Some(account.flag_source(&detail, source).ok_or(Refusal::Changed)?)
      } else {
        None
      };
      if drops_labels {
        Group::add(&mut label_sources, selected.ok_or(Refusal::Changed)?, id);
        message["removes_from_all_mailboxes"] = json!(true);
      }
      if let Some(items) = message["copies"].as_array_mut() {
        for (copy, location) in items
          .iter_mut()
          .zip(detail.locations.iter().filter(|l| !l.flags.deleted))
        {
          let selected = if destination.is_some() || account.is_gmail() {
            drops_labels || selected == Some(location)
          } else {
            source.is_none_or(|s| s.matches(account, id, location))
          };
          copy["selected"] = json!(selected);
        }
        if destination.is_none() && !items.iter().any(|copy| copy["selected"] == true) {
          return Err(Refusal::Changed.into());
        }
      }
      displayed.push(message);
      messages.insert(id, (detail.envelope, detail.locations));
    }
    let mut labels = HashMap::new();
    if !label_sources.is_empty() {
      account.block_on(async {
        let mut guard = account.connected_session().await?;
        let session = session(&mut guard)?;
        for group in label_sources.into_values().flatten() {
          super::select_location(session, &group.location).await?;
          let mut current = session
            .fetch_gmail_labels(&group.set())
            .await
            .map_err(|error| MailError::net(&error))?;
          for (uid, id) in group.uids {
            labels.insert(
              id,
              (group.location.mailbox_id, current.remove(&uid).ok_or(Refusal::Changed)?),
            );
          }
        }
        Ok(())
      })?;
      for (id, message) in ids.iter().zip(&mut displayed) {
        message["gmail_labels_before_move"] = json!(labels.get(id).ok_or(Refusal::Changed)?.1);
      }
    }
    let preview = json!({"address":account.address(), "account":account.identifier(), "messages":displayed,
      "destination":destination.as_ref().map(Destination::preview)});
    Ok((
      Self {
        messages,
        destination,
        gmail: account.is_gmail(),
        labels,
      },
      preview,
    ))
  }

  pub(super) fn check_message(&self, detail: &MessageDetail) -> MailResult<()> {
    if self
      .messages
      .get(&detail.id)
      .is_some_and(|(envelope, locations)| *envelope == detail.envelope && *locations == detail.locations)
    {
      Ok(())
    } else {
      Err(Refusal::Changed.into())
    }
  }

  pub(crate) fn recheck(&self, account: &MailAccount) -> MailResult<()> {
    if self.gmail != account.is_gmail() {
      return Err(Refusal::Changed.into());
    }
    for &id in self.messages.keys() {
      self.check_message(&account.readable_message(id).map_err(|_| Refusal::Changed)?)?;
    }
    account.block_on(async {
      let mut guard = account.connected_session().await?;
      let session = session(&mut guard)?;
      if let Some(destination) = &self.destination {
        destination.check_live(session).await?;
      }
      self.check_sources(session).await
    })
  }

  pub(super) async fn check_sources(&self, session: &mut Session) -> MailResult<()> {
    let mut groups = Groups::new();
    for (&id, (_, locations)) in &self.messages {
      for location in locations.iter().filter(|l| !l.flags.deleted) {
        Group::add(&mut groups, location, id);
      }
    }
    check_live_groups(groups, session, Some(self)).await
  }

  pub(super) async fn check_labels(&self, session: &mut Session, group: &Group) -> MailResult<()> {
    if self.labels.is_empty() {
      return Ok(());
    }
    let selected = group.uids.iter().filter_map(|(uid, id)| {
      self
        .labels
        .get(id)
        .filter(|(mailbox, _)| *mailbox == group.location.mailbox_id)
        .map(|(_, names)| (*uid, names))
    });
    let set = abridge_mail_net::imap::UidSet::from_uids(selected.clone().map(|(uid, _)| uid));
    if set.is_empty() {
      return Ok(());
    }
    let current = session.fetch_gmail_labels(&set).await.map_err(|_| Refusal::Changed)?;
    for (uid, labels) in selected {
      if current.get(&uid) != Some(labels) {
        return Err(Refusal::Changed.into());
      }
    }
    Ok(())
  }
}

async fn check_live_groups(groups: Groups, session: &mut Session, batch: Option<&BatchScope>) -> MailResult<()> {
  for mut group in groups.into_values().flatten() {
    let expected = group.uids.len();
    group
      .live(session, &mut Default::default())
      .await
      .map_err(|_| Refusal::Changed)?;
    if group.uids.len() != expected {
      return Err(Refusal::Changed.into());
    }
    if let Some(batch) = batch {
      batch.check_labels(session, &group).await?;
    }
  }
  Ok(())
}

/// Verify every selected account before an export claims approval or creates a directory.
pub(crate) fn check_export_sources<'a>(
  items: impl Iterator<Item = (&'a MailAccount, &'a MessageDetail)>,
) -> MailResult<()> {
  let mut accounts = HashMap::new();
  for (account, detail) in items {
    let now = account.readable_message(detail.id).map_err(|_| Refusal::Changed)?;
    if now.envelope != detail.envelope || now.locations != detail.locations {
      return Err(Refusal::Changed.into());
    }
    let (_, groups) = accounts
      .entry(account.identifier())
      .or_insert_with(|| (account, Groups::new()));
    for location in now.locations.iter().filter(|l| !l.flags.deleted) {
      Group::add(groups, location, detail.id);
    }
  }
  for (account, groups) in accounts.into_values() {
    account.block_on(async {
      let mut guard = account.connected_session().await?;
      check_live_groups(groups, session(&mut guard)?, None).await
    })?;
  }
  Ok(())
}
