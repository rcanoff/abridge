//! Which mailboxes a read covers: one mailbox (a path or role word), `all` (every mailbox but trash, junk, and
//! drafts), `everywhere` (every mailbox, junk, trash, and drafts included), or on Gmail `archive` (All Mail
//! without INBOX; `all_mail` is the whole All Mail mailbox).

use abridge_mail_store::{Mailbox, MailboxRole};

use crate::mail::account::{ArchiveStyle, MailAccount};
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
  /// Gmail's `archive`: messages in All Mail with no INBOX label (threads), and for message searches also not your
  /// own Sent or Drafts copies.
  GmailArchive {
    all_mail: Mailbox,
    inbox: Vec<i64>,
    sent_and_drafts: Vec<i64>,
  },
}

impl Scope {
  pub(crate) fn mailbox_ids(&self) -> Vec<i64> {
    match self {
      Self::One(mailbox) | Self::GmailArchive { all_mail: mailbox, .. } => vec![mailbox.id],
      Self::All(mailboxes) => mailboxes.iter().map(|mailbox| mailbox.id).collect(),
    }
  }

  /// Mailboxes a listed thread must not appear in.
  pub(crate) fn absent_for_threads(&self) -> Vec<i64> {
    match self {
      Self::GmailArchive { inbox, .. } => inbox.clone(),
      _ => Vec::new(),
    }
  }

  /// Mailboxes a found message must not be in.
  pub(crate) fn absent_for_messages(&self) -> Vec<i64> {
    match self {
      Self::GmailArchive {
        inbox, sent_and_drafts, ..
      } => inbox.iter().chain(sent_and_drafts).copied().collect(),
      _ => Vec::new(),
    }
  }

  /// The one mailbox whose location flags a card uses, when there is one.
  pub(crate) fn flag_mailbox(&self) -> Option<i64> {
    match self {
      Self::One(mailbox) | Self::GmailArchive { all_mail: mailbox, .. } => Some(mailbox.id),
      Self::All(_) => None,
    }
  }

  pub(crate) const fn is_all(&self) -> bool {
    matches!(self, Self::All(_) | Self::GmailArchive { .. })
  }
}

/// Gmail's `archive` scope on an account using labels; `None` on other accounts.
fn gmail_archive(account: &MailAccount, reference: &str) -> MailResult<Option<Scope>> {
  if account.archive_style() != ArchiveStyle::GmailAllMail || !reference.trim().eq_ignore_ascii_case("archive") {
    return Ok(None);
  }
  let mailboxes = account.read(|store| store.mailboxes())?;
  let ids = |roles: &[MailboxRole]| -> Vec<i64> {
    mailboxes
      .iter()
      .filter(|mailbox| mailbox.role.is_some_and(|role| roles.contains(&role)))
      .map(|mailbox| mailbox.id)
      .collect()
  };
  let inbox = ids(&[MailboxRole::Inbox]);
  let sent_and_drafts = ids(&[MailboxRole::Sent, MailboxRole::Drafts]);
  Ok(
    mailboxes
      .iter()
      .find(|mailbox| mailbox.role == Some(MailboxRole::AllMail))
      .cloned()
      .map(|all_mail| Scope::GmailArchive {
        all_mail,
        inbox,
        sent_and_drafts,
      }),
  )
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
  if let Some(archive) = gmail_archive(account, reference)? {
    return Ok(Some(archive));
  }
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
