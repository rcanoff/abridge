//! One search across notes, reminders, events, mail, and Messages.
//!
//! Notes, mail, and Messages run in Rust, each on its own scoped thread. Reminders and events use the provider bridge,
//! sequentially, because EventKit is a single main-actor store. A store that fails or is denied is reported in
//! `store_errors`; the other stores are still returned. `offset` skips merged hits after every store has supplied
//! its top `offset + limit` candidates.

use std::path::Path;
use std::thread;

use serde_json::{Map, Value, json};

use crate::agent_shape;
use crate::config::ProviderRequest;
use crate::mail::MailRuntime;
use crate::providers::ProviderBridge;
use crate::tools::{self, TOOL_SEARCH_EVENTS, TOOL_SEARCH_REMINDERS};

const DEFAULT_LIMIT: u64 = 20;
const MAX_LIMIT: u64 = 100;
/// Event and reminder ranking clamps `limit` here.
const EVENTKIT_CANDIDATE_PAGE: usize = 200;
/// Mail search rejects a limit above this.
const MAIL_CANDIDATE_PAGE: usize = 100;
type SearchStore = (&'static str, &'static str);

/// One mapping for discovery, the guide, and dispatch, in merge order.
pub(super) const STORES: [SearchStore; 5] = [
  (tools::TOOL_NOTES_SEARCH_NOTES, "notes"),
  (TOOL_SEARCH_REMINDERS, "reminders"),
  (TOOL_SEARCH_EVENTS, "events"),
  (tools::TOOL_MAIL_SEARCH_MESSAGES, "mail"),
  (tools::TOOL_MESSAGES_SEARCH_MESSAGES, "messages"),
];

/// Both native searches use the authenticated selections, independent of the tools enabled for other agents.
#[derive(Default)]
pub(super) struct NativeStores<'a> {
  pub notes: Option<&'a Path>,
  pub messages: Option<&'a Path>,
  pub note_folder_ids: Option<&'a [String]>,
  pub chat_ids: Option<&'a [String]>,
}

/// Search the enabled stores. `Err` is an invalid argument, not a store failure.
pub(super) fn search(
  arguments: &Value,
  listed: &[&str],
  provider: &dyn ProviderBridge,
  native: NativeStores<'_>,
  mail: Option<&MailRuntime>,
) -> Result<Value, String> {
  let query = arguments
    .get("query")
    .and_then(Value::as_str)
    .filter(|query| query.chars().any(|c| !c.is_whitespace()))
    .ok_or_else(|| "missing required property 'query'".to_string())?;
  let limit = arguments
    .get("limit")
    .and_then(Value::as_u64)
    .unwrap_or(DEFAULT_LIMIT)
    .clamp(1, MAX_LIMIT) as usize;
  let offset = offset_argument(arguments)?;
  // The global page is a slice of one ranking. A hit inside that slice can be as far as
  // `offset + limit` down a single store, so each store must contribute that many candidates.
  let window = offset.saturating_add(limit);
  let (requested, explicit) = requested_stores(arguments)?;

  let mut selected = Vec::new();
  let mut errors = Vec::new();
  for (tool, store) in requested {
    if !listed.contains(&tool) {
      if explicit {
        errors.push(store_error(
          store,
          "capability_disabled",
          format!("search not enabled for {store}"),
        ));
      }
      continue;
    }
    selected.push(store);
  }

  let notes_path = native
    .notes
    .map(Path::to_path_buf)
    .unwrap_or_else(crate::notes::default_store_path);
  let messages_path = native
    .messages
    .map(Path::to_path_buf)
    .unwrap_or_else(crate::messages::default_store_path);
  let messages_ctx = crate::messages::Context {
    provider: Some(provider),
    contacts: crate::messages::contact_names_allowed(listed),
    vision: false,
    read_attachments: false, // Compact hits count attachments without checking their files.
    chat_ids: native.chat_ids,
  };
  let notes_selected = selected.contains(&"notes");
  let mail_selected = selected.contains(&"mail");
  let messages_selected = selected.contains(&"messages");
  let eventkit: Vec<&str> = selected
    .into_iter()
    .filter(|store| matches!(*store, "reminders" | "events"))
    .collect();

  let (notes, mail_hits, messages_hits, eventkit_hits) = thread::scope(|scope| {
    let notes =
      notes_selected.then(|| scope.spawn(|| search_notes_window(&notes_path, query, window, native.note_folder_ids)));
    let mail_hits = mail_selected.then(|| scope.spawn(|| search_mail_window(mail, query, window)));
    let messages_hits =
      messages_selected.then(|| scope.spawn(|| search_messages_window(&messages_path, query, window, &messages_ctx)));
    let eventkit_hits = search_eventkit(&eventkit, query, window, arguments, provider);
    let notes = notes.map(|handle| {
      handle
        .join()
        .unwrap_or_else(|_| Err(store_error("notes", "notes_error", "notes search failed")))
    });
    let mail_hits = mail_hits.map(|handle| {
      handle
        .join()
        .unwrap_or_else(|_| Err(store_error("mail", "mail_error", "mail search failed")))
    });
    let messages_hits = messages_hits.map(|handle| {
      handle
        .join()
        .unwrap_or_else(|_| Err(store_error("messages", "messages_error", "messages search failed")))
    });
    (notes, mail_hits, messages_hits, eventkit_hits)
  });
  let mut messages_note = None;
  let messages_hits = messages_hits.map(|outcome| {
    outcome.map(|(items, note)| {
      messages_note = note;
      items
    })
  });

  let mut hits = Vec::new();
  collect(notes, store_order("notes"), &mut hits, &mut errors);
  for (store, outcome) in eventkit.iter().zip(eventkit_hits) {
    collect(Some(outcome), store_order(store), &mut hits, &mut errors);
  }
  collect(mail_hits, store_order("mail"), &mut hits, &mut errors);
  collect(messages_hits, store_order("messages"), &mut hits, &mut errors);
  hits.sort_by(|left, right| right.score.cmp(&left.score).then(left.order.cmp(&right.order)));
  let page: Vec<Hit> = hits.into_iter().skip(offset).take(limit).collect();

  let mut object = Map::new();
  if !page.is_empty() {
    object.insert(
      "items".into(),
      Value::Array(page.into_iter().map(|hit| hit.item).collect()),
    );
  }
  if !errors.is_empty() {
    object.insert("store_errors".into(), Value::Array(errors));
  }
  let mut store_notes = Vec::new();
  if mail_selected
    && let Some(note) = mail.and_then(|mail| {
      crate::mail::tools::sync_note::sync_note(mail.accounts(), crate::mail::tools::sync_note::NoteFor::Search)
    })
  {
    store_notes.push(json!({ "store": "mail", "note": note }));
  }
  if let Some(note) = messages_note {
    store_notes.push(json!({ "store": "messages", "note": note }));
  }
  if !store_notes.is_empty() {
    object.insert("store_notes".into(), Value::Array(store_notes));
  }
  Ok(Value::Object(object))
}

struct Hit {
  score: u64,
  order: u8,
  item: Value,
}

fn collect(outcome: Option<Result<Vec<Value>, Value>>, order: u8, hits: &mut Vec<Hit>, errors: &mut Vec<Value>) {
  match outcome {
    Some(Ok(items)) => {
      for item in items {
        hits.push(Hit {
          score: item.get("score").and_then(Value::as_u64).unwrap_or(0),
          order,
          item,
        });
      }
    }
    Some(Err(error)) => errors.push(error),
    None => {}
  }
}

fn requested_stores(arguments: &Value) -> Result<(Vec<SearchStore>, bool), String> {
  let Some(value) = arguments.get("stores") else {
    return Ok((STORES.to_vec(), false));
  };
  let Some(items) = value.as_array() else {
    return Err("stores must be an array of notes, reminders, events, mail, or messages".into());
  };
  if items.is_empty() {
    return Err("stores must list notes, reminders, events, mail, or messages".into());
  }
  let mut selected = Vec::new();
  for item in items {
    let Some(name) = item.as_str() else {
      return Err("stores must be an array of notes, reminders, events, mail, or messages".into());
    };
    let Some(store) = STORES.into_iter().find(|(_, store)| *store == name) else {
      return Err(format!(
        "stores entry '{name}' must be notes, reminders, events, mail, or messages"
      ));
    };
    if !selected.contains(&store) {
      selected.push(store);
    }
  }
  Ok((selected, true))
}

/// Merge order of equal scores: the order of `STORES`.
fn store_order(store: &str) -> u8 {
  STORES
    .iter()
    .position(|(_, known)| *known == store)
    .and_then(|index| u8::try_from(index).ok())
    .unwrap_or(u8::MAX)
}

fn search_mail_window(mail: Option<&MailRuntime>, query: &str, window: usize) -> Result<Vec<Value>, Value> {
  let Some(mail) = mail else {
    let error = crate::mail::MailError::no_accounts();
    return Err(store_error("mail", error.code, error.message));
  };
  collect_window(window, MAIL_CANDIDATE_PAGE, |offset, limit| {
    let arguments = json!({ "query": query, "limit": limit, "offset": offset });
    match crate::mail::tools::search::search_messages(mail, &arguments) {
      Ok(found) => Ok(
        found
          .get("messages")
          .and_then(Value::as_array)
          .map(|items| items.iter().filter_map(|item| compact("mail", item)).collect())
          .unwrap_or_default(),
      ),
      Err(error) => Err(store_error("mail", error.code, error.message)),
    }
  })
}

/// Ranked messages hits plus the provider's `names_note` when contact names were not resolved.
fn search_messages_window(
  path: &Path,
  query: &str,
  window: usize,
  ctx: &crate::messages::Context<'_>,
) -> Result<(Vec<Value>, Option<String>), Value> {
  let mut output = crate::messages::search_window(path, query, window, ctx, |hit| compact("messages", &hit))
    .map_err(|error| store_error("messages", error.code, error.message))?;
  let note = match output.get_mut("names_note").map(Value::take) {
    Some(Value::String(note)) => Some(note),
    _ => None,
  };
  let items = match output.get_mut("hits").map(Value::take) {
    Some(Value::Array(items)) => items,
    _ => Vec::new(),
  };
  Ok((items, note))
}

fn offset_argument(arguments: &Value) -> Result<usize, String> {
  let Some(value) = arguments.get("offset").filter(|value| !value.is_null()) else {
    return Ok(0);
  };
  let Some(number) = value.as_u64() else {
    return Err("offset must be an integer >= 0".to_string());
  };
  usize::try_from(number).map_err(|_| "offset must be an integer >= 0".to_string())
}

/// Ranked hits from the start of a store, paging where that store caps one response.
fn collect_window(
  window: usize,
  page_max: usize,
  mut fetch: impl FnMut(usize, usize) -> Result<Vec<Value>, Value>,
) -> Result<Vec<Value>, Value> {
  let mut items = Vec::new();
  while items.len() < window {
    let page_limit = (window - items.len()).min(page_max);
    let batch = fetch(items.len(), page_limit)?;
    let count = batch.len();
    let room = window - items.len();
    items.extend(batch.into_iter().take(room));
    if count < page_limit {
      break;
    }
  }
  Ok(items)
}

fn search_notes_window(
  path: &Path,
  query: &str,
  window: usize,
  folders: Option<&[String]>,
) -> Result<Vec<Value>, Value> {
  match crate::notes::search_window(path, query, window, folders, |hit| compact("notes", &hit)) {
    Ok(Value::Array(items)) => Ok(items),
    Ok(_) => Err(store_error(
      "notes",
      "notes_error",
      "notes search did not return a list",
    )),
    Err(error) => Err(store_error("notes", error.code, error.message)),
  }
}

fn search_eventkit(
  stores: &[&str],
  query: &str,
  window: usize,
  arguments: &Value,
  provider: &dyn ProviderBridge,
) -> Vec<Result<Vec<Value>, Value>> {
  stores
    .iter()
    .map(|store| search_provider_store(store, query, window, arguments, provider))
    .collect()
}

fn search_provider_store(
  store: &str,
  query: &str,
  window: usize,
  arguments: &Value,
  provider: &dyn ProviderBridge,
) -> Result<Vec<Value>, Value> {
  collect_window(window, EVENTKIT_CANDIDATE_PAGE, |offset, limit| {
    search_provider_page(store, query, offset, limit, arguments, provider)
  })
}

fn search_provider_page(
  store: &str,
  query: &str,
  offset: usize,
  limit: usize,
  arguments: &Value,
  provider: &dyn ProviderBridge,
) -> Result<Vec<Value>, Value> {
  let tool_name = if store == "events" {
    TOOL_SEARCH_EVENTS
  } else {
    TOOL_SEARCH_REMINDERS
  };
  let Some(tool) = tools::resolve_tool(tool_name) else {
    return Err(store_error(store, "provider_error", "search tool is not registered"));
  };
  let mut payload = Map::new();
  payload.insert("query".into(), Value::String(query.to_string()));
  payload.insert("limit".into(), Value::from(limit));
  payload.insert("offset".into(), Value::from(offset));
  if store == "events" {
    if let Some(start) = arguments.get("start_date") {
      payload.insert("start_date".into(), start.clone());
    }
    if let Some(end) = arguments.get("end_date") {
      payload.insert("end_date".into(), end.clone());
    }
  }
  let prepared = agent_shape::prepare(tool, &Value::Object(payload));
  let response = provider.call_provider(ProviderRequest {
    provider: "eventkit".into(),
    operation: prepared.operation.clone(),
    payload_json: prepared.payload_json.clone(),
    reminder_list_ids: None,
    calendar_ids: None,
    contact_ids: None,
  });
  if !response.ok {
    return Err(provider_failure(store, response.error_json.as_deref()));
  }
  let shaped = agent_shape::shape(tool.name, &prepared, &response.payload_json);
  let value = serde_json::from_str::<Value>(&shaped.text)
    .map_err(|_| store_error(store, "provider_error", "search returned invalid JSON"))?;
  let Some(items) = value.as_array() else {
    return Err(store_error(store, "provider_error", "search did not return a list"));
  };
  Ok(items.iter().filter_map(|item| compact(store, item)).collect())
}

fn provider_failure(store: &str, error_json: Option<&str>) -> Value {
  let parsed = error_json.and_then(|text| serde_json::from_str::<Value>(text).ok());
  let code = parsed
    .as_ref()
    .and_then(|value| value.get("code"))
    .and_then(Value::as_str)
    .unwrap_or("provider_error");
  let message = parsed
    .as_ref()
    .and_then(|value| value.get("message"))
    .and_then(Value::as_str)
    .unwrap_or("provider call failed");
  store_error(store, code, message)
}

fn compact(store: &str, item: &Value) -> Option<Value> {
  let mut object = Map::new();
  object.insert("store".into(), Value::String(store.to_string()));
  match store {
    "notes" => {
      object.insert(
        "note_identifier".into(),
        Value::String(text(item, "identifier")?.to_string()),
      );
      copy_text(&mut object, item, "title");
      if let Some(path) = item.get("folder").and_then(|folder| text(folder, "path")) {
        object.insert("folder_path".into(), Value::String(path.to_string()));
      }
    }
    "reminders" => {
      object.insert(
        "calendar_item_identifier".into(),
        Value::String(text(item, "calendar_item_identifier")?.to_string()),
      );
      copy_text(&mut object, item, "title");
      if let Some(title) = item.get("calendar").and_then(|calendar| text(calendar, "title")) {
        object.insert("list_title".into(), Value::String(title.to_string()));
      }
    }
    "events" => {
      object.insert(
        "event_identifier".into(),
        Value::String(text(item, "event_identifier")?.to_string()),
      );
      copy_text(&mut object, item, "title");
      copy_text(&mut object, item, "start_date");
      if item.get("is_all_day").and_then(Value::as_bool) == Some(true) {
        object.insert("is_all_day".into(), Value::Bool(true));
      }
      if let Some(title) = item.get("calendar").and_then(|calendar| text(calendar, "title")) {
        object.insert("calendar".into(), Value::String(title.to_string()));
      }
    }
    "mail" => {
      object.insert(
        "message_identifier".into(),
        Value::String(text(item, "message_identifier")?.to_string()),
      );
      if let Some(subject) = text(item, "subject") {
        object.insert("title".into(), Value::String(subject.to_string()));
      }
      if let Some(from) = item
        .get("from")
        .and_then(Value::as_array)
        .and_then(|from| from.first())
        .and_then(Value::as_str)
      {
        object.insert("from".into(), Value::String(from.to_string()));
      }
      copy_text(&mut object, item, "date");
      copy_text(&mut object, item, "thread_identifier");
      if let Some(mailbox) = item
        .get("mailboxes")
        .and_then(Value::as_array)
        .and_then(|mailboxes| mailboxes.first())
        .and_then(|first| text(first, "mailbox"))
      {
        object.insert("mailbox".into(), Value::String(mailbox.to_string()));
      }
      let files = item.get("attachments").and_then(Value::as_array).map_or(0, Vec::len);
      let more = item.get("attachments_more").and_then(Value::as_u64).unwrap_or(0);
      let count = u64::try_from(files).unwrap_or(0) + more;
      if count > 0 {
        object.insert("attachment_count".into(), Value::from(count));
      }
    }
    "messages" => {
      object.insert(
        "message_identifier".into(),
        Value::String(text(item, "message_identifier")?.to_string()),
      );
      if let Some(chat) = item.get("chat") {
        copy_text(&mut object, chat, "chat_identifier");
        if let Some(name) = text(chat, "name") {
          object.insert("chat".into(), Value::String(name.to_string()));
        }
      }
      if item.get("from_me").and_then(Value::as_bool) == Some(true) {
        object.insert("from_me".into(), Value::Bool(true));
      } else if let Some(sender) = item.get("sender")
        && let Some(from) = text(sender, "name").or_else(|| text(sender, "handle"))
      {
        object.insert("from".into(), Value::String(from.to_string()));
      }
      copy_text(&mut object, item, "date");
      let files = item.get("attachments").and_then(Value::as_array).map_or(0, Vec::len);
      if files > 0 {
        object.insert("attachment_count".into(), Value::from(files));
      }
    }
    _ => return None,
  }
  if let Some(score) = item.get("score").and_then(Value::as_u64) {
    object.insert("score".into(), Value::from(score));
  }
  if let Some(excerpt) = item
    .get("matches")
    .and_then(Value::as_array)
    .and_then(|matches| matches.first())
    .and_then(|matched| text(matched, "excerpt"))
  {
    object.insert("excerpt".into(), Value::String(excerpt.to_string()));
  }
  Some(Value::Object(object))
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
  value.get(key).and_then(Value::as_str).filter(|text| !text.is_empty())
}

fn copy_text(object: &mut Map<String, Value>, source: &Value, key: &str) {
  if let Some(text) = text(source, key) {
    object.insert(key.to_string(), Value::String(text.to_string()));
  }
}

fn store_error(store: &str, code: impl Into<String>, message: impl Into<String>) -> Value {
  json!({
    "store": store,
    "code": code.into(),
    "message": message.into(),
  })
}

#[cfg(test)]
mod tests {
  use super::{NativeStores, compact, search};
  use crate::config::{ProviderRequest, ProviderResponse};
  use crate::providers::ProviderBridge;
  use serde_json::{Value, json};
  use std::sync::Mutex;

  struct Scripted {
    reminders: Mutex<ProviderResponse>,
    events: Mutex<ProviderResponse>,
    calls: Mutex<Vec<ProviderRequest>>,
  }

  impl Scripted {
    fn ok(reminders: Value, events: Value) -> Self {
      Self {
        reminders: Mutex::new(ok_payload(reminders)),
        events: Mutex::new(ok_payload(events)),
        calls: Mutex::new(Vec::new()),
      }
    }

    fn calls(&self) -> Vec<String> {
      self
        .calls
        .lock()
        .expect("calls")
        .iter()
        .map(|request| request.operation.clone())
        .collect()
    }
  }

  fn ok_payload(value: Value) -> ProviderResponse {
    ProviderResponse {
      ok: true,
      payload_json: value.to_string(),
      error_json: None,
    }
  }

  impl ProviderBridge for Scripted {
    fn call_provider(&self, request: ProviderRequest) -> ProviderResponse {
      let response = match request.operation.as_str() {
        "search_reminders" => self.reminders.lock().expect("reminders").clone(),
        "search_events" => self.events.lock().expect("events").clone(),
        _ => ProviderResponse {
          ok: false,
          payload_json: "{}".into(),
          error_json: Some(r#"{"code":"unknown_operation","message":"unexpected operation"}"#.into()),
        },
      };
      self.calls.lock().expect("calls").push(request);
      response
    }
  }

  const ENABLED: [&str; 3] = [
    "notes_search_notes",
    "eventkit_reminders_search_reminders",
    "eventkit_events_search_events",
  ];

  fn reminder(title: &str) -> Value {
    json!({
      "calendar_item_identifier": "rem-1",
      "title": title,
      "calendar": { "calendar_identifier": "list-1", "title": "Errands" }
    })
  }

  fn event(title: &str, notes: &str) -> Value {
    json!({
      "event_identifier": "evt-1",
      "title": title,
      "notes": notes,
      "time_zone": "America/New_York",
      "start_date": "2026-10-20T15:00:00Z",
      "calendar": { "calendar_identifier": "cal-1", "title": "Work" }
    })
  }

  fn items(value: &Value) -> &Vec<Value> {
    value["items"].as_array().expect("items")
  }

  #[test]
  fn aggregate_uses_each_agents_chat_and_folder_selection_even_after_an_unrestricted_search() {
    let (_db, notes) = crate::notes::test_sample_store();
    let chats = crate::messages::test_sample_store();
    let provider = Scripted::ok(json!([]), json!([]));
    let folders = crate::notes::settings_folders(&notes).expect("picker folders");
    let archive = folders
      .iter()
      .find(|f| f.title.contains("Archive"))
      .expect("child folder");
    let parent = folders.iter().find(|f| f.id != archive.id).expect("parent folder");
    let choices = crate::messages::settings_chats(&chats.path).expect("picker chats");
    let group = choices
      .iter()
      .find(|chat| chat.title.contains("Trip Crew"))
      .expect("group");
    let other = choices.iter().find(|chat| chat.id != group.id).expect("another chat");
    let run = |query: &str, folder: Option<&String>, chat: Option<&String>| {
      search(
        &json!({ "query": query }),
        &["notes_search_notes", "messages_search_messages"],
        &provider,
        NativeStores {
          notes: Some(&notes),
          messages: Some(&chats.path),
          note_folder_ids: folder.map(std::slice::from_ref),
          chat_ids: chat.map(std::slice::from_ref),
        },
        None,
      )
      .expect("aggregate search")
    };
    for (query, target, in_group) in [("alpha unique", "note-h", false), ("cabin", "G-003", true)] {
      let all = run(query, None, None);
      assert!(all.to_string().contains(target), "{all}");
      let a = run(query, Some(&parent.id), Some(&other.id));
      let b = run(query, Some(&archive.id), Some(&group.id));
      assert!(
        a.get("store_errors").is_none() && b.get("store_errors").is_none(),
        "{a} {b}"
      );
      assert_eq!(a.to_string().contains(target), !in_group, "{a}");
      assert_eq!(b.to_string().contains(target), in_group, "{b}");
    }
    let stale = String::from("stale");
    let result = run("cabin", Some(&stale), Some(&stale));
    assert!(
      result.get("items").is_none() && !result.to_string().contains("Trip Crew"),
      "{result}"
    );
  }

  #[test]
  fn deep_notes_window_matches_compacted_direct_hits() {
    let (_db, path) = crate::notes::test_sample_store();
    // More hits than one direct page (100) in Archive, plus one in its parent, outside the selection.
    rusqlite::Connection::open(&path)
      .expect("fixture db")
      .execute_batch(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 130) \
         INSERT INTO ZICCLOUDSYNCINGOBJECT (Z_PK, Z_ENT, ZIDENTIFIER, ZTITLE1, ZACCOUNT, ZFOLDER) \
         SELECT 1000 + i, 3, 'many-' || i, 'Lantern ' || i, 1, 3 FROM n; \
         INSERT INTO ZICCLOUDSYNCINGOBJECT (Z_PK, Z_ENT, ZIDENTIFIER, ZTITLE1, ZACCOUNT, ZFOLDER) \
         VALUES (2000, 3, 'many-hidden', 'Lantern hidden', 1, 2);",
      )
      .expect("insert notes");
    let archive = crate::notes::settings_folders(&path)
      .expect("picker folders")
      .into_iter()
      .find(|folder| folder.title.contains("Archive"))
      .expect("child folder");
    let provider = Scripted::ok(json!([]), json!([]));
    for (folders, total) in [(None, 131), (Some(std::slice::from_ref(&archive.id)), 130)] {
      let window =
        |project| crate::notes::search_window(&path, "lantern", usize::MAX, folders, project).expect("notes window");
      let full = window(Some);
      let full_hits = full.as_array().expect("full hits");
      assert!(full_hits.iter().all(|hit| hit["folder"].is_object()));
      let expected: Vec<Value> = full_hits.iter().filter_map(|hit| compact("notes", hit)).collect();
      assert_eq!(expected.len(), total);

      let projected = window(|hit| compact("notes", &hit));
      assert_eq!(projected.as_array().expect("projected hits"), &expected);
      assert_eq!(projected.to_string().contains("many-hidden"), folders.is_none());

      let deep = search(
        &json!({ "query": "lantern", "offset": 95, "limit": 20 }),
        &["notes_search_notes"],
        &provider,
        NativeStores {
          notes: Some(&path),
          note_folder_ids: folders,
          ..Default::default()
        },
        None,
      )
      .expect("deep search");
      assert_eq!(items(&deep).as_slice(), &expected[95..115]);
    }
  }

  #[test]
  fn ranks_a_title_hit_above_a_weaker_field_in_another_store() {
    let (_db, path) = crate::notes::test_sample_store();
    let provider = Scripted::ok(
      json!([reminder("Alpha Unique")]),
      json!([event("Standup", "alpha unique later")]),
    );
    let found = search(
      &json!({ "query": "alpha unique" }),
      &ENABLED,
      &provider,
      NativeStores {
        notes: Some(&path),
        ..Default::default()
      },
      None,
    )
    .expect("search");
    let stores: Vec<_> = items(&found)
      .iter()
      .map(|item| item["store"].as_str().unwrap())
      .collect();
    assert_eq!(stores, vec!["reminders", "events", "notes"]);
    assert!(found["items"][0]["score"].as_u64().unwrap() > found["items"][1]["score"].as_u64().unwrap());
    assert!(found["items"][1]["score"].as_u64().unwrap() > found["items"][2]["score"].as_u64().unwrap());
    assert_eq!(found["items"][0]["calendar_item_identifier"], "rem-1");
    assert_eq!(found["items"][0]["list_title"], "Errands");
    assert_eq!(found["items"][1]["event_identifier"], "evt-1");
    assert_eq!(found["items"][1]["start_date"], "2026-10-20T11:00:00-04:00");
    assert!(found["items"][1].get("is_all_day").is_none());
    assert_eq!(found["items"][1]["calendar"], "Work");
    assert_eq!(found["items"][2]["note_identifier"], "note-h");
    assert_eq!(found["items"][2]["folder_path"], "Notes");
    assert!(found["items"][2]["excerpt"].as_str().unwrap().contains('«'));
    assert!(found.get("store_errors").is_none());
  }

  #[test]
  fn event_start_matches_event_shaping() {
    let provider = Scripted::ok(
      json!([]),
      json!([
        {
          "event_identifier": "evt-day",
          "title": "Alpha Unique",
          "time_zone": "America/New_York",
          "is_all_day": true,
          "start_date": "2026-10-19T04:00:00Z",
          "calendar": { "title": "Work" }
        },
        {
          "event_identifier": "evt-local",
          "title": "Alpha Unique",
          "start_date": "2026-10-20T15:00:00Z",
          "calendar": { "title": "Home" }
        }
      ]),
    );
    let found = search(
      &json!({ "query": "alpha unique", "stores": ["events"], "limit": 10 }),
      &["eventkit_events_search_events"],
      &provider,
      NativeStores::default(),
      None,
    )
    .expect("search");
    let day = items(&found)
      .iter()
      .find(|item| item["event_identifier"] == "evt-day")
      .expect("all-day");
    let local = items(&found)
      .iter()
      .find(|item| item["event_identifier"] == "evt-local")
      .expect("local");
    assert_eq!(day["start_date"], "2026-10-19");
    assert_eq!(day["is_all_day"], true);
    let tool = crate::tools::resolve_tool(crate::tools::TOOL_SEARCH_EVENTS).expect("tool");
    let prepared = crate::agent_shape::prepare(tool, &json!({ "query": "alpha unique", "limit": 10 }));
    let shaped = crate::agent_shape::shape(
      tool.name,
      &prepared,
      &json!([{
        "event_identifier": "evt-local",
        "title": "Alpha Unique",
        "start_date": "2026-10-20T15:00:00Z"
      }])
      .to_string(),
    );
    let shaped: serde_json::Value = serde_json::from_str(&shaped.text).expect("json");
    assert_eq!(local["start_date"], shaped[0]["start_date"]);
    assert!(local.get("is_all_day").is_none());
  }

  #[test]
  fn store_filter_skips_the_other_stores() {
    let (_db, path) = crate::notes::test_sample_store();
    let provider = Scripted::ok(json!([reminder("Alpha Unique")]), json!([event("Alpha Unique", "")]));
    let found = search(
      &json!({ "query": "alpha unique", "stores": ["notes"] }),
      &ENABLED,
      &provider,
      NativeStores {
        notes: Some(&path),
        ..Default::default()
      },
      None,
    )
    .expect("search");
    assert_eq!(items(&found).len(), 1);
    assert_eq!(found["items"][0]["store"], "notes");
    assert!(provider.calls().is_empty());
  }

  #[test]
  fn searches_only_the_enabled_store() {
    let (_db, path) = crate::notes::test_sample_store();
    let provider = Scripted::ok(json!([reminder("Alpha Unique")]), json!([event("Alpha Unique", "")]));
    let found = search(
      &json!({ "query": "alpha unique" }),
      &["eventkit_events_search_events"],
      &provider,
      NativeStores {
        notes: Some(&path),
        ..Default::default()
      },
      None,
    )
    .expect("search");
    assert_eq!(items(&found).len(), 1);
    assert_eq!(found["items"][0]["store"], "events");
    assert_eq!(provider.calls(), vec!["search_events".to_string()]);
    assert!(found.get("store_errors").is_none());
  }

  #[test]
  fn a_denied_store_does_not_drop_the_others() {
    let (_db, path) = crate::notes::test_sample_store();
    let provider = Scripted {
      reminders: Mutex::new(ProviderResponse {
        ok: false,
        payload_json: "{}".into(),
        error_json: Some(r#"{"code":"permission_denied","message":"Reminders access not granted"}"#.into()),
      }),
      events: Mutex::new(ok_payload(json!([event("Alpha Unique", "")]))),
      calls: Mutex::new(Vec::new()),
    };
    let found = search(
      &json!({ "query": "alpha unique" }),
      &ENABLED,
      &provider,
      NativeStores {
        notes: Some(&path),
        ..Default::default()
      },
      None,
    )
    .expect("partial success");
    let stores: Vec<_> = items(&found)
      .iter()
      .map(|item| item["store"].as_str().unwrap())
      .collect();
    assert!(stores.contains(&"notes"));
    assert!(stores.contains(&"events"));
    assert!(!stores.contains(&"reminders"));
    assert_eq!(found["store_errors"][0]["store"], "reminders");
    assert_eq!(found["store_errors"][0]["code"], "permission_denied");
  }

  #[test]
  fn a_missing_notes_store_leaves_the_other_hits() {
    let provider = Scripted::ok(json!([]), json!([event("Alpha Unique", "")]));
    let missing = std::env::temp_dir().join("abridge-cross-search-missing-note-store.sqlite");
    let found = search(
      &json!({ "query": "alpha unique" }),
      &ENABLED,
      &provider,
      NativeStores {
        notes: Some(&missing),
        ..Default::default()
      },
      None,
    )
    .expect("partial success");
    assert_eq!(found["items"][0]["store"], "events");
    assert_eq!(found["store_errors"][0]["store"], "notes");
    assert_eq!(found["store_errors"][0]["code"], "notes_store_not_found");
  }

  #[test]
  fn searches_messages_with_compact_hits() {
    let store = crate::messages::test_sample_store();
    let provider = Scripted::ok(json!([]), json!([]));
    let found = search(
      &json!({ "query": "cabin" }),
      &["messages_search_messages"],
      &provider,
      NativeStores {
        messages: Some(&store.path),
        ..Default::default()
      },
      None,
    )
    .expect("search");
    assert_eq!(items(&found).len(), 1);
    let hit = &found["items"][0];
    assert_eq!(hit["store"], "messages");
    assert_eq!(hit["message_identifier"], "G-003");
    assert_eq!(hit["chat_identifier"], crate::messages::test_group_chat());
    assert_eq!(hit["chat"], "Trip Crew");
    assert_eq!(hit["from"], "rbrooks@example.com");
    assert_eq!(hit["date"], "2026-11-01T00:22:00Z");
    assert!(hit["score"].as_u64().is_some_and(|score| score > 0));
    assert!(
      hit["excerpt"]
        .as_str()
        .is_some_and(|excerpt| excerpt.contains("«cabin»"))
    );
    assert!(hit.get("text").is_none() && hit.get("reactions").is_none());
    assert!(provider.calls().is_empty(), "contacts disabled: no bridge call");
    assert_eq!(found["store_notes"][0]["store"], "messages");
    assert!(
      found["store_notes"][0]["note"]
        .as_str()
        .is_some_and(|note| note.contains("cannot list contacts"))
    );

    // More hits than one shaping chunk (100), plus one in a chat outside the selection.
    store
      .connection()
      .execute_batch(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 130) \
         INSERT INTO message (guid, text, handle_id, service, date) \
         SELECT 'W-' || i, 'Lantern festival', 2, 'iMessage', \
           (SELECT date FROM message WHERE guid = 'G-003') + i * 1000000000 FROM n; \
         INSERT INTO message (guid, text, handle_id, service, date) \
         SELECT 'W-HIDDEN', 'Lantern festival', 1, 'iMessage', date FROM message WHERE guid = 'G-003'; \
         INSERT INTO chat_message_join (chat_id, message_id, message_date) \
         SELECT CASE guid WHEN 'W-HIDDEN' THEN 1 ELSE 2 END, ROWID, date FROM message WHERE guid LIKE 'W-%';",
      )
      .expect("insert messages");
    let group = crate::messages::settings_chats(&store.path)
      .expect("picker chats")
      .into_iter()
      .find(|chat| chat.title.contains("Trip Crew"))
      .expect("group");
    for (chat_ids, total) in [(None, 131), (Some(std::slice::from_ref(&group.id)), 130)] {
      let ctx = crate::messages::Context {
        chat_ids,
        ..crate::messages::Context::store_only()
      };
      let window = |project| {
        crate::messages::search_window(&store.path, "lantern", usize::MAX, &ctx, project).expect("messages window")
      };
      let full = window(Some);
      let full_hits = full["hits"].as_array().expect("full hits");
      assert!(full_hits.iter().all(|hit| hit["text"] == "Lantern festival"));
      let expected: Vec<Value> = full_hits.iter().filter_map(|hit| compact("messages", hit)).collect();
      assert_eq!(expected.len(), total);

      let projected = window(|hit| compact("messages", &hit));
      let projected_hits = projected["hits"].as_array().expect("projected hits");
      assert_eq!(projected_hits, &expected);
      assert!(
        projected_hits
          .iter()
          .all(|hit| hit.get("text").is_none() && hit.get("sender").is_none())
      );
      assert_eq!(projected["total"], total);
      assert!(projected["names_note"].is_string());
      assert_eq!(projected["names_note"], full["names_note"]);
      assert_eq!(projected.to_string().contains("W-HIDDEN"), chat_ids.is_none());

      let deep = search(
        &json!({ "query": "lantern", "offset": 95, "limit": 20 }),
        &["messages_search_messages"],
        &provider,
        NativeStores {
          messages: Some(&store.path),
          chat_ids,
          ..Default::default()
        },
        None,
      )
      .expect("deep search");
      assert_eq!(items(&deep).as_slice(), &expected[95..115]);
      assert_eq!(deep["store_notes"][0]["note"], full["names_note"]);
    }
  }

  struct ContactsBridge {
    calls: Mutex<Vec<String>>,
  }

  impl ProviderBridge for ContactsBridge {
    fn call_provider(&self, request: ProviderRequest) -> ProviderResponse {
      self
        .calls
        .lock()
        .expect("calls")
        .push(format!("{}.{}", request.provider, request.operation));
      ProviderResponse {
        ok: true,
        payload_json: crate::messages::test_contacts_payload(),
        error_json: None,
      }
    }
  }

  #[test]
  fn messages_names_need_list_contacts_even_in_aggregate_search() {
    let store = crate::messages::test_sample_store();
    let bridge = ContactsBridge {
      calls: Mutex::new(Vec::new()),
    };
    let run = |listed: &[&str]| {
      search(
        &json!({ "query": "cabin" }),
        listed,
        &bridge,
        NativeStores {
          messages: Some(&store.path),
          ..Default::default()
        },
        None,
      )
      .expect("search")
    };
    let off = run(&["messages_search_messages", "contacts_get_contact"]);
    assert_eq!(off["items"][0]["from"], "rbrooks@example.com");
    assert!(
      bridge.calls.lock().expect("calls").is_empty(),
      "a sibling read cannot authorize list_contacts"
    );
    let on = run(&["messages_search_messages", "contacts_list_contacts"]);
    assert_eq!(on["items"][0]["from"], "Riley Brooks");
    assert!(on.get("store_notes").is_none(), "names resolved: no note");
    assert_eq!(
      *bridge.calls.lock().expect("calls"),
      vec!["contacts.list_contacts".to_string()]
    );
  }

  #[test]
  fn a_missing_messages_store_is_a_store_error() {
    let provider = Scripted::ok(json!([]), json!([]));
    let missing = std::env::temp_dir().join("abridge-cross-search-missing/Library/Messages/chat.db");
    let found = search(
      &json!({ "query": "cabin", "stores": ["messages"] }),
      &["messages_search_messages"],
      &provider,
      NativeStores {
        messages: Some(&missing),
        ..Default::default()
      },
      None,
    )
    .expect("search");
    assert!(found.get("items").is_none());
    assert_eq!(found["store_errors"][0]["store"], "messages");
    assert_eq!(found["store_errors"][0]["code"], "messages_store_not_found");
    let unknown = search(
      &json!({ "query": "cabin", "stores": ["texts"] }),
      &["messages_search_messages"],
      &provider,
      NativeStores::default(),
      None,
    )
    .expect_err("unknown store");
    assert!(unknown.contains("messages"), "{unknown}");
  }

  #[test]
  fn an_explicit_disabled_store_is_an_error_not_a_silent_skip() {
    let provider = Scripted::ok(json!([]), json!([]));
    let found = search(
      &json!({ "query": "alpha", "stores": ["notes", "events"] }),
      &["eventkit_events_search_events"],
      &provider,
      NativeStores::default(),
      None,
    )
    .expect("search");
    assert_eq!(found["store_errors"][0]["store"], "notes");
    assert_eq!(found["store_errors"][0]["code"], "capability_disabled");
    assert_eq!(provider.calls(), vec!["search_events".to_string()]);
  }

  #[test]
  fn event_window_matches_search_events_when_dates_are_omitted() {
    let provider = Scripted::ok(json!([]), json!([]));
    let arguments = json!({ "query": "alpha", "stores": ["events"] });
    search(
      &arguments,
      &["eventkit_events_search_events"],
      &provider,
      NativeStores::default(),
      None,
    )
    .expect("search");
    let tool = crate::tools::resolve_tool(crate::tools::TOOL_SEARCH_EVENTS).expect("tool");
    let prepared = crate::agent_shape::prepare(tool, &json!({ "query": "alpha", "limit": 20 }));
    let recorded = provider.calls.lock().expect("calls");
    assert_eq!(recorded[0].operation, "search_events");
    assert_eq!(recorded[0].payload_json, prepared.payload_json);
  }

  #[test]
  fn rejects_an_empty_store_filter() {
    let provider = Scripted::ok(json!([]), json!([]));
    let err = search(
      &json!({ "query": "alpha", "stores": [] }),
      &ENABLED,
      &provider,
      NativeStores::default(),
      None,
    )
    .expect_err("empty stores");
    assert!(err.contains("stores"), "{err}");
    assert!(provider.calls().is_empty());
  }

  fn alpha_reminder(index: usize) -> Value {
    json!({
      "calendar_item_identifier": format!("rem-{index}"),
      "title": "Alpha",
      "calendar": { "calendar_identifier": "list-1", "title": "Errands" }
    })
  }

  fn alpha_event(index: usize) -> Value {
    json!({
      "event_identifier": format!("evt-{index}"),
      "title": "Alpha",
      "time_zone": "America/New_York",
      "start_date": "2026-10-20T15:00:00Z",
      "calendar": { "calendar_identifier": "cal-1", "title": "Work" }
    })
  }

  fn item_key(item: &Value) -> String {
    let store = item["store"].as_str().unwrap_or("");
    let id = ["note_identifier", "calendar_item_identifier", "event_identifier"]
      .iter()
      .find_map(|key| item.get(*key).and_then(Value::as_str))
      .unwrap_or("");
    format!("{store}:{id}")
  }

  #[test]
  fn pages_concatenate_across_stores() {
    let (_db, path) = crate::notes::test_sample_store();
    let reminders: Vec<_> = (0..5).map(alpha_reminder).collect();
    let events: Vec<_> = (0..5).map(alpha_event).collect();
    let provider = Scripted::ok(Value::Array(reminders), Value::Array(events));
    let run = |offset: usize, limit: u64| {
      let found = search(
        &json!({ "query": "alpha", "limit": limit, "offset": offset }),
        &ENABLED,
        &provider,
        NativeStores {
          notes: Some(&path),
          ..Default::default()
        },
        None,
      )
      .expect("search");
      assert!(found.get("store_errors").is_none(), "{found}");
      found
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    };

    let big = run(0, 20);
    assert!(big.len() > 2, "need more than one page, got {}", big.len());
    let stores: Vec<_> = big.iter().filter_map(|item| item["store"].as_str()).collect();
    assert!(stores.contains(&"reminders"), "{stores:?}");
    assert!(stores.contains(&"events"), "{stores:?}");

    let mut concatenated = Vec::new();
    let mut offset = 0usize;
    while concatenated.len() < big.len() {
      let page = run(offset, 2);
      assert!(!page.is_empty(), "gap at offset {offset}");
      concatenated.extend(page);
      offset += 2;
    }
    assert_eq!(concatenated, big);
    let mut keys: Vec<_> = concatenated.iter().map(item_key).collect();
    keys.sort();
    keys.dedup();
    assert_eq!(keys.len(), concatenated.len());
  }

  #[test]
  fn offset_past_the_end_returns_no_items() {
    let provider = Scripted::ok(json!([reminder("Alpha")]), json!([]));
    let found = search(
      &json!({ "query": "alpha", "stores": ["reminders"], "offset": 5 }),
      &["eventkit_reminders_search_reminders"],
      &provider,
      NativeStores::default(),
      None,
    )
    .expect("search");
    assert!(found.get("items").is_none(), "{found}");
    assert!(found.get("store_errors").is_none());
  }

  #[test]
  fn rejects_an_offset_that_is_not_a_non_negative_integer() {
    let tool = crate::tools::resolve_tool(crate::tools::TOOL_SEARCH_ITEMS).expect("tool");
    let negative = crate::arg_validation::validate_tool_arguments(tool, &json!({ "query": "alpha", "offset": -1 }))
      .expect_err("negative");
    assert!(
      negative.contains("offset") && negative.contains("minimum"),
      "{negative}"
    );
    let fraction = crate::arg_validation::validate_tool_arguments(tool, &json!({ "query": "alpha", "offset": 1.5 }))
      .expect_err("fraction");
    assert!(
      fraction.contains("offset") && fraction.contains("integer"),
      "{fraction}"
    );
    crate::arg_validation::validate_tool_arguments(tool, &json!({ "query": "alpha", "offset": 0 })).expect("zero");
    crate::arg_validation::validate_tool_arguments(tool, &json!({ "query": "alpha", "offset": 1000 })).expect("large");

    let provider = Scripted::ok(json!([]), json!([]));
    let err = search(
      &json!({ "query": "alpha", "offset": -1 }),
      &ENABLED,
      &provider,
      NativeStores::default(),
      None,
    )
    .expect_err("negative offset");
    assert!(err.contains("offset"), "{err}");
    assert!(provider.calls().is_empty());
  }
}
