//! `mail_search_messages`: store candidates (FTS5 over every indexed field, plus structured filters), ranked with
//! `search_rank` (shared fuzzy syntax and `«»` excerpts, stricter short terms), merged across accounts. When the
//! full-text pass finds nothing, a fuzzy pass over subjects and participants of filtered mail catches longer
//! terms full-text prefix matching cannot. `sort` is `relevance` (score with a mild recency lift, ties by
//! date) or `newest`. Before answering, the page's messages whose body is not cached are fetched (bounded).

use std::sync::Arc;
use std::time::Instant;

use abridge_mail_store::{MAX_PAGE_LIMIT, Mailbox, MailboxRole, SearchCandidate, SearchQuery, TermMatch};
use serde_json::{Map, Value, json};

use super::args::{self, invalid};
use super::cards::{self, Bodies};
use super::ident::{self, IdKind};
use super::kinds;
use super::list::{account_error, mailbox_not_found};
use super::scope;
use super::search_rank::{self, Scored, fts_words, strict_query, with_recency};
use super::shape;
use super::sync_note::{NoteFor, sync_note};
use crate::mail::account::MailAccount;
use crate::mail::error::MailResult;
use crate::mail::ops::prefetch::PREFETCH_BUDGET;
use crate::mail::runtime::MailRuntime;

const DEFAULT_LIMIT: usize = 20;
const MAX_LIMIT: usize = 100;
/// Compact hits are about a third the size, so a compact page may hold twice as many.
const MAX_COMPACT_LIMIT: usize = 200;
const FILTERS: [&str; 11] = [
  "mailbox",
  "from",
  "to",
  "subject",
  "after",
  "before",
  "unread",
  "flagged",
  "has_attachment",
  "attachment_kind",
  "account",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort {
  Relevance,
  Newest,
}

struct Hit {
  account: Arc<MailAccount>,
  boxes: Arc<Vec<Mailbox>>,
  candidate: SearchCandidate,
  body_cached: bool,
  /// Score with the recency lift, and match evidence; `None` for filter-only hits.
  ranking: Option<(u32, Vec<Value>)>,
}

pub(crate) fn search_messages(runtime: &MailRuntime, arguments: &Value) -> MailResult<Value> {
  let query = args::string(arguments, "query");
  if query.is_none() && !FILTERS.iter().any(|key| arguments.get(*key).is_some()) {
    return Err(invalid(
      "pass query and/or a filter (account, mailbox, from, to, after, before, unread, flagged, has_attachment, \
       attachment_kind)",
    ));
  }
  let sort = match args::string(arguments, "sort").unwrap_or("relevance") {
    "relevance" => Sort::Relevance,
    "newest" => Sort::Newest,
    other => return Err(invalid(format!("sort {other:?} is not one of relevance, newest"))),
  };
  let kind = kinds::argument(arguments)?;
  let include_body = args::boolean(arguments, "include_body").unwrap_or(false);
  let compact = args::boolean(arguments, "compact").unwrap_or(false);
  let max = if compact { MAX_COMPACT_LIMIT } else { MAX_LIMIT };
  let limit = args::count(arguments, "limit", DEFAULT_LIMIT, max).max(1);
  let offset = args::count(arguments, "offset", 0, usize::MAX);
  let accounts = args::accounts(runtime, arguments)?;
  // Only a single unranked stream can skip its prefix before the cross-account merge.
  let skip = if accounts.len() == 1 && query.is_none() {
    offset
  } else {
    0
  };
  let base = SearchQuery {
    newest_first: sort == Sort::Newest,
    offset: skip,
    limit: (offset - skip).saturating_add(limit),
    ..base_query(arguments, kind)?
  };
  let mailbox = args::string(arguments, "mailbox");
  let now = crate::mail::status::now_utc();

  let mut hits = Vec::new();
  let mut total = 0_u64;
  let mut errors = Vec::new();
  let mut mailbox_found = mailbox.is_none();
  for account in &accounts {
    match search_account(account, &base, mailbox, query, kind, now) {
      Ok(Some((found, count))) => {
        mailbox_found = true;
        total += count;
        hits.extend(found);
      }
      Ok(None) => {}
      Err(error) if accounts.len() == 1 => return Err(error),
      Err(error) => errors.push(account_error(account, &error)),
    }
  }
  if let Some(mailbox) = mailbox
    && !mailbox_found
    && errors.is_empty()
    && accounts.iter().all(|account| account.headers_loaded())
  {
    return Err(mailbox_not_found(&accounts, mailbox));
  }
  sort_hits(&mut hits, base.newest_first);
  let page: Vec<Hit> = hits.into_iter().skip(offset - skip).take(limit).collect();
  if !compact {
    prefetch(&page, include_body);
  }
  let view = HitView {
    compact,
    several_accounts: runtime.accounts().len() > 1,
    several_mailboxes: mailbox.is_none_or(scope::spans_several),
    mailbox,
  };
  let mut bodies = Bodies::default();
  let messages: Vec<Value> = page
    .into_iter()
    .map(|hit| shape_hit(hit, include_body && !compact, view, &mut bodies))
    .collect();

  let mut object = Map::new();
  object.insert("messages".into(), Value::Array(messages));
  object.insert("total".into(), json!(total));
  let next = offset.saturating_add(limit);
  if u64::try_from(next).is_ok_and(|next| next < total) {
    object.insert("next_offset".into(), json!(next));
  }
  if total == 0
    && let Some(senders) = crate::mail::tools::selection::senders_in_scope(runtime, arguments)
  {
    object.insert("senders_in_scope".into(), senders);
  }
  bodies.finish(&mut object, "messages");
  let kind = if query.is_some() {
    NoteFor::Search
  } else {
    NoteFor::Filters
  };
  shape::put(&mut object, "sync_note", json!(sync_note(&accounts, kind)));
  shape::put(&mut object, "account_errors", Value::Array(errors));
  Ok(Value::Object(object))
}

fn sort_hits(hits: &mut [Hit], newest_first: bool) {
  if newest_first {
    // Sender/recipient-only matches follow the content matches, also newest first.
    hits.sort_by_key(|hit| (participant_only(hit), std::cmp::Reverse(hit.candidate.date)));
  } else {
    let score = |hit: &Hit| hit.ranking.as_ref().map_or(0, |(score, _)| *score);
    hits.sort_by(|left, right| {
      score(right)
        .cmp(&score(left))
        .then(right.candidate.date.cmp(&left.candidate.date))
    });
  }
}

/// A ranked hit whose every match is in a sender or recipient name or address.
fn participant_only(hit: &Hit) -> bool {
  hit.ranking.as_ref().is_some_and(|(_, matches)| {
    !matches.is_empty()
      && matches
        .iter()
        .all(|matched| matches!(matched["field"].as_str(), Some("from" | "to")))
  })
}

/// The store filters of `mail_search_messages` arguments (everything but `query`, `mailbox`, and `account`).
pub(crate) fn base_query(arguments: &Value, kind: Option<&str>) -> MailResult<SearchQuery> {
  Ok(SearchQuery {
    from: args::string(arguments, "from").map(str::to_owned),
    to: args::string(arguments, "to").map(str::to_owned),
    subject: args::string(arguments, "subject").map(str::to_owned),
    after: date_bound(arguments, "after")?,
    before: date_bound(arguments, "before")?,
    unread: args::boolean(arguments, "unread"),
    flagged: args::boolean(arguments, "flagged"),
    has_attachment: if kind.is_some() {
      Some(true)
    } else {
      args::boolean(arguments, "has_attachment")
    },
    attachment_like: kind.map(kinds::coarse),
    limit: MAX_PAGE_LIMIT,
    ..SearchQuery::default()
  })
}

/// Unix seconds of a bound: an instant with a numeric offset; a wall time with `time_zone`; or a `YYYY-MM-DD` day,
/// starting at midnight in `time_zone`, else in the server Mac's zone. A wall time without `time_zone` is refused: the
/// server's clock is not the caller's.
pub(crate) fn date_bound(arguments: &Value, key: &str) -> MailResult<Option<i64>> {
  use crate::datetime::{self, EventDateInput};
  let Some(text) = args::string(arguments, key) else {
    return Ok(None);
  };
  let zone = args::string(arguments, "time_zone");
  let refused = |error: &datetime::DateError| {
    invalid(format!(
      "{}. Pass {key} as YYYY-MM-DD, as an instant with an offset such as 2026-11-28T00:00:00-05:00 or \
       2026-11-28T05:00:00Z, or as a wall time with time_zone (an IANA name such as America/New_York)",
      datetime::explain(key, error).trim_start_matches("$: ")
    ))
  };
  let instant = match datetime::classify_event_date(text).map_err(|error| refused(&error))? {
    EventDateInput::Offset => text.to_owned(),
    EventDateInput::DateOnly(_) => datetime::all_day_instant(text, zone).map_err(|error| refused(&error))?,
    EventDateInput::Wall(_) => match zone {
      Some(zone) => datetime::anchor_wall_time(text, zone).map_err(|error| refused(&error))?,
      None => return Err(refused(&datetime::DateError::Invalid)),
    },
  };
  datetime::parse_iso_unix(&instant)
    .map(Some)
    .ok_or_else(|| refused(&datetime::DateError::Invalid))
}

/// `base` limited to `mailbox` (a path, role word, or all) on one account, or without it to every mailbox but
/// trash and junk; `None` when the account has no such mailbox.
pub(crate) fn scoped(
  account: &MailAccount,
  base: &SearchQuery,
  mailbox: Option<&str>,
  boxes: &[Mailbox],
) -> MailResult<Option<SearchQuery>> {
  let mut filtered = base.clone();
  match mailbox {
    Some(reference) => match scope::resolve(account, reference)? {
      Some(resolved) => {
        filtered.mailbox_ids = resolved.mailbox_ids();
        filtered.absent_from_mailbox_ids = resolved.absent_for_messages();
      }
      None => return Ok(None),
    },
    None => {
      filtered.exclude_mailbox_ids = boxes
        .iter()
        .filter(|mailbox| matches!(mailbox.role, Some(MailboxRole::Trash | MailboxRole::Junk)))
        .map(|mailbox| mailbox.id)
        .collect();
    }
  }
  Ok(Some(filtered))
}

/// Whether a candidate has a non-inline attachment of `kind`.
pub(crate) fn has_kind(candidate: &SearchCandidate, kind: &str) -> bool {
  candidate
    .attachments
    .iter()
    .any(|file| kinds::is(kind, &file.mime_type, file.filename.as_deref(), file.inline))
}

/// One account's merge window and full count; `None` when it has no such mailbox.
fn search_account(
  account: &Arc<MailAccount>,
  base: &SearchQuery,
  mailbox: Option<&str>,
  query: Option<&str>,
  kind: Option<&str>,
  now: i64,
) -> MailResult<Option<(Vec<Hit>, u64)>> {
  scope::freshen(account, mailbox);
  let boxes = Arc::new(account.read(|store| store.mailboxes())?);
  let Some(mut filtered) = scoped(account, base, mailbox, &boxes)? else {
    return Ok(None);
  };
  let hit = |mut candidate: SearchCandidate, ranking: Option<(u32, Vec<Value>)>| {
    // Only the final page needs bodies. Don't retain a mailbox's worth of indexed text while sorting.
    let body_cached = candidate.body_markdown.take().is_some();
    for file in &mut candidate.attachments {
      file.extracted_text = None;
    }
    Hit {
      account: account.clone(),
      boxes: boxes.clone(),
      candidate,
      ranking,
      body_cached,
    }
  };

  let mut hits = Vec::new();
  if query.is_none() && kind.is_none() {
    let total = account.read(|store| store.search_window(&filtered, |candidate| hits.push(hit(candidate, None))))?;
    return Ok(Some((hits, total)));
  }

  // Re-ranking and exact attachment classification can both reject SQL matches. Count only survivors.
  let strict = query.map(strict_query);
  let words = query.map(fts_words).unwrap_or_default();
  filtered.limit = 64;
  filtered.offset = 0;
  let mut total = 0_u64;
  let mut scan = |search: &SearchQuery, full: bool, hits: &mut Vec<Hit>| {
    account.read(|store| {
      store.search_batches(search, |mut batch| {
        if let Some(kind) = kind {
          batch.retain(|candidate| has_kind(candidate, kind));
        }
        if let Some(strict) = &strict {
          let scored = rank(account, batch, strict, full, now);
          total += scored.len() as u64;
          hits.extend(
            scored
              .into_iter()
              .map(|(candidate, ranking)| hit(candidate, Some(ranking))),
          );
          if hits.len() > base.limit.saturating_mul(2) {
            sort_hits(hits, base.newest_first);
            hits.truncate(base.limit);
          }
        } else {
          for candidate in batch {
            if total >= base.offset as u64 && hits.len() < base.limit {
              hits.push(hit(candidate, None));
            }
            total += 1;
          }
        }
      })
    })
  };
  if !words.is_empty() {
    filtered.text = words;
    filtered.term_match = TermMatch::Any;
    scan(&filtered, true, &mut hits)?;
  }
  if hits.is_empty() {
    // Fall back only if no full-text candidate anywhere in the account survived ranking.
    let full = filtered.text.is_empty();
    filtered.text.clear();
    scan(&filtered, full, &mut hits)?;
  }
  Ok(Some((hits, total)))
}

fn rank(
  account: &MailAccount,
  candidates: Vec<SearchCandidate>,
  query: &str,
  full: bool,
  now: i64,
) -> Vec<(SearchCandidate, (u32, Vec<Value>))> {
  let scored = search_rank::rank(account.identifier(), &candidates, query, full);
  let mut slots: Vec<Option<SearchCandidate>> = candidates.into_iter().map(Some).collect();
  scored
    .into_iter()
    .filter_map(|Scored { index, score, matches }| {
      let candidate = slots.get_mut(index)?.take()?;
      let lifted = with_recency(score, candidate.date, now);
      Some((candidate, (lifted, matches)))
    })
    .collect()
}

/// Fetches the bodies the page shows (snippets of filter-only hits, and every hit's body with `include_body`) that
/// are not cached, per account, within one shared time budget. Ranked hits show match excerpts instead.
fn prefetch(page: &[Hit], include_body: bool) {
  let deadline = Instant::now() + PREFETCH_BUDGET;
  let mut accounts: Vec<&Arc<MailAccount>> = Vec::new();
  for hit in page {
    if !accounts.iter().any(|known| Arc::ptr_eq(known, &hit.account)) {
      accounts.push(&hit.account);
    }
  }
  for account in accounts {
    let ids: Vec<i64> = page
      .iter()
      .filter(|hit| Arc::ptr_eq(&hit.account, account) && !hit.body_cached && (include_body || hit.ranking.is_none()))
      .map(|hit| hit.candidate.message_id)
      .collect();
    let left = deadline.saturating_duration_since(Instant::now());
    if !ids.is_empty() && !left.is_zero() {
      account.prefetch_bodies(&ids, left);
    }
  }
}

/// The candidate's mailboxes, inbox first, each once.
fn hit_mailboxes(boxes: &[Mailbox], candidate: &SearchCandidate) -> Value {
  let mut found: Vec<&Mailbox> = candidate
    .mailbox_ids
    .iter()
    .filter_map(|id| boxes.iter().find(|mailbox| mailbox.id == *id))
    .collect();
  found.sort_by_key(|mailbox| mailbox.role != Some(MailboxRole::Inbox));
  shape::mailbox_list(found.into_iter().map(|mailbox| (mailbox.path.as_str(), mailbox.role)))
}

/// How hits are drawn: compact for scans, which keys repeat the request's scope, and the one mailbox asked for
/// (whose location flags a hit shows).
#[derive(Clone, Copy)]
struct HitView<'a> {
  compact: bool,
  several_accounts: bool,
  several_mailboxes: bool,
  mailbox: Option<&'a str>,
}

fn shape_hit(hit: Hit, include_body: bool, view: HitView<'_>, bodies: &mut Bodies) -> Value {
  let Hit {
    account,
    boxes,
    candidate,
    ranking,
    ..
  } = hit;
  let id = account.identifier();
  // The message row as it is after this page's bodies were fetched: its text and its attachment sizes.
  let detail = account.message_detail(candidate.message_id).ok();
  let mut object = Map::new();
  shape::put(
    &mut object,
    "message_identifier",
    json!(ident::format(IdKind::Message, id, candidate.message_id)),
  );
  shape::put(
    &mut object,
    "thread_identifier",
    json!(ident::format(IdKind::Thread, id, candidate.thread_id)),
  );
  shape::put(&mut object, "subject", json!(candidate.subject));
  if view.compact {
    match &detail {
      Some(detail) => cards::put_sender(&mut object, detail),
      None => shape::put(&mut object, "from", shape::addresses(&candidate.from)),
    }
  } else {
    shape::put(&mut object, "from", shape::addresses(&candidate.from));
  }
  shape::put(&mut object, "date", json!(shape::date(candidate.date)));
  let flags = match &detail {
    Some(detail) => {
      let mailbox_id = view
        .mailbox
        .filter(|_| !view.several_mailboxes)
        .and_then(|reference| account.resolve_mailbox(reference).ok().flatten())
        .map(|mailbox| mailbox.id);
      shape::scoped_flags(detail, mailbox_id)
    }
    None => candidate.flags,
  };
  shape::put(&mut object, "unread", json!(!flags.seen));
  shape::put(&mut object, "flagged", json!(flags.flagged));
  if view.several_mailboxes {
    shape::put(&mut object, "mailboxes", hit_mailboxes(&boxes, &candidate));
  }
  if view.several_accounts {
    shape::put(&mut object, "account", json!(id));
  }
  if view.compact {
    let files = candidate.attachments.iter().filter(|file| !file.inline).count();
    if files > 0 {
      object.insert("attachment_count".into(), json!(files));
    }
    return Value::Object(object);
  }
  shape::put(&mut object, "has_attachments", json!(candidate.has_attachments));
  if let Some(detail) = &detail {
    cards::put_attachments(&mut object, id, shape::ordered_attachments(detail).into_iter());
  }
  let snippet_wanted = match ranking {
    Some((score, matches)) => {
      object.insert("score".into(), json!(score));
      shape::put(&mut object, "matches", Value::Array(matches));
      false
    }
    None => true,
  };
  let text = detail.as_ref().map_or(Err("not_cached_yet"), cards::body_text);
  bodies.put(&mut object, text, snippet_wanted, include_body);
  Value::Object(object)
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  use super::date_bound;

  #[test]
  fn date_bounds_need_an_offset_or_a_zone() {
    let bound = |arguments: serde_json::Value| date_bound(&arguments, "after");
    assert_eq!(
      bound(json!({ "after": "2026-11-28T05:00:00Z" })).unwrap(),
      Some(1_795_842_000)
    );
    assert_eq!(
      bound(json!({ "after": "2026-11-28T00:00:00-05:00" })).unwrap(),
      Some(1_795_842_000)
    );
    let wall = json!({ "after": "2026-11-28T00:00:00", "time_zone": "America/New_York" });
    assert_eq!(bound(wall).unwrap(), Some(1_795_842_000));
    let day = json!({ "after": "2026-11-28", "time_zone": "America/New_York" });
    assert_eq!(bound(day).unwrap(), Some(1_795_842_000));
    let zoneless = bound(json!({ "after": "2026-11-28T00:00:00" })).unwrap_err();
    assert_eq!(zoneless.code, "invalid_arguments");
    assert!(
      zoneless.message.contains("time_zone") && zoneless.message.contains("offset"),
      "{}",
      zoneless.message
    );
    assert!(bound(json!({ "after": "2026-11-28", "time_zone": "Mars/Olympus" })).is_err());
    assert!(bound(json!({ "after": "soon" })).is_err());
  }
}
