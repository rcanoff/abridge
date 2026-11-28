//! Which mailboxes a read covers: one mailbox (a path or role word), `all` (every mailbox but trash, junk, and
//! drafts), or `everywhere` (every mailbox, junk, trash, and drafts included).

use abridge_mail_store::{Mailbox, MailboxRole};

use crate::mail::account::MailAccount;
use crate::mail::error::MailResult;

/// The `mailbox` word for every mailbox but trash, junk, and drafts.
pub(crate) const ALL: &str = "all";
/// The `mailbox` word for every mailbox, junk, trash, and drafts included.
pub(crate) const EVERYWHERE: &str = "everywhere";

/// Whether `reference` names several mailboxes (`all` or `everywhere`).
pub(crate) fn spans_several(reference: &str) -> bool {
  is_all(reference) || reference.trim().eq_ignore_ascii_case(EVERYWHERE)
}

pub(crate) enum Scope {
  One(Mailbox),
  All(Vec<Mailbox>),
}

impl Scope {
  pub(crate) fn mailbox_ids(&self) -> Vec<i64> {
    match self {
      Self::One(mailbox) => vec![mailbox.id],
      Self::All(mailboxes) => mailboxes.iter().map(|mailbox| mailbox.id).collect(),
    }
  }

  pub(crate) const fn is_all(&self) -> bool {
    matches!(self, Self::All(_))
  }
}

pub(crate) fn is_all(reference: &str) -> bool {
  reference.trim().eq_ignore_ascii_case(ALL)
}

/// Every mailbox but trash, junk, and drafts.
pub(crate) fn everyday_mailboxes(account: &MailAccount) -> MailResult<Vec<Mailbox>> {
  Ok(
    account
      .read(|store| store.mailboxes())?
      .into_iter()
      .filter(|mailbox| {
        !matches!(
          mailbox.role,
          Some(MailboxRole::Trash | MailboxRole::Junk | MailboxRole::Drafts)
        )
      })
      .collect(),
  )
}

/// `reference` on one account; `None` when that account has no such mailbox.
pub(crate) fn resolve(account: &MailAccount, reference: &str) -> MailResult<Option<Scope>> {
  if is_all(reference) {
    return everyday_mailboxes(account).map(|mailboxes| Some(Scope::All(mailboxes)));
  }
  if reference.trim().eq_ignore_ascii_case(EVERYWHERE) {
    return Ok(Some(Scope::All(account.read(|store| store.mailboxes())?)));
  }
  Ok(account.resolve_mailbox(reference)?.map(Scope::One))
}

/// Freshness before a read of `reference` (absent: the default spanning several mailboxes). One mailbox is refreshed
/// first when its last check is stale (bounded wait); several mailboxes only ask for a background probe. Reads call
/// this; writes do not, since they update the cache from the server's answer.
pub(crate) fn freshen(account: &std::sync::Arc<MailAccount>, reference: Option<&str>) {
  match reference {
    Some(reference) if !spans_several(reference) => {
      if let Ok(Some(mailbox)) = account.resolve_mailbox(reference) {
        account.refresh_for_read(&mailbox.path);
      }
    }
    _ => account.request_probe(),
  }
}
