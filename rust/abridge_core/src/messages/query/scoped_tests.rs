//! Reads, search, and attachments under a chat selection, over the fixture store.

use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::config::{ProviderRequest, ProviderResponse};
use crate::messages::fixture::{DIRECT, Fixture, GROUP, Msg, SMS, insert_message, sample_store};
use crate::messages::search::{cached_index_ptr, search_window};
use crate::messages::{Context, MessagesError, call_with_store, settings_chats};
use crate::providers::ProviderBridge;

fn context(ids: &[String]) -> Context<'_> {
  Context {
    chat_ids: Some(ids),
    ..Context::store_only()
  }
}

fn call(store: &Fixture, ids: &[String], operation: &str, arguments: Value) -> Result<Value, MessagesError> {
  call_with_store(&store.path, operation, &arguments, &context(ids)).map(|output| output.payload)
}

fn read(store: &Fixture, ids: &[String], operation: &str, arguments: Value) -> Value {
  call(store, ids, operation, arguments).unwrap_or_else(|error| panic!("{operation}: {error:?}"))
}

fn denied(store: &Fixture, ids: &[String], operation: &str, arguments: Value) -> MessagesError {
  match call(store, ids, operation, arguments) {
    Ok(payload) => panic!("{operation} succeeded: {payload}"),
    Err(error) => error,
  }
}

fn read_all(store: &Fixture, operation: &str, arguments: Value) -> Value {
  call_with_store(&store.path, operation, &arguments, &Context::store_only())
    .unwrap_or_else(|error| panic!("{operation}: {error:?}"))
    .payload
}

/// The stored selection of the given chats, taken from the Settings list.
fn select(store: &Fixture, guids: &[&str]) -> Vec<String> {
  let choices = settings_chats(&store.path).expect("settings chats");
  let ids: Vec<String> = choices
    .into_iter()
    .map(|choice| choice.id)
    .filter(|id| {
      let chats = read(store, std::slice::from_ref(id), "list_chats", json!({}));
      assert_eq!(chats["total"], 1);
      guids
        .iter()
        .any(|guid| chats["chats"][0]["chat_identifier"].as_str() == Some(*guid))
    })
    .collect();
  assert_eq!(ids.len(), guids.len());
  ids
}

fn message<'a>(response: &'a Value, list: &str, guid: &str) -> &'a Value {
  response[list]
    .as_array()
    .and_then(|messages| messages.iter().find(|message| message["message_identifier"] == guid))
    .unwrap_or_else(|| panic!("{guid} missing from {response}"))
}

#[test]
fn each_selection_reads_only_its_chat() {
  let store = sample_store();
  let direct = select(&store, &[DIRECT]);
  let group = select(&store, &[GROUP]);
  for (ids, own, other) in [(&direct, DIRECT, GROUP), (&group, GROUP, DIRECT)] {
    let own_messages = read(&store, ids, "list_messages", json!({ "chat_identifier": own }));
    assert_eq!(own_messages["chat"]["chat_identifier"], own);
    let hidden = denied(&store, ids, "list_messages", json!({ "chat_identifier": other }));
    let missing = denied(
      &store,
      ids,
      "list_messages",
      json!({ "chat_identifier": "iMessage;-;nobody" }),
    );
    assert_eq!(hidden, missing);
    assert_eq!(hidden.code, "chat_not_found");
  }
  let by_name = denied(&store, &direct, "list_messages", json!({ "chat_name": "Trip Crew" }));
  assert_eq!(by_name.code, "chat_not_found");
  assert!(by_name.candidates.is_none());
}

#[test]
fn an_empty_selection_reads_nothing() {
  let store = sample_store();
  assert_eq!(read(&store, &[], "list_chats", json!({}))["total"], 0);
  assert_eq!(
    read(&store, &[], "search_messages", json!({ "query": "cabin" }))["total"],
    0
  );
  assert_eq!(
    denied(&store, &[], "list_messages", json!({ "chat_identifier": DIRECT })).code,
    "chat_not_found"
  );
}

#[test]
fn search_totals_and_chats_cover_only_the_selection() {
  let store = sample_store();
  let direct = select(&store, &[DIRECT]);
  let everything = read_all(&store, "search_messages", json!({ "query": "book" }));
  assert_eq!(everything["total"], 2);
  let own = read(
    &store,
    &direct,
    "search_messages",
    json!({ "query": "book", "limit": 1 }),
  );
  assert_eq!(own["total"], 1);
  assert!(own.get("next_offset").is_none());
  assert_eq!(own["hits"][0]["message_identifier"], "M-005");
  assert_eq!(own["hits"][0]["chat"]["chat_identifier"], DIRECT);
  let hidden_chat = denied(
    &store,
    &direct,
    "search_messages",
    json!({ "query": "book", "chat_identifier": GROUP }),
  );
  assert_eq!(hidden_chat.code, "chat_not_found");
}

#[test]
fn reactions_from_a_hidden_chat_stay_hidden() {
  let store = sample_store();
  insert_message(
    &store.connection(),
    &Msg {
      guid: "S-REACTION",
      chat: 3,
      handle: 3,
      associated_type: 2001,
      associated_guid: Some("p:0/M-002"),
      minute: 40,
      ..Msg::default()
    },
  );
  let direct = select(&store, &[DIRECT]);
  let arguments = json!({ "query": "ramen" });
  let everything = read_all(&store, "search_messages", arguments.clone());
  assert_eq!(everything["hits"][0]["reactions"].as_array().map(Vec::len), Some(2));
  let own = read(&store, &direct, "search_messages", arguments);
  let listed = read(&store, &direct, "list_messages", json!({ "chat_identifier": DIRECT }));
  for shown in [&own["hits"][0], message(&listed, "messages", "M-002")] {
    assert_eq!(shown["reactions"].as_array().map(Vec::len), Some(1));
    assert_eq!(shown["reactions"][0]["kind"], "love");
  }
}

#[test]
fn a_reply_names_its_target_only_when_visible() {
  let store = sample_store();
  insert_message(
    &store.connection(),
    &Msg {
      guid: "M-CROSS",
      chat: 1,
      handle: 1,
      text: Some("Answering the lighthouse question"),
      thread_originator: Some("G-003"),
      minute: 40,
      ..Msg::default()
    },
  );
  let direct = select(&store, &[DIRECT]);
  let both = select(&store, &[DIRECT, GROUP]);
  let list = json!({ "chat_identifier": DIRECT });
  let search = json!({ "query": "lighthouse" });

  let own = read(&store, &direct, "list_messages", list.clone());
  assert!(message(&own, "messages", "M-CROSS").get("reply_to").is_none());
  assert_eq!(message(&own, "messages", "M-005")["reply_to"], "M-002");
  let own_hits = read(&store, &direct, "search_messages", search.clone());
  assert!(message(&own_hits, "hits", "M-CROSS").get("reply_to").is_none());

  for (listed, found) in [
    (
      read(&store, &both, "list_messages", list.clone()),
      read(&store, &both, "search_messages", search.clone()),
    ),
    (
      read_all(&store, "list_messages", list),
      read_all(&store, "search_messages", search),
    ),
  ] {
    assert_eq!(message(&listed, "messages", "M-CROSS")["reply_to"], "G-003");
    assert_eq!(message(&found, "hits", "M-CROSS")["reply_to"], "G-003");
  }
}

#[derive(Default)]
struct CountingBridge(AtomicUsize);

impl ProviderBridge for CountingBridge {
  fn call_provider(&self, _request: ProviderRequest) -> ProviderResponse {
    self.0.fetch_add(1, Ordering::SeqCst);
    ProviderResponse {
      ok: false,
      payload_json: "{}".into(),
      error_json: None,
    }
  }
}

#[test]
fn a_hidden_attachment_is_missing_in_every_format() {
  let store = sample_store();
  let group = select(&store, &[GROUP]);
  let bridge = CountingBridge::default();
  let ctx = Context {
    provider: Some(&bridge),
    vision: true,
    ..context(&group)
  };
  let get = |identifier: &str, extra: (&str, &str)| {
    let mut arguments = json!({ "attachment_identifier": identifier });
    arguments[extra.0] = extra.1.into();
    call_with_store(&store.path, "get_attachment", &arguments, &ctx).map(|output| output.payload)
  };
  for extra in [("format", "original"), ("format", "image"), ("text_source", "vision")] {
    let hidden = get("A-PHOTO", extra);
    assert_eq!(hidden, get("A-NONE", extra));
    assert_eq!(hidden.map_err(|error| error.code), Err("attachment_not_found"));
  }
  assert_eq!(bridge.0.load(Ordering::SeqCst), 0);
  let own = get("A-LIST", ("format", "markdown")).expect("own attachment");
  assert_eq!(own["message_identifier"], "G-004");
}

#[test]
fn a_visible_attachment_reads_only_its_own_file() {
  let store = sample_store();
  let group = select(&store, &[GROUP]);
  let messages = store.path.parent().expect("messages folder");
  let photo = messages.join("Attachments/ab/01/A-PHOTO");
  let own = messages.join("Attachments/ef/03/A-MISSING");
  std::fs::create_dir_all(&own).expect("attachment folder");
  std::fs::write(own.join("own.txt"), b"own file").expect("own file");
  std::fs::write(messages.join("private.txt"), b"private").expect("other file");
  std::os::unix::fs::symlink(photo.join("IMG_0001.jpeg"), own.join("photo-link")).expect("photo link");
  std::os::unix::fs::symlink(&photo, own.join("folder-link")).expect("folder link");
  std::os::unix::fs::symlink(&store.path, own.join("store-link")).expect("store link");
  std::fs::hard_link(photo.join("IMG_0001.jpeg"), own.join("photo-hard-link")).expect("hard link");

  let point_at = |filename: &str| {
    let changed = store
      .connection()
      .execute(
        "UPDATE attachment SET filename = ?1 WHERE guid = 'A-MISSING'",
        [filename],
      )
      .expect("set filename");
    assert_eq!(changed, 1);
  };
  let arguments = |format: &str| json!({ "attachment_identifier": "A-MISSING", "format": format });
  let card = || {
    let listed = read(&store, &group, "list_messages", json!({ "chat_identifier": GROUP }));
    message(&listed, "messages", "G-004")["attachments"][1].clone()
  };
  let missing = denied(&store, &group, "get_attachment", arguments("original"));
  assert_eq!(missing.code, "attachment_file_unavailable");

  let in_folder = |name: &str| format!("~/Library/Messages/Attachments/ef/03/A-MISSING/{name}");
  for filename in [
    "~/Library/Messages/chat.db".to_owned(),
    "~/Library/Messages/private.txt".to_owned(),
    "~/Library/Messages/Attachments/../private.txt".to_owned(),
    store.path.display().to_string(),
    in_folder("photo-link"),
    in_folder("folder-link/IMG_0001.jpeg"),
    in_folder("store-link"),
    in_folder("photo-hard-link"),
  ] {
    point_at(&filename);
    for format in ["markdown", "image", "original"] {
      assert_eq!(
        denied(&store, &group, "get_attachment", arguments(format)),
        missing,
        "{filename}"
      );
    }
    assert_eq!(card()["file_unavailable"], true, "{filename}");
  }

  for filename in [in_folder("own.txt"), own.join("own.txt").display().to_string()] {
    point_at(&filename);
    let output = read(&store, &group, "get_attachment", arguments("markdown"));
    assert_eq!(output["file_size"], 8, "{filename}");
    assert!(card().get("file_unavailable").is_none(), "{filename}");
  }
}

#[test]
fn a_name_is_ambiguous_only_among_visible_chats() {
  let store = sample_store();
  store
    .connection()
    .execute("UPDATE chat SET display_name = 'Trip Crew' WHERE guid = ?1", [SMS])
    .expect("rename");
  let named = json!({ "chat_name": "trip crew" });
  let group = select(&store, &[GROUP]);
  let own = read(&store, &group, "list_messages", named.clone());
  assert_eq!(own["chat"]["chat_identifier"], GROUP);
  let both = denied(&store, &select(&store, &[GROUP, SMS]), "list_messages", named);
  assert_eq!(both.code, "chat_name_ambiguous");
  let candidates = both.candidates.unwrap_or_default();
  assert_eq!(candidates.as_array().map(Vec::len), Some(2));
}

#[test]
fn a_selection_never_uses_the_shared_index() {
  let store = sample_store();
  let direct = select(&store, &[DIRECT]);
  let group = select(&store, &[GROUP]);
  let cabin = || json!({ "query": "cabin" });
  assert_eq!(read(&store, &group, "search_messages", cabin())["total"], 1);
  assert!(cached_index_ptr(&store.path).is_none());

  assert_eq!(read_all(&store, "search_messages", cabin())["total"], 1);
  let warm = cached_index_ptr(&store.path);
  assert!(warm.is_some());
  assert_eq!(read(&store, &direct, "search_messages", cabin())["total"], 0);
  assert_eq!(cached_index_ptr(&store.path), warm);

  store
    .connection()
    .execute("DELETE FROM chat_handle_join WHERE chat_id = 2 AND handle_id = 4", [])
    .expect("change membership");
  assert_eq!(read(&store, &group, "search_messages", cabin())["total"], 0);
  assert_eq!(read_all(&store, "search_messages", cabin())["total"], 1);
}

#[test]
fn a_search_window_passes_the_page_cap_within_the_selection() {
  let store = sample_store();
  let conn = store.connection();
  for index in 0..130 {
    insert_message(
      &conn,
      &Msg {
        guid: &format!("W-{index}"),
        chat: 1,
        handle: 1,
        text: Some("Lantern festival"),
        minute: 100 + index,
        ..Msg::default()
      },
    );
  }
  drop(conn);
  let direct = select(&store, &[DIRECT]);
  let group = select(&store, &[GROUP]);
  let window = |size, ctx: &Context<'_>| search_window(&store.path, "lantern", size, ctx, Some).expect("window");
  for ctx in [Context::store_only(), context(&direct)] {
    let found = window(120, &ctx);
    assert_eq!(found["total"], 130);
    let hits = found["hits"].as_array().expect("hits");
    assert_eq!(hits.len(), 120);
    assert_eq!(hits[0]["message_identifier"], "W-129");
    assert_eq!(hits[119]["message_identifier"], "W-10");
    assert_eq!(window(usize::MAX, &ctx)["hits"].as_array().map(Vec::len), Some(130));
  }
  assert_eq!(window(usize::MAX, &context(&group))["total"], 0);
  let past_the_end = read(
    &store,
    &direct,
    "search_messages",
    json!({ "query": "lantern", "offset": u64::MAX }),
  );
  assert_eq!(
    (past_the_end["hits"].clone(), past_the_end["total"].clone()),
    (json!([]), json!(130))
  );
}
