//! `mail_list_threads`: the newest threads of one mailbox or of `all`, optionally only those with unread mail or
//! with an attachment of one kind, merged across accounts. Before answering, the page's newest messages whose body
//! is not cached yet are fetched (bounded), so cards carry a snippet; `include_body` adds that text.

use std::sync::Arc;
use std::time::Instant;

use abridge_mail_store::{MAX_PAGE_LIMIT, SearchQuery, ThreadDetail, ThreadListQuery, ThreadSummary};
use serde_json::{Map, Value, json};

use super::args;
use super::cards::{self, Bodies};
use super::ident::{self, IdKind};
use super::kinds;
use super::list::{account_error, mailbox_not_found};
use super::scope::{self, Scope};
use super::search;
use super::shape;
use super::sync_note::{NoteFor, sync_note};
use crate::mail::account::MailAccount;
use crate::mail::error::MailResult;
use crate::mail::ops::prefetch::PREFETCH_BUDGET;
use crate::mail::runtime::MailRuntime;

const DEFAULT_THREADS: usize = 25;
const MAX_THREADS: usize = 100;
/// Compact cards are about a third the size, so a compact page may hold twice as many.
pub(super) const MAX_COMPACT_THREADS: usize = 200;

struct Entry {
  account: Arc<MailAccount>,
  summary: ThreadSummary,
  /// Counts summed over several mailboxes: show the thread's own counts and its mailboxes.
  across: bool,
  /// The one mailbox listed, whose location flags the card's unread and flagged counts use.
  mailbox_id: Option<i64>,
}

pub(super) fn list_threads(runtime: &MailRuntime, arguments: &Value) -> MailResult<Value> {
  let accounts = args::accounts(runtime, arguments)?;
  let explicit = accounts.len() == 1;
  let filter = Filter {
    unread_only: args::boolean(arguments, "unread_only").unwrap_or(false),
    after: search::date_bound(arguments, "after")?,
    before: search::date_bound(arguments, "before")?,
    min_message_count: arguments
      .get("min_message_count")
      .and_then(Value::as_u64)
      .filter(|count| *count > 1),
  };
  let unread_only = filter.unread_only;
  let kind = kinds::argument(arguments)?;
  let matching = Matching {
    kind,
    from: args::string(arguments, "from"),
    to: args::string(arguments, "to"),
    subject: args::string(arguments, "subject"),
  };
  let include_body = args::boolean(arguments, "include_body").unwrap_or(false);
  let default = if unread_only { scope::ALL } else { "inbox" };
  let reference = args::string(arguments, "mailbox").unwrap_or(default);
  let compact = args::boolean(arguments, "compact").unwrap_or(false);
  let max = if compact { MAX_COMPACT_THREADS } else { MAX_THREADS };
  let limit = args::count(arguments, "limit", DEFAULT_THREADS, max).max(1);
  let offset = args::count(arguments, "offset", 0, usize::MAX);
  // Only a single account can skip directly to this page. Otherwise merge each account's prefix first.
  let skip = if explicit { offset } else { 0 };
  let window = (offset - skip).saturating_add(limit);

  let mut entries = Vec::new();
  let mut total = 0_u64;
  let mut found = false;
  let mut errors = Vec::new();
  let mut elsewhere = 0_u64;
  for account in &accounts {
    scope::freshen(account, Some(reference));
    let page = scope::resolve(account, reference).and_then(|resolved| {
      let Some(resolved) = resolved else {
        return Ok(None);
      };
      let (threads, count) = page_of(account, &resolved, matching, filter, skip, window)?;
      let short = unread_only && !matching.any() && count < limit as u64;
      let unread_elsewhere = match &resolved {
        Scope::One(mailbox) if short => {
          let others: Vec<i64> = scope::everyday_mailboxes(account)?
            .into_iter()
            .filter(|other| other.id != mailbox.id)
            .map(|other| other.id)
            .collect();
          let query = ThreadListQuery {
            mailbox_ids: others,
            unread_only: true,
            ..filter.query()
          };
          account.read(|store| store.list_threads(&query))?.total
        }
        _ => 0,
      };
      let mailbox_id = resolved.flag_mailbox();
      Ok(Some((
        threads,
        count,
        resolved.is_all() || matching.any(),
        unread_elsewhere,
        mailbox_id,
      )))
    });
    match page {
      Ok(Some((threads, count, across, unread_elsewhere, mailbox_id))) => {
        found = true;
        total += count;
        elsewhere += unread_elsewhere;
        entries.extend(threads.into_iter().map(|summary| Entry {
          account: account.clone(),
          summary,
          across,
          mailbox_id,
        }));
      }
      Ok(None) => {}
      Err(error) if explicit => return Err(error),
      Err(error) => errors.push(account_error(account, &error)),
    }
  }
  // While a message list is still loading, a mailbox not listed yet is an empty page with the note, not an error.
  if !found && errors.is_empty() && accounts.iter().all(|account| account.headers_loaded()) {
    return Err(mailbox_not_found(&accounts, reference));
  }
  entries.sort_by_key(|entry| std::cmp::Reverse(entry.summary.last_date));
  let page: Vec<Entry> = entries.into_iter().skip(offset - skip).take(limit).collect();
  let view = View {
    compact,
    several_accounts: runtime.accounts().len() > 1,
  };
  if !compact {
    prefetch(&page);
  }
  let mut bodies = Bodies::default();
  let shown: Vec<Value> = page
    .into_iter()
    .map(|entry| card(entry, include_body && !compact, view, &mut bodies))
    .collect();

  let mut object = Map::new();
  object.insert("threads".into(), Value::Array(shown));
  object.insert("total".into(), json!(total));
  let next = offset.saturating_add(limit);
  if u64::try_from(next).is_ok_and(|next| next < total) {
    object.insert("next_offset".into(), json!(next));
  }
  if elsewhere > 0 {
    object.insert("unread_elsewhere".into(), json!(elsewhere));
  }
  bodies.finish(&mut object, "threads");
  shape::put(&mut object, "sync_note", json!(sync_note(&accounts, NoteFor::Threads)));
  shape::put(&mut object, "account_errors", Value::Array(errors));
  Ok(Value::Object(object))
}

/// Which threads a page keeps. Dates apply to a thread's newest message in scope; the count to the whole thread.
#[derive(Clone, Copy)]
struct Filter {
  unread_only: bool,
  after: Option<i64>,
  before: Option<i64>,
  min_message_count: Option<u64>,
}

impl Filter {
  fn query(self) -> ThreadListQuery {
    ThreadListQuery {
      unread_only: self.unread_only,
      after: self.after,
      before: self.before,
      min_message_count: self.min_message_count,
      ..ThreadListQuery::default()
    }
  }
}

/// Message-level filters a thread list narrows by: an attachment kind, sender, recipient, or subject words.
#[derive(Clone, Copy)]
struct Matching<'a> {
  kind: Option<&'a str>,
  from: Option<&'a str>,
  to: Option<&'a str>,
  subject: Option<&'a str>,
}

impl Matching<'_> {
  const fn any(self) -> bool {
    self.kind.is_some() || self.from.is_some() || self.to.is_some() || self.subject.is_some()
  }
}

/// Apply message filters and scoped unread flags before taking the account's part of the merge window.
fn page_of(
  account: &MailAccount,
  resolved: &Scope,
  matching: Matching<'_>,
  filter: Filter,
  skip: usize,
  window: usize,
) -> MailResult<(Vec<ThreadSummary>, u64)> {
  let messages = matching.any().then(|| SearchQuery {
    mailbox_ids: resolved.mailbox_ids(),
    absent_from_mailbox_ids: resolved.absent_for_messages(),
    unread: filter.unread_only.then_some(true),
    has_attachment: matching.kind.map(|_| true),
    attachment_like: matching.kind.map(kinds::coarse),
    from: matching.from.map(str::to_owned),
    to: matching.to.map(str::to_owned),
    subject: matching.subject.map(str::to_owned),
    ..SearchQuery::default()
  });
  let query = ThreadListQuery {
    mailbox_ids: resolved.mailbox_ids(),
    absent_from_mailbox_ids: resolved.absent_for_threads(),
    offset: skip,
    limit: window,
    ..filter.query()
  };
  if messages.is_none() && !filter.unread_only && window <= MAX_PAGE_LIMIT {
    let page = account.read(|store| store.list_threads(&query))?;
    return Ok((page.threads, page.total));
  }
  let mut summaries = Vec::new();
  let total = account.read(|store| {
    store.thread_window(
      &query,
      messages.as_ref(),
      |mime, name| matching.kind.is_none_or(|kind| kinds::is(kind, mime, name, false)),
      |locations| shape::flag_locations(locations, resolved.flag_mailbox()).any(|location| !location.flags.seen),
      |summary| summaries.push(summary),
    )
  })?;
  Ok((summaries, total))
}

/// Fetches the page's newest messages whose body is not cached, per account, within one shared time budget.
fn prefetch(page: &[Entry]) {
  let deadline = Instant::now() + PREFETCH_BUDGET;
  let mut accounts: Vec<&Arc<MailAccount>> = Vec::new();
  for entry in page {
    if !accounts.iter().any(|known| Arc::ptr_eq(known, &entry.account)) {
      accounts.push(&entry.account);
    }
  }
  for account in accounts {
    let ids: Vec<i64> = page
      .iter()
      .filter(|entry| Arc::ptr_eq(&entry.account, account) && entry.summary.latest_snippet.is_none())
      .map(|entry| entry.summary.latest_message_id)
      .collect();
    let left = deadline.saturating_duration_since(Instant::now());
    if !ids.is_empty() && !left.is_zero() {
      account.prefetch_bodies(&ids, left);
    }
  }
}

/// How cards are drawn: `compact` for scans of many threads, and whether the `account` key adds anything.
#[derive(Clone, Copy)]
pub(super) struct View {
  pub(super) compact: bool,
  pub(super) several_accounts: bool,
}

/// Unread and flagged messages of a thread by the location rule: in one listed mailbox, its messages there by that
/// location's flags; across mailboxes, every message by [`shape::scoped_flags`].
fn scoped_counts(detail: &ThreadDetail, mailbox_id: Option<i64>) -> (u64, u64) {
  let flags: Vec<_> = detail
    .messages
    .iter()
    .filter(|message| {
      mailbox_id.is_none_or(|id| {
        message
          .locations
          .iter()
          .any(|location| location.mailbox_id == id && !location.flags.deleted)
      })
    })
    .map(|message| shape::scoped_flags(message, mailbox_id))
    .collect();
  (
    flags.iter().filter(|flags| !flags.seen).count() as u64,
    flags.iter().filter(|flags| flags.flagged).count() as u64,
  )
}

fn card(entry: Entry, include_body: bool, view: View, bodies: &mut Bodies) -> Value {
  let Entry {
    account,
    mut summary,
    across,
    mailbox_id,
  } = entry;
  let detail: Option<ThreadDetail> = account.read(|store| store.thread(summary.id)).ok().flatten();
  if across {
    summary.message_count = summary.thread_message_count;
  }
  if let Some(detail) = &detail {
    // Every listing path counts by the same location rule a message's own card uses.
    (summary.unread_count, summary.flagged_count) = scoped_counts(detail, mailbox_id);
  }
  let id = account.identifier();
  let latest = detail.as_ref().and_then(|detail| {
    detail
      .messages
      .iter()
      .max_by_key(|message| (message.envelope.date, message.id))
  });
  let mailboxes = || {
    detail.as_ref().map(|detail| {
      shape::mailbox_list(
        detail
          .messages
          .iter()
          .flat_map(|message| message.locations.iter())
          .filter(|location| !location.flags.deleted)
          .map(|location| (location.mailbox_path.as_str(), location.mailbox_role)),
      )
    })
  };
  if view.compact {
    let mut object = Map::new();
    shape::put(
      &mut object,
      "thread_identifier",
      json!(ident::format(IdKind::Thread, id, summary.id)),
    );
    shape::put(
      &mut object,
      "latest_message_identifier",
      json!(ident::format(IdKind::Message, id, summary.latest_message_id)),
    );
    shape::put(&mut object, "subject", json!(summary.subject));
    if let Some(latest) = latest {
      cards::put_sender(&mut object, latest);
    }
    shape::put(&mut object, "last_date", json!(shape::date(summary.last_date)));
    shape::put(&mut object, "unread", json!(summary.unread_count > 0));
    shape::put(&mut object, "flagged", json!(summary.flagged_count > 0));
    if summary.thread_message_count > 1 {
      object.insert("message_count".into(), json!(summary.thread_message_count));
    }
    let files = detail.as_ref().map_or(0, |detail| {
      detail
        .messages
        .iter()
        .flat_map(|message| message.attachments.iter())
        .filter(|file| !file.inline)
        .count()
    });
    if files > 0 {
      object.insert("attachment_count".into(), json!(files));
    }
    if across {
      shape::put(&mut object, "mailboxes", mailboxes().unwrap_or(Value::Null));
    }
    if view.several_accounts {
      shape::put(&mut object, "account", json!(id));
    }
    return Value::Object(object);
  }
  let shaped = shape::thread_summary(&account, &summary);
  let Value::Object(mut object) = shaped else {
    return shaped;
  };
  if !view.several_accounts {
    object.remove("account");
  }
  let Some(detail) = &detail else {
    bodies.put(&mut object, Err("not_cached_yet"), true, include_body);
    return Value::Object(object);
  };
  shape::put(&mut object, "participants", shape::participants(&detail.messages));
  let text = latest.map_or(Err("not_cached_yet"), cards::body_text);
  bodies.put(&mut object, text, true, include_body);
  if let Some(latest) = latest {
    cards::put_sender(&mut object, latest);
  }
  cards::put_attachments(
    &mut object,
    id,
    detail.messages.iter().flat_map(shape::ordered_attachments),
  );
  if across {
    shape::put(&mut object, "mailboxes", mailboxes().unwrap_or(Value::Null));
  }
  Value::Object(object)
}
