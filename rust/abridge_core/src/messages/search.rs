//! `messages_search_messages`: shared fuzzy ranking over message text, from an in-memory index of every message.
//!
//! The index is rebuilt when `chat.db` or its `-wal` sibling changes size or mtime, so repeat searches skip the
//! store scan and the `attributedBody` decoding. Hits are shaped from a fresh snapshot.

use rusqlite::Connection;
use serde_json::{Map, Value, json};
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::SystemTime;

use super::Context;
use super::args;
use super::contacts::Names;
use super::error::MessagesError;
use super::query::{self, SenderFilter, attachment_kind_argument, resolve_chat};
use super::rows::{self, message_text};
use super::shape::ChatInfo;
use super::store;
use crate::fuzzy::{self, Field};

const DEFAULT_LIMIT: u64 = 20;
const MAX_LIMIT: u64 = 100;
/// Longest excerpt, in characters.
const EXCERPT_CHARS: usize = 600;

struct Doc {
  rowid: i64,
  chat_rowid: Option<i64>,
  date: i64,
  from_me: bool,
  handle: Option<String>,
  text: String,
  kinds: Vec<&'static str>,
}

struct Index {
  /// Newest first, so equal scores list the newest message first.
  docs: Vec<Doc>,
  chats: HashMap<i64, ChatInfo>,
}

#[derive(Clone, PartialEq, Eq)]
struct FileStamp {
  len: u64,
  modified: SystemTime,
}

#[derive(Clone, PartialEq, Eq)]
struct StoreStamp {
  db: FileStamp,
  wal: Option<FileStamp>,
}

struct Entry {
  stamp: StoreStamp,
  index: Arc<Index>,
  generation: u64,
}

static CACHE: LazyLock<Mutex<HashMap<PathBuf, Entry>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

pub(crate) fn search_messages(path: &Path, arguments: &Value, ctx: &Context<'_>) -> Result<Value, MessagesError> {
  let query_text = args::required_string(arguments, "query")?;
  let sender = SenderFilter::read(arguments)?;
  let kind = attachment_kind_argument(arguments)?;
  let file_available = args::optional_bool(arguments, "file_available")?;
  let after = args::date_bound(arguments, "after")?;
  let before = args::date_bound(arguments, "before")?;
  let (limit, offset) = args::page(arguments, DEFAULT_LIMIT, MAX_LIMIT)?;
  let mut names = ctx.names();
  let (chat, available) = store::with_snapshot(path, |conn| {
    names.bind_handles(conn, arguments)?;
    let chat = if arguments.get("chat_identifier").is_some() || arguments.get("chat_name").is_some() {
      resolve_chat(conn, arguments, &names, false)?
    } else {
      None
    };
    let rowids = chat.as_ref().map(query::ChatSet::rowids);
    let available = if file_available {
      Some(rows::available_attachment_kinds(conn, path, rowids.as_deref())?)
    } else {
      None
    };
    Ok((chat, available))
  })?;
  let index = cached_index(path)?;
  let chat_rowids: Option<Vec<i64>> = chat.as_ref().map(query::ChatSet::rowids);
  // `from` runs the fuzzy name match once per distinct handle, not once per message.
  let mut sender_memo: HashMap<(bool, Option<&str>), bool> = HashMap::new();
  let mut selected: Vec<&Doc> = Vec::new();
  for doc in &index.docs {
    if let Some(rowids) = &chat_rowids
      && !doc.chat_rowid.is_some_and(|rowid| rowids.contains(&rowid))
    {
      continue;
    }
    if after.is_some_and(|bound| doc.date <= bound) || before.is_some_and(|bound| doc.date >= bound) {
      continue;
    }
    if let Some(available) = &available {
      if !rows::kind_matches(available.get(&doc.rowid), kind.unwrap_or("any")) {
        continue;
      }
    } else if kind.is_some_and(|kind| doc.kinds.is_empty() || (kind != "any" && !doc.kinds.contains(&kind))) {
      continue;
    }
    let key = (doc.from_me, doc.handle.as_deref());
    let keeps = *sender_memo
      .entry(key)
      .or_insert_with(|| sender.keeps(doc.from_me, doc.handle.as_deref(), &names));
    if keeps {
      selected.push(doc);
    }
  }
  let fields: Vec<Vec<Field<'_>>> = selected
    .iter()
    .map(|doc| {
      vec![Field {
        label: Cow::Borrowed("text"),
        text: &doc.text,
        weight: 1,
        per_line: true,
      }]
    })
    .collect();
  let all = fuzzy::search(&fields, query_text, 0, usize::MAX);
  let total = all.len();
  let hits: Vec<fuzzy::Hit> = all.into_iter().skip(offset).take(limit).collect();
  let rowids: Vec<i64> = hits.iter().map(|hit| selected[hit.index].rowid).collect();
  let shown = store::with_snapshot(path, |conn| {
    shape_hits(
      conn,
      ctx.read_attachments.then_some(path),
      &index,
      &hits,
      &selected,
      &rowids,
      &names,
    )
  })?;
  let mut object = Map::new();
  let count = shown.len();
  object.insert("hits".into(), Value::Array(shown));
  query::page_fields(&mut object, total, offset, count, &names);
  Ok(Value::Object(object))
}

fn shape_hits(
  conn: &Connection,
  attachment_store: Option<&Path>,
  index: &Index,
  hits: &[fuzzy::Hit],
  selected: &[&Doc],
  rowids: &[i64],
  names: &Names,
) -> Result<Vec<Value>, MessagesError> {
  let page = rows::messages_by_rowid(conn, rowids)?;
  let mut shaped: HashMap<i64, Map<String, Value>> = page
    .iter()
    .map(|row| row.rowid)
    .zip(query::shaped_messages(conn, attachment_store, &page, names)?)
    .collect();
  let mut out = Vec::with_capacity(hits.len());
  for hit in hits {
    let doc = selected[hit.index];
    let Some(mut object) = shaped.remove(&doc.rowid) else {
      continue;
    };
    if let Some(chat) = doc.chat_rowid.and_then(|rowid| index.chats.get(&rowid)) {
      object.insert("chat".into(), chat.context(names));
    }
    object.insert("score".into(), json!(hit.score));
    if !hit.matches.is_empty() {
      let excerpts: Vec<&str> = hit.matches.iter().map(|matched| matched.excerpt.as_str()).collect();
      object.insert(
        "matches".into(),
        json!([{ "field": "text", "excerpt": merged_excerpt(&doc.text, &excerpts) }]),
      );
    }
    out.push(Value::Object(object));
  }
  Ok(out)
}

/// One excerpt of the message with every matched term marked: the whole message when it is short, else the part
/// around the first match.
fn merged_excerpt(text: &str, excerpts: &[&str]) -> String {
  let chars: Vec<char> = text.chars().collect();
  let mut marked = vec![false; chars.len()];
  let mut first: Option<usize> = None;
  for excerpt in excerpts {
    let (needle, marks): (Vec<char>, Vec<bool>) = split_marks(excerpt);
    let Some(start) = find_chars(&chars, &needle) else {
      continue;
    };
    for (offset, on) in marks.iter().enumerate() {
      if *on && let Some(slot) = marked.get_mut(start + offset) {
        *slot = true;
        first = Some(first.map_or(start + offset, |at: usize| at.min(start + offset)));
      }
    }
  }
  let Some(first) = first else {
    return excerpts
      .first()
      .map(|excerpt| (*excerpt).to_owned())
      .unwrap_or_default();
  };
  let (from, to) = if chars.len() <= EXCERPT_CHARS {
    (0, chars.len())
  } else {
    let from = first.saturating_sub(EXCERPT_CHARS / 2);
    (from, (from + EXCERPT_CHARS).min(chars.len()))
  };
  let mut out = String::new();
  let mut open = false;
  for index in from..to {
    if marked[index] != open {
      out.push(if open { '»' } else { '«' });
      open = marked[index];
    }
    out.push(chars[index]);
  }
  if open {
    out.push('»');
  }
  out
}

fn split_marks(excerpt: &str) -> (Vec<char>, Vec<bool>) {
  let mut needle = Vec::new();
  let mut marks = Vec::new();
  let mut on = false;
  for character in excerpt.chars() {
    match character {
      '«' => on = true,
      '»' => on = false,
      _ => {
        needle.push(character);
        marks.push(on);
      }
    }
  }
  (needle, marks)
}

fn find_chars(haystack: &[char], needle: &[char]) -> Option<usize> {
  if needle.is_empty() || needle.len() > haystack.len() {
    return None;
  }
  haystack.windows(needle.len()).position(|window| window == needle)
}

fn build_index(conn: &Connection) -> Result<Index, MessagesError> {
  let chats: HashMap<i64, ChatInfo> = query::load_chats(conn)?
    .into_iter()
    .map(|chat| (chat.info.rowid, chat.info))
    .collect();
  let mut kinds = rows::attachment_kinds(conn, None)?;
  let mut stmt = conn.prepare(
    "SELECT m.ROWID, m.text, m.attributedBody, m.date, m.is_from_me, h.id, \
       (SELECT MIN(j.chat_id) FROM chat_message_join j WHERE j.message_id = m.ROWID) \
     FROM message m LEFT JOIN handle h ON h.ROWID = m.handle_id \
     WHERE COALESCE(m.associated_message_type, 0) = 0 AND m.item_type = 0 AND COALESCE(m.date_retracted, 0) = 0 \
     ORDER BY m.date DESC, m.ROWID DESC",
  )?;
  let mut rows = stmt.query([])?;
  let mut docs = Vec::new();
  while let Some(row) = rows.next()? {
    let text: Option<String> = row.get(1)?;
    let body: Option<Vec<u8>> = row.get(2)?;
    let text = message_text(text.as_deref(), body.as_deref());
    if text.is_empty() {
      continue;
    }
    let rowid: i64 = row.get(0)?;
    docs.push(Doc {
      rowid,
      chat_rowid: row.get(6)?,
      date: row.get::<_, Option<i64>>(3)?.unwrap_or(0),
      from_me: row.get::<_, Option<i64>>(4)?.unwrap_or(0) != 0,
      handle: row
        .get::<_, Option<String>>(5)?
        .filter(|handle| !handle.trim().is_empty()),
      text,
      kinds: kinds.remove(&rowid).unwrap_or_default(),
    });
  }
  Ok(Index { docs, chats })
}

fn cached_index(path: &Path) -> Result<Arc<Index>, MessagesError> {
  let generation = NEXT_GENERATION.fetch_add(1, Ordering::SeqCst);
  let before = store_stamp(path);
  if let Some(stamp) = &before {
    let guard = lock();
    if let Some(entry) = guard.get(path)
      && &entry.stamp == stamp
    {
      return Ok(Arc::clone(&entry.index));
    }
  }
  let index = Arc::new(store::with_snapshot(path, build_index)?);
  let after = store_stamp(path);
  // Publish only when the store did not move while the index was built, and never over a newer builder's entry.
  if let Some(stamp) = before.filter(|stamp| after.as_ref() == Some(stamp)) {
    let mut guard = lock();
    let newer = guard.get(path).is_some_and(|entry| entry.generation > generation);
    if !newer {
      guard.retain(|cached, _| cached.as_path() == path || cached.exists());
      guard.insert(
        path.to_path_buf(),
        Entry {
          stamp,
          index: Arc::clone(&index),
          generation,
        },
      );
    }
  }
  Ok(index)
}

fn lock() -> MutexGuard<'static, HashMap<PathBuf, Entry>> {
  CACHE.lock().unwrap_or_else(|err| err.into_inner())
}

fn store_stamp(path: &Path) -> Option<StoreStamp> {
  Some(StoreStamp {
    db: file_stamp(path)?,
    wal: file_stamp(&sibling(path, "-wal")),
  })
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
  let mut name = path.file_name().unwrap_or_default().to_os_string();
  name.push(suffix);
  path.with_file_name(name)
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
  let meta = std::fs::metadata(path).ok()?;
  if !meta.is_file() {
    return None;
  }
  Some(FileStamp {
    len: meta.len(),
    modified: meta.modified().ok()?,
  })
}

#[cfg(test)]
pub(crate) fn cached_index_ptr(path: &Path) -> Option<usize> {
  lock().get(path).map(|entry| Arc::as_ptr(&entry.index) as usize)
}
