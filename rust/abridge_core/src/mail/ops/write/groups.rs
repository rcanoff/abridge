//! One live mailbox generation and at most one wire chunk per write. A completed chunk must be recorded before
//! awaiting another one: the server can reject it, disconnect, or be interrupted by shutdown.

use std::collections::{BTreeMap, HashMap};

use abridge_mail_net::imap::UidSet;
use abridge_mail_store::{FlagChange, Location};

use super::Outcomes;
use crate::mail::account::MailAccount;
use crate::mail::convert;
use crate::mail::error::{MailError, MailResult};
use crate::mail::ops::{select_location, session};
use crate::mail::transport::Session;

pub(crate) struct Group {
  pub(crate) location: Location,
  pub(crate) uids: Vec<(u32, i64)>,
  pub(crate) writing: UidSet,
}

pub(crate) type Groups = BTreeMap<(i64, Option<u32>), Vec<Group>>;

impl Group {
  pub(crate) fn add(groups: &mut Groups, location: &Location, id: i64) {
    let chunks = groups.entry((location.mailbox_id, location.uidvalidity)).or_default();
    if let Some(last) = chunks.last_mut()
      && last.uids.len() < UidSet::SINGLE_COMMAND_LIMIT
    {
      last.uids.push((location.uid, id));
    } else {
      chunks.push(Group {
        location: location.clone(),
        uids: vec![(location.uid, id)],
        writing: UidSet::new(),
      });
    }
  }

  pub(crate) fn set(&self) -> UidSet {
    UidSet::from_uids(self.uids.iter().map(|(uid, _)| *uid))
  }

  pub(crate) fn execute(
    mut self,
    account: &MailAccount,
    results: &mut Outcomes,
    unconfirmed: fn() -> MailError,
    run: impl AsyncFnOnce(&mut Session, &mut Group, &mut Outcomes) -> MailResult<()>,
  ) {
    let outcome = account.block_on(async {
      let mut guard = account.connected_session().await?;
      run(session(&mut guard)?, &mut self, results).await
    });
    if let Err(error) = outcome {
      let interrupted = !self.writing.is_empty();
      let error = if interrupted { unconfirmed() } else { error };
      for (uid, id) in self.uids {
        if (!interrupted || self.writing.contains(uid))
          && let Some(item) = results.get_mut(&id)
        {
          item.error = Some(error.clone());
        }
      }
    }
  }

  /// Preview and execution use the same server-side eligibility test, without changing any flags.
  pub(crate) async fn live(
    &mut self,
    session: &mut Session,
    results: &mut Outcomes,
  ) -> MailResult<HashMap<u32, FlagChange>> {
    if self.location.uidvalidity.is_none() {
      return Err(MailError::mailbox_changed(&self.location.mailbox_path));
    }
    select_location(session, &self.location).await?;
    let fetched = session
      .fetch_flags(&self.set(), None)
      .await
      .map_err(|error| MailError::net(&error))?;
    let current: HashMap<_, _> = fetched
      .updates
      .iter()
      .filter(|update| !update.flags.deleted)
      .map(|update| (update.uid, convert::flag_change(update)))
      .collect();
    self.uids.retain(|(uid, id)| {
      if current.contains_key(uid) {
        return true;
      }
      if let Some(item) = results.get_mut(id) {
        item.error = Some(MailError::not_on_server());
      }
      false
    });
    Ok(current)
  }
}
