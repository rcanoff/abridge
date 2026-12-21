//! Which messages a bulk tool acts on: `message_identifiers` and/or `thread_identifiers`, or a `search` object with
//! the `mail_search_messages` arguments meaning every message that matches (not a page). A `search` must narrow by
//! something besides `mailbox` and `account`. At most `cap` messages are taken, oldest or newest first; the rest is
//! counted in `remaining` so the caller can repeat.

use std::sync::Arc;

use abridge_mail_store::{MAX_PAGE_LIMIT, SearchCandidate, SearchQuery, TermMatch};
use serde_json::{Value, json};

use super::args::{self, invalid};
use super::ident;
use super::kinds;
use super::list::mailbox_not_found;
use super::search::{base_query, has_kind, scoped};
use super::search_rank::{self, fts_words, strict_query};
use crate::mail::account::MailAccount;
use crate::mail::error::MailResult;
use crate::mail::runtime::MailRuntime;

/// How `from` (and `to`) match, as every schema describes it.
pub(crate) const PARTY_RULE: &str = "Sender. With @ it matches the address: name@example.com exactly, @example.com or example.com any address at that domain (subdomains too). Several words match as a phrase in the display name (Apple Support does not match Apple Card Support). One word matches a word of the name or the start of an address part.";

/// Most messages one bulk call takes.
pub(crate) const SELECTION_CAP: usize = 1_000;
/// FTS drops terms without letters or numbers. Never silently turn a requested filter into a broader write.
fn validate_filters(search: &Value) -> MailResult<()> {
  let mut narrowed = false;
  for key in [
    "query",
    "from",
    "to",
    "subject",
    "after",
    "before",
    "attachment_kind",
    "account",
    "mailbox",
    "time_zone",
  ] {
    if search.get(key).is_none() {
      continue;
    }
    let text = args::string(search, key)
      .ok_or_else(|| invalid(format!("search.{key} must not be blank; nothing was changed")))?;
    if matches!(key, "query" | "from" | "to" | "subject") && !text.chars().any(char::is_alphanumeric) {
      return Err(invalid(format!(
        "include at least one letter or number in search.{key}; nothing was changed"
      )));
    }
    narrowed |= !matches!(key, "account" | "mailbox" | "time_zone");
  }
  if !narrowed
    && !["unread", "flagged", "has_attachment"]
      .iter()
      .any(|key| args::boolean(search, key).is_some())
  {
    return Err(invalid(
      "search must narrow by query, from, to, subject, after, before, unread, flagged, has_attachment, or \
       attachment_kind, not only mailbox or account; nothing was changed",
    ));
  }
  Ok(())
}

/// Selection order: by message date, then row id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SelectionOrder {
  Oldest,
  Newest,
}

/// The selected messages per account (configuration order), each account's rows in the requested order.
pub(crate) struct Selection {
  pub groups: Vec<(Arc<MailAccount>, Vec<i64>)>,
  /// Messages that matched in all.
  pub matched: usize,
  /// More matched than `cap`; only the first `cap` in order were taken.
  pub capped: bool,
  /// Matched but not taken (`matched` minus the selected count).
  pub remaining: usize,
}

/// Resolves the selection arguments: exactly one of identifiers or `search`.
pub(crate) fn resolve_selection(
  runtime: &MailRuntime,
  arguments: &Value,
  cap: usize,
  order: SelectionOrder,
) -> MailResult<Selection> {
  let by_ids = ["message_identifiers", "thread_identifiers"]
    .iter()
    .any(|key| !args::strings(arguments, key).is_empty());
  let search = arguments.get("search").filter(|value| !value.is_null());
  let entries = match (by_ids, search) {
    (true, Some(_)) => {
      return Err(invalid(
        "pass message_identifiers/thread_identifiers or search, not both; nothing was changed",
      ));
    }
    (false, None) => {
      return Err(invalid(
        "pass message_identifiers, thread_identifiers, or search (the mail_search_messages arguments); nothing was \
         changed",
      ));
    }
    (true, None) => by_identifiers(runtime, arguments)?,
    (false, Some(search)) => by_search(runtime, search)?,
  };
  Ok(take(runtime, entries, cap, order))
}

/// One selected message: its account (index in configuration order), date, and row id.
struct Entry {
  account: usize,
  date: i64,
  row: i64,
}

fn account_index(runtime: &MailRuntime, account: &Arc<MailAccount>) -> usize {
  runtime
    .accounts()
    .iter()
    .position(|known| Arc::ptr_eq(known, account))
    .unwrap_or(usize::MAX)
}

fn by_identifiers(runtime: &MailRuntime, arguments: &Value) -> MailResult<Vec<Entry>> {
  let mut entries = Vec::new();
  for (account, rows) in ident::resolve_messages(runtime, arguments)? {
    let index = account_index(runtime, &account);
    for row in rows {
      // An unknown row still goes through, so the tool reports it per message.
      let date = account.message_detail(row).map_or(0, |detail| detail.envelope.date);
      entries.push(Entry {
        account: index,
        date,
        row,
      });
    }
  }
  Ok(entries)
}

fn by_search(runtime: &MailRuntime, search: &Value) -> MailResult<Vec<Entry>> {
  if !search.is_object() {
    return Err(invalid(
      "search must be an object with mail_search_messages arguments, such as {\"from\": \"verizon\"}; nothing was \
       changed",
    ));
  }
  validate_filters(search)?;
  let kind = kinds::argument(search)?;
  let base = SearchQuery {
    newest_first: true,
    limit: MAX_PAGE_LIMIT,
    ..base_query(search, kind)?
  };
  let query = args::string(search, "query");
  let mailbox = args::string(search, "mailbox");
  let accounts = args::accounts(runtime, search)?;
  let mut entries = Vec::new();
  let mut found = mailbox.is_none();
  for account in &accounts {
    let boxes = account.read(|store| store.mailboxes())?;
    let Some(filtered) = scoped(account, &base, mailbox, &boxes)? else {
      continue;
    };
    found = true;
    let index = account_index(runtime, account);
    for (date, row) in matches(account, &filtered, query, kind)? {
      entries.push(Entry {
        account: index,
        date,
        row,
      });
    }
  }
  if let Some(mailbox) = mailbox
    && !found
  {
    return Err(mailbox_not_found(&accounts, mailbox));
  }
  Ok(entries)
}

/// Most messages [`senders_in_scope`] counts.
const SENDER_SAMPLE: usize = 2_000;

/// For a search with `from` or `to` that matched nothing: the 10 most frequent senders (name, address, count)
/// among the newest messages of the same scope without the `from`, `to`, `subject`, and `query` filters, so the
/// sender can be corrected without another listing. They are the scope's senders, not matches. `None` without a
/// `from` or `to` filter.
pub(crate) fn senders_in_scope(runtime: &MailRuntime, arguments: &Value) -> Option<Value> {
  if args::string(arguments, "from").is_none() && args::string(arguments, "to").is_none() {
    return None;
  }
  let accounts = args::accounts(runtime, arguments).ok()?;
  let mailbox = args::string(arguments, "mailbox");
  let kind = kinds::argument(arguments).ok().flatten();
  let mut base = base_query(arguments, kind).ok()?;
  base.from = None;
  base.to = None;
  base.subject = None;
  base.limit = MAX_PAGE_LIMIT;
  let mut counts: std::collections::HashMap<String, (String, usize)> = std::collections::HashMap::new();
  for account in &accounts {
    let Ok(boxes) = account.read(|store| store.mailboxes()) else {
      continue;
    };
    let Ok(Some(filtered)) = scoped(account, &base, mailbox, &boxes) else {
      continue;
    };
    let mut offset = 0;
    while offset < SENDER_SAMPLE {
      let page_query = SearchQuery {
        offset,
        ..filtered.clone()
      };
      let Ok(page) = account.read(|store| store.search(&page_query)) else {
        break;
      };
      for candidate in &page {
        if let Some(from) = candidate.from.first() {
          let entry = counts
            .entry(from.address.to_lowercase())
            .or_insert_with(|| (super::shape::address(from), 0));
          entry.1 += 1;
        }
      }
      if page.len() < MAX_PAGE_LIMIT {
        break;
      }
      offset += page.len();
    }
  }
  let mut ranked: Vec<(String, usize)> = counts.into_values().collect();
  ranked.sort_by(|left, right| right.1.cmp(&left.1).then(left.0.cmp(&right.0)));
  Some(Value::Array(
    ranked
      .into_iter()
      .take(10)
      .map(|(sender, count)| json!({ "sender": sender, "count": count }))
      .collect(),
  ))
}

/// Every `(date, row)` of one account matching the filters and `query`, as `mail_search_messages` would find them.
fn matches(
  account: &MailAccount,
  filtered: &SearchQuery,
  query: Option<&str>,
  kind: Option<&str>,
) -> MailResult<Vec<(i64, i64)>> {
  let keep_kind = |candidate: &SearchCandidate| kind.is_none_or(|kind| has_kind(candidate, kind));
  let Some(query) = query else {
    return walk(account, filtered, |page| {
      page
        .iter()
        .filter(|c| keep_kind(c))
        .map(|c| (c.date, c.message_id))
        .collect()
    });
  };
  let strict = strict_query(query);
  let words = fts_words(query);
  let ranked = |mut page: Vec<SearchCandidate>, full: bool| -> Vec<(i64, i64)> {
    page.retain(keep_kind);
    search_rank::rank(account.identifier(), &page, &strict, full)
      .into_iter()
      .filter_map(|scored| page.get(scored.index).map(|c| (c.date, c.message_id)))
      .collect()
  };
  let mut found = if words.is_empty() {
    Vec::new()
  } else {
    let text = SearchQuery {
      text: words.clone(),
      term_match: TermMatch::Any,
      ..filtered.clone()
    };
    walk(account, &text, |page| ranked(page, true))?
  };
  if found.is_empty() {
    // As in mail_search_messages: when full-text matching finds nothing, match subjects and participants.
    found = walk(account, filtered, |page| ranked(page, words.is_empty()))?;
  }
  Ok(found)
}

/// Pages through every candidate of `query`, newest first, keeping what `keep` returns for each page.
fn walk(
  account: &MailAccount,
  query: &SearchQuery,
  mut keep: impl FnMut(Vec<SearchCandidate>) -> Vec<(i64, i64)>,
) -> MailResult<Vec<(i64, i64)>> {
  let mut out = Vec::new();
  account.read(|store| store.search_batches(query, |page| out.extend(keep(page))))?;
  Ok(out)
}

fn take(runtime: &MailRuntime, mut entries: Vec<Entry>, cap: usize, order: SelectionOrder) -> Selection {
  let mut seen = std::collections::HashSet::new();
  entries.retain(|entry| seen.insert((entry.account, entry.row)));
  entries.sort_by_key(|entry| (entry.date, entry.row));
  if order == SelectionOrder::Newest {
    entries.reverse();
  }
  let matched = entries.len();
  let taken = matched.min(cap);
  let mut groups: Vec<(Arc<MailAccount>, Vec<i64>)> = Vec::new();
  for entry in entries.into_iter().take(taken) {
    let Some(account) = runtime.accounts().get(entry.account) else {
      continue;
    };
    match groups.iter_mut().find(|(known, _)| Arc::ptr_eq(known, account)) {
      Some((_, rows)) => rows.push(entry.row),
      None => groups.push((account.clone(), vec![entry.row])),
    }
  }
  groups.sort_by_key(|(account, _)| account_index(runtime, account));
  Selection {
    groups,
    matched,
    capped: matched > taken,
    remaining: matched - taken,
  }
}

/// The input schema of the `search` selection object: the `mail_search_messages` filters and `query`.
pub(crate) fn search_schema() -> Value {
  let text = |description: &str| json!({ "type": "string", "pattern": r".*\S.*", "description": description });
  json!({
    "type": "object",
    "description": "Select all matches, not a page. Besides mailbox and account, pass at least one of query, from, to, subject, after, before, unread, flagged, has_attachment, attachment_kind. Each query, from, to and subject filter must contain a letter or number.",
    "properties": {
      "query": text("Same query syntax as mail_search_messages."),
      "account": text("account_identifier or address from mail_list_accounts."),
      "mailbox": text("Mailbox path, role word (inbox, sent, drafts, trash, junk, archive), all (every mailbox but trash, junk, and drafts), or everywhere (every mailbox). Without it, every mailbox but trash and junk."),
      "from": text(PARTY_RULE),
      "to": text("Recipient (to, cc, bcc); same rules as from."),
      "subject": text("Words (or a quoted phrase) that must appear in the subject."),
      "after": text("On or after: YYYY-MM-DD (midnight in time_zone, else the server Mac's zone), an instant with an offset or Z, or a wall time with time_zone."),
      "before": text("Before: same forms as after."),
      "time_zone": text("IANA time zone (America/New_York) for bare dates and wall times in after and before."),
      "unread": { "type": "boolean" },
      "flagged": { "type": "boolean" },
      "has_attachment": { "type": "boolean" },
      "attachment_kind": {
        "type": "string",
        "enum": ["pdf", "photo", "document", "text", "audio", "video", "message", "file"],
        "description": "Only mail with a non-inline attachment of this kind; implies has_attachment."
      }
    },
    "additionalProperties": false
  })
}
