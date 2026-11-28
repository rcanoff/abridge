//! `sync_note`: what a response may be missing while accounts are still syncing. Two phases: the first load of every
//! mailbox's message list (lists and searches can miss whole messages), then the body backlog (body text is not
//! searchable and has no snippet yet). Counts come from [`MailAccount::status`], the one store counter.

use std::sync::Arc;

use crate::mail::account::MailAccount;
use crate::mail::status::{MailAccountState, MailAccountStatus};

/// Which response the note is for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoteFor {
  Accounts,
  Threads,
  /// A text query: body matches depend on cached bodies.
  Search,
  /// Filters alone: only a still-loading message list matters.
  Filters,
}

/// The note for `accounts`, or `None` when every one has its message list and every body cached.
pub(crate) fn sync_note(accounts: &[Arc<MailAccount>], kind: NoteFor) -> Option<String> {
  let progress: Vec<(MailAccountStatus, bool)> = accounts
    .iter()
    .map(|account| (account.status(), account.headers_loaded()))
    .collect();
  note(&progress, kind)
}

/// The note for statuses already read, each with whether its message list has been loaded once.
pub(crate) fn note(progress: &[(MailAccountStatus, bool)], kind: NoteFor) -> Option<String> {
  let mut loading = 0_usize;
  let mut listed_so_far = 0_u64;
  let mut starting = true;
  let mut cached = 0_u64;
  let mut total = 0_u64;
  for (status, headers_loaded) in progress {
    cached += status.indexed_count.min(status.message_count);
    total += status.message_count;
    if !headers_loaded {
      loading += 1;
      listed_so_far += status.message_count;
      starting &=
        status.message_count == 0 && matches!(status.state, MailAccountState::Connecting | MailAccountState::Syncing);
    }
  }
  if loading > 0 {
    let phase = if starting {
      "initial sync starting: no messages are listed yet, so an empty result is not final".to_owned()
    } else {
      format!("message list still loading ({listed_so_far} so far); results may be incomplete")
    };
    return Some(match kind {
      NoteFor::Search => format!("{phase}; body matches are limited to the {cached} messages whose body is cached"),
      NoteFor::Accounts | NoteFor::Threads | NoteFor::Filters => phase,
    });
  }
  if kind == NoteFor::Filters {
    return None;
  }
  (cached < total).then(|| match kind {
    NoteFor::Search => format!(
      "bodies of {cached} of {total} messages are cached; body matches in uncached mail are missing; subject, \
       sender, and attachment-name matches are complete"
    ),
    NoteFor::Threads => format!(
      "bodies of {cached} of {total} messages are cached; the thread list is complete, and snippets of uncached \
       mail come from bodies fetched for this page"
    ),
    NoteFor::Accounts | NoteFor::Filters => format!(
      "bodies of {cached} of {total} messages are cached; subject and sender search covers all, body search covers \
       cached messages, and snippets appear as bodies are cached"
    ),
  })
}
