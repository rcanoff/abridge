//! Messages tools over fixture stores.

use serde_json::{Value, json};
use std::sync::Mutex;

use super::fixture::{self, AVERY, CASEY, DIRECT, Fixture, GROUP, JORDAN, Msg, PACKING_LIST, RILEY, SMS, sample_store};
use super::{Context, call_with_store};
use crate::config::{ProviderRequest, ProviderResponse};
use crate::providers::ProviderBridge;

struct Contacts {
  calls: Mutex<Vec<String>>,
  payload: String,
}

impl Contacts {
  fn new() -> Self {
    Self::with_payload(fixture::contacts_payload())
  }

  fn with_payload(payload: String) -> Self {
    Self {
      calls: Mutex::new(Vec::new()),
      payload,
    }
  }

  fn calls(&self) -> Vec<String> {
    self.calls.lock().map(|calls| calls.clone()).unwrap_or_default()
  }
}

impl ProviderBridge for Contacts {
  fn call_provider(&self, request: ProviderRequest) -> ProviderResponse {
    if let Ok(mut calls) = self.calls.lock() {
      calls.push(format!("{}.{}", request.provider, request.operation));
    }
    ProviderResponse {
      ok: request.provider == "contacts" && request.operation == "list_contacts",
      payload_json: self.payload.clone(),
      error_json: None,
    }
  }
}

fn with_contacts(bridge: &Contacts) -> Context<'_> {
  Context {
    provider: Some(bridge),
    contacts: true,
    vision: false,
    read_attachments: true,
  }
}

fn run(store: &Fixture, operation: &str, arguments: Value) -> Value {
  call_with_store(&store.path, operation, &arguments, &Context::store_only())
    .unwrap_or_else(|error| panic!("{operation}: {error:?}"))
    .payload
}

fn run_named(store: &Fixture, operation: &str, arguments: Value, bridge: &Contacts) -> Value {
  call_with_store(&store.path, operation, &arguments, &with_contacts(bridge))
    .unwrap_or_else(|error| panic!("{operation}: {error:?}"))
    .payload
}

fn error_code(store: &Fixture, operation: &str, arguments: Value) -> &'static str {
  match call_with_store(&store.path, operation, &arguments, &Context::store_only()) {
    Ok(output) => panic!("{operation} succeeded: {}", output.payload),
    Err(error) => error.code,
  }
}

/// The item list of a list or search response (`messages`, `hits`, or `chats`).
fn items(value: &Value) -> &Value {
  ["messages", "hits", "chats"]
    .into_iter()
    .find_map(|key| value.get(key))
    .unwrap_or(value)
}

fn guids(response: &Value) -> Vec<&str> {
  items(response)
    .as_array()
    .into_iter()
    .flatten()
    .filter_map(|message| message["message_identifier"].as_str())
    .collect()
}

fn by_guid<'a>(response: &'a Value, guid: &str) -> &'a Value {
  items(response)
    .as_array()
    .and_then(|list| list.iter().find(|message| message["message_identifier"] == guid))
    .unwrap_or_else(|| panic!("{guid} missing from {response}"))
}

#[test]
fn lists_chats_newest_first_with_summaries() {
  let store = sample_store();
  let response = run(&store, "list_chats", json!({}));
  assert_eq!(response["total"], 3);
  assert!(response.get("next_offset").is_none());
  assert!(
    response["names_note"]
      .as_str()
      .is_some_and(|note| note.contains("cannot list contacts"))
  );
  let chats = &response["chats"];
  let ids: Vec<&str> = chats
    .as_array()
    .into_iter()
    .flatten()
    .filter_map(|chat| chat["chat_identifier"].as_str())
    .collect();
  assert_eq!(ids, vec![SMS, GROUP, DIRECT]);
  let direct = &chats[2];
  assert_eq!(direct["kind"], "direct");
  assert_eq!(direct["service"], "imessage");
  assert_eq!(direct["participants"], json!([{ "handle": JORDAN }]));
  assert_eq!(direct["unread_count"], 2);
  assert_eq!(
    direct["last_message"],
    json!({ "date": "2026-11-01T00:09:00Z", "text": "Running late", "from_me": true })
  );
  assert!(direct.get("name").is_none());
  let group = &chats[1];
  assert_eq!(group["name"], "Trip Crew");
  assert_eq!(group["kind"], "group");
  assert_eq!(group["participants"].as_array().map(Vec::len), Some(3));
  assert!(group.get("unread_count").is_none());
  assert_eq!(group["last_message"]["event"], json!({ "kind": "left" }));
  assert_eq!(group["last_message"]["sender"], json!({ "handle": JORDAN }));
  let sms = &chats[0];
  assert_eq!(sms["service"], "sms");
  assert_eq!(sms["unread_count"], 2);
  assert!(sms["last_message"].get("text").is_none());
}

#[test]
fn pages_and_filters_chats() {
  let store = sample_store();
  let page = run(&store, "list_chats", json!({ "limit": 1, "offset": 1 }));
  assert_eq!(
    (page["total"].clone(), page["next_offset"].clone()),
    (json!(3), json!(2))
  );
  let page = &page["chats"];
  assert_eq!(page.as_array().map(Vec::len), Some(1));
  assert_eq!(page[0]["chat_identifier"], GROUP);
  let unread = run(&store, "list_chats", json!({ "unread": true }))["chats"].clone();
  assert_eq!(unread.as_array().map(Vec::len), Some(2));
  assert_eq!(unread[1]["chat_identifier"], DIRECT);
  let trip = run(&store, "list_chats", json!({ "query": "trip" }))["chats"].clone();
  assert_eq!(trip.as_array().map(Vec::len), Some(1));
  assert_eq!(trip[0]["chat_identifier"], GROUP);
  let handle = run(&store, "list_chats", json!({ "query": "rbrooks" }))["chats"].clone();
  assert_eq!(handle[0]["chat_identifier"], GROUP);
  let riley = run(&store, "list_chats", json!({ "query": "riley" }));
  assert_eq!((riley["chats"].clone(), riley["total"].clone()), (json!([]), json!(0)));
  assert!(
    riley["names_note"]
      .as_str()
      .is_some_and(|note| note.contains("handles only"))
  );
}

#[test]
fn names_participants_through_contacts_when_enabled() {
  let store = sample_store();
  let bridge = Contacts::new();
  let response = run_named(&store, "list_chats", json!({ "query": "riley" }), &bridge);
  assert!(response.get("names_note").is_none());
  let chats = &response["chats"];
  assert_eq!(chats.as_array().map(Vec::len), Some(1));
  assert_eq!(chats[0]["chat_identifier"], GROUP);
  assert_eq!(
    chats[0]["participants"],
    json!([
      { "handle": JORDAN, "name": "Jordan Park" },
      { "handle": RILEY, "name": "Riley Brooks" },
      { "handle": AVERY, "name": "Avery Chen" }
    ])
  );
  let all = run_named(&store, "list_chats", json!({}), &bridge)["chats"].clone();
  assert_eq!(all[2]["name"], "Jordan Park");
  assert_eq!(all[0]["participants"], json!([{ "handle": CASEY }]));
  assert_eq!(bridge.calls(), vec!["contacts.list_contacts", "contacts.list_contacts"]);

  let disabled = Context {
    provider: Some(&bridge),
    contacts: false,
    vision: false,
    read_attachments: true,
  };
  let plain = call_with_store(&store.path, "list_chats", &json!({}), &disabled)
    .map(|output| output.payload)
    .unwrap_or_default();
  assert!(plain["chats"][2].get("name").is_none());
  assert_eq!(bridge.calls().len(), 2, "contacts disabled must not call the bridge");
}

#[test]
fn lists_messages_in_order_with_folded_reactions() {
  let store = sample_store();
  let messages = run(&store, "list_messages", json!({ "chat_identifier": DIRECT }));
  assert_eq!(
    messages["chat"],
    json!({
      "chat_identifier": DIRECT, "kind": "direct", "service": "imessage", "participants": [{ "handle": JORDAN }]
    })
  );
  assert_eq!(messages["total"], 7);
  assert_eq!(
    guids(&messages),
    vec!["M-001", "M-002", "M-005", "M-006", "M-007", "M-008", "M-009"]
  );
  assert_eq!(
    by_guid(&messages, "M-001"),
    &json!({
      "message_identifier": "M-001",
      "date": "2026-11-01T00:00:00Z",
      "sender": { "handle": JORDAN },
      "text": "Are we still on for dinner on Friday?",
      "service": "imessage"
    })
  );
  let reply = by_guid(&messages, "M-002");
  assert_eq!(reply["text"], "Yes! The ramen place at 7");
  assert_eq!(reply["from_me"], true);
  assert_eq!(reply["status"], "read");
  assert_eq!(
    reply["reactions"],
    json!([{ "kind": "love", "sender": { "handle": JORDAN } }])
  );
  assert!(reply.get("sender").is_none());
  assert_eq!(by_guid(&messages, "M-005")["reply_to"], "M-002");
  let edited = by_guid(&messages, "M-006");
  assert_eq!(
    (edited["edited"].clone(), edited["status"].clone()),
    (json!(true), json!("delivered"))
  );
  let unsent = by_guid(&messages, "M-007");
  assert_eq!(unsent["unsent"], true);
  assert!(unsent.get("text").is_none() && unsent.get("edited").is_none());
  let photo = by_guid(&messages, "M-008");
  assert!(photo.get("text").is_none());
  assert_eq!(
    photo["attachments"],
    json!([{
      "attachment_identifier": "A-PHOTO",
      "title": "IMG_0001.jpeg",
      "kind": "photo",
      "mime_type": "image/jpeg",
      "size": 42
    }])
  );
  assert_eq!(by_guid(&messages, "M-009")["status"], "failed");
}

#[test]
fn lists_group_events_and_emoji_reactions() {
  let store = sample_store();
  let bridge = Contacts::new();
  let messages = run_named(&store, "list_messages", json!({ "chat_identifier": GROUP }), &bridge);
  assert_eq!(guids(&messages), vec!["G-001", "G-002", "G-003", "G-004", "G-006"]);
  assert_eq!(
    by_guid(&messages, "G-001")["event"],
    json!({ "kind": "renamed", "name": "Trip Crew" })
  );
  assert_eq!(
    by_guid(&messages, "G-002")["event"],
    json!({ "kind": "added", "participant": { "handle": AVERY, "name": "Avery Chen" } })
  );
  assert_eq!(by_guid(&messages, "G-006")["event"], json!({ "kind": "left" }));
  assert_eq!(
    by_guid(&messages, "G-003")["reactions"],
    json!([{ "kind": "emoji", "emoji": "🎉", "sender": { "handle": JORDAN, "name": "Jordan Park" } }])
  );
  let files = by_guid(&messages, "G-004");
  assert_eq!(files["text"], "Here is the packing list");
  assert_eq!(files["attachments"].as_array().map(Vec::len), Some(3));
  assert!(files["attachments"][0].get("file_unavailable").is_none());
  assert_eq!(files["attachments"][1]["file_unavailable"], true);
  assert_eq!(files["attachments"][2]["file_unavailable"], true);
}

#[test]
fn pages_messages_newest_page_first_and_filters_dates() {
  let store = sample_store();
  let newest = run(
    &store,
    "list_messages",
    json!({ "chat_identifier": DIRECT, "limit": 2 }),
  );
  assert_eq!(guids(&newest), vec!["M-008", "M-009"]);
  assert_eq!(
    (newest["total"].clone(), newest["next_offset"].clone()),
    (json!(7), json!(2))
  );
  let older = run(
    &store,
    "list_messages",
    json!({ "chat_identifier": DIRECT, "limit": 2, "offset": 2 }),
  );
  assert_eq!(guids(&older), vec!["M-006", "M-007"]);
  let window = run(
    &store,
    "list_messages",
    json!({
      "chat_identifier": DIRECT,
      "after": "2026-11-01T00:01:00Z",
      "before": "2026-11-01T00:07:00Z"
    }),
  );
  assert_eq!(guids(&window), vec!["M-005", "M-006"]);
  let sms = run(&store, "list_messages", json!({ "chat_identifier": SMS }));
  assert_eq!(by_guid(&sms, "S-001")["service"], "sms");
  assert_eq!(by_guid(&sms, "S-002")["status"], "delivered");
  assert!(
    by_guid(&sms, "S-003").get("text").is_none(),
    "an undecodable body has no text"
  );
}

#[test]
fn reports_missing_chats_stores_and_bad_arguments() {
  let store = sample_store();
  assert_eq!(
    error_code(
      &store,
      "list_messages",
      json!({ "chat_identifier": "iMessage;-;nobody" })
    ),
    "chat_not_found"
  );
  assert_eq!(error_code(&store, "list_messages", json!({})), "invalid_arguments");
  assert_eq!(
    error_code(
      &store,
      "list_messages",
      json!({ "chat_identifier": DIRECT, "after": "yesterday" })
    ),
    "invalid_arguments"
  );
  assert_eq!(
    error_code(&store, "list_chats", json!({ "limit": 101 })),
    "invalid_arguments"
  );
  let missing = call_with_store(
    std::path::Path::new("/nonexistent/Library/Messages/chat.db"),
    "list_chats",
    &json!({}),
    &Context::store_only(),
  );
  assert_eq!(missing.err().map(|error| error.code), Some("messages_store_not_found"));
}

#[test]
fn searches_text_and_attributed_bodies_with_evidence() {
  let store = sample_store();
  let hits = run(&store, "search_messages", json!({ "query": "ramen place" }));
  assert_eq!(guids(&hits), vec!["M-002"]);
  let hit = &hits["hits"][0];
  assert!(hit["score"].as_u64().is_some_and(|score| score > 0));
  let excerpt = hit["matches"][0]["excerpt"].as_str().unwrap_or_default();
  assert!(excerpt.contains("«ramen»") && excerpt.contains("«place»"), "{excerpt}");
  assert_eq!(hit["matches"][0]["field"], "text");
  assert_eq!(hit["chat"], json!({ "chat_identifier": DIRECT, "kind": "direct" }));
  assert_eq!(hits["total"], 1);
  assert_eq!(hit["reactions"][0]["kind"], "love");

  let book = run(&store, "search_messages", json!({ "query": "book" }));
  assert_eq!(guids(&book).len(), 2);
  let scores: Vec<u64> = book["hits"]
    .as_array()
    .into_iter()
    .flatten()
    .filter_map(|hit| hit["score"].as_u64())
    .collect();
  assert!(scores.windows(2).all(|pair| pair[0] >= pair[1]), "{scores:?}");

  assert_eq!(
    guids(&run(&store, "search_messages", json!({ "query": "liked" }))),
    Vec::<&str>::new()
  );
  let none = run(&store, "search_messages", json!({ "query": "zzzz" }));
  assert_eq!((none["hits"].clone(), none["total"].clone()), (json!([]), json!(0)));
}

#[test]
fn search_filters_by_chat_sender_and_dates() {
  let store = sample_store();
  let bridge = Contacts::new();
  let in_direct = run(
    &store,
    "search_messages",
    json!({ "query": "book", "chat_identifier": DIRECT }),
  );
  assert_eq!(guids(&in_direct), vec!["M-005"]);
  let from_riley = run_named(
    &store,
    "search_messages",
    json!({ "query": "book", "from": "riley" }),
    &bridge,
  );
  assert_eq!(guids(&from_riley), vec!["G-003"]);
  assert_eq!(
    from_riley["hits"][0]["chat"],
    json!({ "chat_identifier": GROUP, "name": "Trip Crew", "kind": "group" })
  );
  let by_number = run(
    &store,
    "search_messages",
    json!({ "query": "table", "from": "(555) 555-0103" }),
  );
  assert_eq!(guids(&by_number), vec!["S-001"]);
  let before = run(
    &store,
    "search_messages",
    json!({ "query": "book", "before": "2026-11-01T00:10:00Z" }),
  );
  assert_eq!(guids(&before), vec!["M-005"]);
  assert_eq!(
    error_code(
      &store,
      "search_messages",
      json!({ "query": "book", "chat_identifier": "nope" })
    ),
    "chat_not_found"
  );
}

#[test]
fn search_cache_rebuilds_when_the_store_changes() {
  let store = sample_store();
  run(&store, "search_messages", json!({ "query": "cabin" }));
  let first = super::search::cached_index_ptr(&store.path);
  assert!(first.is_some());
  run(&store, "search_messages", json!({ "query": "dinner" }));
  assert_eq!(super::search::cached_index_ptr(&store.path), first);
  assert!(guids(&run(&store, "search_messages", json!({ "query": "kayak" }))).is_empty());
  let conn = store.connection();
  fixture::insert_message(
    &conn,
    &Msg {
      guid: "M-NEW",
      chat: 1,
      handle: 1,
      text: Some("Bring the kayak too"),
      minute: 40,
      ..Msg::default()
    },
  );
  drop(conn);
  let found = run(&store, "search_messages", json!({ "query": "kayak" }));
  assert_eq!(guids(&found), vec!["M-NEW"]);
  assert_ne!(super::search::cached_index_ptr(&store.path), first);
}

#[test]
fn reads_attachments_in_each_format() {
  let store = sample_store();
  let text = run(&store, "get_attachment", json!({ "attachment_identifier": "A-LIST" }));
  assert_eq!(text["content"], PACKING_LIST.trim());
  assert_eq!(text["text_source"], "document");
  assert_eq!(text["kind"], "text");
  assert_eq!(text["message_identifier"], "G-004");
  assert_eq!(text["file_name"], "packing-list.txt");
  let paged = run(
    &store,
    "get_attachment",
    json!({ "attachment_identifier": "A-LIST", "max_characters": 5 }),
  );
  assert_eq!(paged["content"], "Packi");
  assert_eq!(paged["content_truncated"], true);
  assert_eq!(paged["next_offset"], 5);

  let image = call_with_store(
    &store.path,
    "get_attachment",
    &json!({ "attachment_identifier": "A-PHOTO", "format": "image" }),
    &Context::store_only(),
  )
  .unwrap_or_else(|error| panic!("{error:?}"));
  let file = image.file.unwrap_or_else(|| panic!("no file"));
  assert_eq!((file.mime_type, file.bytes.as_slice()), ("image/jpeg", fixture::JPEG));
  assert_eq!(image.payload["kind"], "photo");
  assert!(image.payload.get("rendition").is_none());

  let photo = run(&store, "get_attachment", json!({ "attachment_identifier": "A-PHOTO" }));
  assert!(
    photo["content"]
      .as_str()
      .is_some_and(|hint| hint.contains("format `image`"))
  );

  let original = call_with_store(
    &store.path,
    "get_attachment",
    &json!({ "attachment_identifier": "A-LIST", "format": "original" }),
    &Context::store_only(),
  )
  .unwrap_or_else(|error| panic!("{error:?}"));
  let exported = original.payload["file_path"].as_str().unwrap_or_default().to_owned();
  assert_eq!(std::fs::read_to_string(&exported).ok().as_deref(), Some(PACKING_LIST));
  assert!(original.file.is_some());
}

#[test]
fn refuses_missing_outside_and_unviewable_attachments() {
  let store = sample_store();
  let code = |arguments| error_code(&store, "get_attachment", arguments);
  assert_eq!(
    code(json!({ "attachment_identifier": "A-NONE" })),
    "attachment_not_found"
  );
  assert_eq!(
    code(json!({ "attachment_identifier": "A-MISSING" })),
    "attachment_file_unavailable"
  );
  assert_eq!(
    code(json!({ "attachment_identifier": "A-OUTSIDE" })),
    "attachment_file_unavailable"
  );
  assert_eq!(
    code(json!({ "attachment_identifier": "A-LIST", "format": "image" })),
    "attachment_not_viewable"
  );
  assert_eq!(
    code(json!({ "attachment_identifier": "A-LIST", "text_source": "vision" })),
    "invalid_arguments"
  );
  assert_eq!(
    code(json!({ "attachment_identifier": "A-PHOTO", "text_source": "vision" })),
    "vision_unavailable"
  );
  assert_eq!(
    code(json!({ "attachment_identifier": "A-LIST", "format": "original", "page": 1 })),
    "invalid_arguments"
  );
}

#[test]
fn never_writes_to_the_store() {
  let store = sample_store();
  let before = std::fs::read(&store.path).unwrap_or_default();
  run(&store, "list_chats", json!({}));
  run(&store, "list_messages", json!({ "chat_identifier": GROUP }));
  run(&store, "search_messages", json!({ "query": "cabin" }));
  assert_eq!(std::fs::read(&store.path).unwrap_or_default(), before);
}

#[test]
fn contact_names_need_the_list_contacts_tool() {
  use super::contact_names_allowed;
  let read = ["messages_list_chats", "contacts_list_contacts"];
  let no_read = [
    "messages_list_chats",
    "contacts_get_contact",
    "contacts_search_contacts",
  ];

  let store = sample_store();
  let bridge = Contacts::new();
  let gated = Context {
    provider: Some(&bridge),
    contacts: contact_names_allowed(&no_read),
    vision: false,
    read_attachments: true,
  };
  let plain = call_with_store(&store.path, "list_chats", &json!({}), &gated)
    .map(|output| output.payload)
    .unwrap_or_default();
  assert_eq!(plain["chats"][2]["participants"], json!([{ "handle": JORDAN }]));
  assert!(
    bridge.calls().is_empty(),
    "a sibling grant must not permit list_contacts"
  );
  let allowed = Context {
    contacts: contact_names_allowed(&read),
    ..gated
  };
  let named = call_with_store(&store.path, "list_chats", &json!({}), &allowed)
    .map(|output| output.payload)
    .unwrap_or_default();
  assert_eq!(
    named["chats"][2]["participants"],
    json!([{ "handle": JORDAN, "name": "Jordan Park" }])
  );
  assert_eq!(bridge.calls(), vec!["contacts.list_contacts"]);
}

#[test]
fn every_list_response_says_when_names_are_unavailable() {
  let store = sample_store();
  for (operation, arguments) in [
    ("list_chats", json!({})),
    ("list_messages", json!({ "chat_identifier": DIRECT })),
    ("search_messages", json!({ "query": "dinner" })),
  ] {
    let off = run(&store, operation, arguments.clone());
    let note = off["names_note"].as_str().unwrap_or_default();
    assert!(
      note.contains("cannot list contacts") && note.contains("handles only"),
      "{operation}: {note}"
    );
    let bridge = Contacts::new();
    assert!(
      run_named(&store, operation, arguments, &bridge)
        .get("names_note")
        .is_none(),
      "{operation}"
    );
  }
  struct Failing;
  impl ProviderBridge for Failing {
    fn call_provider(&self, _request: ProviderRequest) -> ProviderResponse {
      ProviderResponse {
        ok: false,
        payload_json: String::new(),
        error_json: Some(r#"{"code":"permission_denied"}"#.into()),
      }
    }
  }
  let failing = Context {
    provider: Some(&Failing),
    contacts: true,
    vision: false,
    read_attachments: true,
  };
  let failed = call_with_store(&store.path, "list_chats", &json!({}), &failing)
    .map(|output| output.payload)
    .unwrap_or_default();
  assert!(
    failed["names_note"]
      .as_str()
      .is_some_and(|note| note.contains("lookup failed"))
  );
}

#[test]
fn filters_messages_by_sender_and_attachment_kind() {
  let store = sample_store();
  let list = |arguments: Value| run(&store, "list_messages", arguments);
  let mine = list(json!({ "chat_identifier": DIRECT, "from_me": true }));
  assert_eq!(guids(&mine), vec!["M-002", "M-006", "M-007", "M-009"]);
  let theirs = list(json!({ "chat_identifier": DIRECT, "from_me": false }));
  assert_eq!(guids(&theirs), vec!["M-001", "M-005", "M-008"]);
  let photo = list(json!({ "chat_identifier": DIRECT, "attachment_kind": "photo", "from": JORDAN, "limit": 1 }));
  assert_eq!((guids(&photo), photo["total"].clone()), (vec!["M-008"], json!(1)));
  assert!(photo["messages"][0]["attachments"][0].get("file_unavailable").is_none());
  let text_files = list(json!({ "chat_identifier": GROUP, "attachment_kind": "text" }));
  assert_eq!(guids(&text_files), vec!["G-004"]);
  let any = list(json!({ "chat_identifier": GROUP, "attachment_kind": "any" }));
  assert_eq!(guids(&any), vec!["G-004"]);
  assert_eq!(
    guids(&list(json!({ "chat_identifier": GROUP, "from": "rbrooks" }))),
    vec!["G-003"]
  );
  let today = list(json!({ "chat_identifier": DIRECT, "after": "2026-11-01", "limit": 1 }));
  assert_eq!(
    (today["total"].clone(), today["next_offset"].clone()),
    (json!(7), json!(1))
  );
  assert_eq!(
    error_code(
      &store,
      "list_messages",
      json!({ "chat_identifier": DIRECT, "from": JORDAN, "from_me": true })
    ),
    "invalid_arguments"
  );
  assert_eq!(
    error_code(
      &store,
      "list_messages",
      json!({ "chat_identifier": DIRECT, "attachment_kind": "gif" })
    ),
    "invalid_arguments"
  );
  let search = |arguments: Value| run(&store, "search_messages", arguments);
  assert_eq!(
    guids(&search(json!({ "query": "packing", "attachment_kind": "text" }))),
    vec!["G-004"]
  );
  assert!(guids(&search(json!({ "query": "packing", "attachment_kind": "audio" }))).is_empty());
  assert_eq!(
    guids(&search(json!({ "query": "see", "from_me": true }))),
    vec!["M-006"]
  );
}

/// Adds a direct chat with Jordan's email handle, so "Jordan Park" names two chats.
fn add_email_chat(store: &Fixture) {
  let conn = store.connection();
  conn
    .execute(
      "INSERT INTO handle (id, service) VALUES ('jpark@example.com', 'iMessage')",
      [],
    )
    .expect("handle");
  let handle = conn.last_insert_rowid();
  conn
    .execute(
      "INSERT INTO chat (guid, style, service_name, chat_identifier) \
       VALUES ('iMessage;-;jpark@example.com', 45, 'iMessage', 'jpark@example.com')",
      [],
    )
    .expect("chat");
  let chat = conn.last_insert_rowid();
  conn
    .execute(
      "INSERT INTO chat_handle_join (chat_id, handle_id) VALUES (?1, ?2)",
      rusqlite::params![chat, handle],
    )
    .expect("join");
  fixture::insert_message(
    &conn,
    &Msg {
      guid: "E-001",
      chat,
      handle,
      text: Some("From my other address"),
      minute: 50,
      read: true,
      ..Msg::default()
    },
  );
}

#[test]
fn addresses_chats_by_name() {
  let store = sample_store();
  let bridge = Contacts::new();
  let group = run(&store, "list_messages", json!({ "chat_name": "trip crew", "limit": 1 }));
  assert_eq!(group["chat"]["chat_identifier"], GROUP);
  let by_handle = run(
    &store,
    "list_messages",
    json!({ "chat_name": "(555) 555-0101", "limit": 1 }),
  );
  assert_eq!(by_handle["chat"]["chat_identifier"], DIRECT);
  let by_contact = run_named(
    &store,
    "list_messages",
    json!({ "chat_name": "Jordan Park", "limit": 1 }),
    &bridge,
  );
  assert_eq!(by_contact["chat"]["name"], "Jordan Park");
  let scoped = run(
    &store,
    "search_messages",
    json!({ "query": "book", "chat_name": "Trip Crew" }),
  );
  assert_eq!(guids(&scoped), vec!["G-003"]);

  let missing = call_with_store(
    &store.path,
    "list_messages",
    &json!({ "chat_name": "Jordan Park" }),
    &Context::store_only(),
  )
  .err()
  .unwrap_or_else(|| panic!("no names: no match"));
  assert_eq!(missing.code, "chat_not_found");
  assert!(
    missing.message.contains("Contact names are not available"),
    "{}",
    missing.message
  );
  assert_eq!(
    error_code(
      &store,
      "list_messages",
      json!({ "chat_name": "Trip Crew", "chat_identifier": GROUP })
    ),
    "invalid_arguments"
  );
}

#[test]
fn shared_number_does_not_leave_a_namesake_group_as_the_only_target() {
  let store = sample_store();
  let bridge = Contacts::with_payload(
    json!([
      {"given_name": "Casey", "phone_numbers": [{"value": JORDAN}]},
      {"given_name": "Trip Crew", "phone_numbers": [{"value": JORDAN}]}
    ])
    .to_string(),
  );
  let _runner = super::osascript::set_runner_for_test(|_| panic!("must not send to the group"));
  let error = call_with_store(
    &store.path,
    "send_message",
    &json!({"chat_name": "Trip Crew", "text": "Hi"}),
    &with_contacts(&bridge),
  )
  .expect_err("direct chat and group");
  assert_eq!(error.code, "chat_name_ambiguous");
  let candidates = error.json();
  let direct = candidates["candidates"]
    .as_array()
    .expect("choices")
    .iter()
    .find(|c| c["chat_identifier"] == DIRECT)
    .expect("direct chat");
  assert!(direct.get("name").is_none());
  assert_eq!(candidates["candidates"].as_array().map(Vec::len), Some(2));
}

#[test]
fn short_chat_cannot_borrow_a_contact_from_one_of_two_countries() {
  let store = sample_store();
  let conn = store.connection();
  conn
    .execute("UPDATE handle SET id = '+445555550101' WHERE id = ?1", [CASEY])
    .expect("other country");
  add_email_chat(&store);
  conn
    .execute("UPDATE handle SET id = '5550101' WHERE id = 'jpark@example.com'", [])
    .expect("local");
  drop(conn);
  let bridge = Contacts::with_payload(
    json!([
      {"given_name": "Jordan", "phone_numbers": [{"value": JORDAN}]}
    ])
    .to_string(),
  );
  let local = run_named(
    &store,
    "list_messages",
    json!({"chat_identifier": "iMessage;-;jpark@example.com"}),
    &bridge,
  );
  assert!(local["chat"].get("name").is_none());
  let _runner = super::osascript::set_runner_for_test(|_| panic!("must not guess between direct chats"));
  let error = call_with_store(
    &store.path,
    "send_message",
    &json!({"chat_name": "Jordan", "text": "Hi"}),
    &with_contacts(&bridge),
  )
  .expect_err("the local chat has competing full numbers");
  assert_eq!(error.code, "chat_name_ambiguous");
  assert_eq!(error.json()["candidates"].as_array().map(Vec::len), Some(2));
}

#[test]
fn a_shared_local_contact_cannot_merge_international_chats() {
  let store = sample_store();
  let conn = store.connection();
  conn
    .execute("UPDATE handle SET id = '+445555550101' WHERE id = ?1", [CASEY])
    .expect("other country");
  drop(conn);
  let local = Contacts::new();
  let error = call_with_store(
    &store.path,
    "list_messages",
    &json!({"chat_name": "Jordan Park"}),
    &with_contacts(&local),
  )
  .expect_err("local contact matches two numbers");
  assert_eq!(error.code, "chat_name_ambiguous");
  assert_eq!(error.json()["candidates"].as_array().map(Vec::len), Some(2));
  let unnamed = run_named(&store, "list_messages", json!({"chat_identifier": SMS}), &local);
  assert!(unnamed["chat"].get("name").is_none());
  let ambiguous = call_with_store(
    &store.path,
    "search_messages",
    &json!({"chat_name": "555-0101", "query": "hello"}),
    &Context::store_only(),
  )
  .expect_err("short form matches both chats");
  assert_eq!(ambiguous.code, "chat_name_ambiguous");
  let exact = Contacts::with_payload(
    json!([
      {"identifier": "J", "given_name": "Jordan", "phone_numbers": [{"value": JORDAN}]}
    ])
    .to_string(),
  );
  for name in ["Jordan", "+1 (555) 555-0101", "15555550101"] {
    let result = run_named(&store, "list_messages", json!({"chat_name": name}), &exact);
    assert_eq!(result["chat"]["chat_identifier"], DIRECT);
    assert!(result.get("chats").is_none());
  }
  let foreign = run_named(
    &store,
    "list_messages",
    json!({"chat_name": "+44 555 555 0101"}),
    &exact,
  );
  assert_eq!(foreign["chat"]["chat_identifier"], SMS);
  assert!(foreign["chat"].get("name").is_none());
}

#[test]
fn contacts_without_chats_can_make_a_raw_number_ambiguous() {
  let store = sample_store();
  for (first, second, to) in [
    ("+12075550142", "+442075550142", "207-555-0142"),
    ("2075550142", "2125550142", "5550142"),
  ] {
    let bridge = Contacts::with_payload(
      json!([
        {"given_name": "Jordan", "phone_numbers": [{"value": first}]},
        {"given_name": "Casey", "phone_numbers": [{"value": second}]}
      ])
      .to_string(),
    );
    let _runner = super::osascript::set_runner_for_test(|_| panic!("must not dispatch"));
    let error = call_with_store(
      &store.path,
      "send_message",
      &json!({"to": to, "text": "Hi"}),
      &with_contacts(&bridge),
    )
    .expect_err("must pass the country code");
    assert_eq!(error.code, "invalid_arguments");
    assert!(error.message.contains("country code") && error.message.contains("nothing was sent"));
  }
}

#[test]
fn one_persons_chats_merge_and_different_people_stay_ambiguous() {
  let store = sample_store();
  add_email_chat(&store);
  let bridge = Contacts::new();
  let merged = run_named(
    &store,
    "list_messages",
    json!({ "chat_name": "jordan park", "limit": 2 }),
    &bridge,
  );
  assert_eq!(
    merged["chat"]["chat_identifier"], "iMessage;-;jpark@example.com",
    "most recently active first"
  );
  assert_eq!(
    merged["chats"],
    json!([
      { "chat_identifier": "iMessage;-;jpark@example.com", "service": "imessage", "handle": "jpark@example.com" },
      { "chat_identifier": DIRECT, "service": "imessage", "handle": JORDAN }
    ])
  );
  assert_eq!(
    (merged["total"].clone(), merged["next_offset"].clone()),
    (json!(8), json!(2))
  );
  assert_eq!(guids(&merged), vec!["M-009", "E-001"]);
  assert_eq!(
    by_guid(&merged, "E-001")["chat_identifier"],
    "iMessage;-;jpark@example.com"
  );
  assert_eq!(by_guid(&merged, "M-009")["chat_identifier"], DIRECT);
  let single = run(
    &store,
    "list_messages",
    json!({ "chat_identifier": DIRECT, "limit": 1 }),
  );
  assert!(single.get("chats").is_none() && single["messages"][0].get("chat_identifier").is_none());
  let searched = run_named(
    &store,
    "search_messages",
    json!({ "query": "address", "chat_name": "Jordan Park" }),
    &bridge,
  );
  assert_eq!(guids(&searched), vec!["E-001"]);

  // Two contacts both named Jordan Park are two people.
  let twins = Contacts::with_payload(
    json!([
      { "identifier": "C-JORDAN", "given_name": "Jordan", "family_name": "Park",
        "phone_numbers": [{ "value": { "string_value": "(555) 555-0101" } }] },
      { "identifier": "C-JORDAN-2", "given_name": "Jordan", "family_name": "Park",
        "email_addresses": [{ "value": "jpark@example.com" }] }
    ])
    .to_string(),
  );
  let twin_error = call_with_store(
    &store.path,
    "list_messages",
    &json!({ "chat_name": "jordan park" }),
    &with_contacts(&twins),
  )
  .err()
  .unwrap_or_else(|| panic!("two people"));
  assert_eq!(twin_error.code, "chat_name_ambiguous");
  let candidates = twin_error.json()["candidates"].clone();
  assert_eq!(candidates.as_array().map(Vec::len), Some(2));
  assert_eq!(candidates[0]["last_message_date"], "2026-11-01T00:50:00Z");
  assert!(candidates[1]["participants"][0]["handle"] == JORDAN && candidates[1]["service"] == "imessage");

  // A group with the same name as a person.
  let conn = store.connection();
  conn
    .execute(
      "INSERT INTO chat (guid, style, service_name, display_name, chat_identifier) \
       VALUES ('iMessage;+;chat-jordan', 43, 'iMessage', 'Jordan Park', 'chat-jordan')",
      [],
    )
    .expect("group");
  let group = conn.last_insert_rowid();
  fixture::insert_message(
    &conn,
    &Msg {
      guid: "J-GROUP-1",
      chat: group,
      handle: 2,
      text: Some("Group named like a person"),
      minute: 70,
      read: true,
      ..Msg::default()
    },
  );
  drop(conn);
  let mixed = call_with_store(
    &store.path,
    "list_messages",
    &json!({ "chat_name": "Jordan Park" }),
    &with_contacts(&bridge),
  )
  .err()
  .unwrap_or_else(|| panic!("group and person"));
  assert_eq!(mixed.code, "chat_name_ambiguous");
  assert_eq!(mixed.json()["candidates"].as_array().map(Vec::len), Some(3));
}

#[test]
fn text_only_reads_keep_attachment_metadata_without_checking_files() {
  let store = sample_store();
  let ctx = Context {
    read_attachments: false,
    ..Context::store_only()
  };
  for (operation, args, key) in [
    (
      "list_messages",
      json!({ "chat_identifier": GROUP, "attachment_kind": "text" }),
      "messages",
    ),
    (
      "search_messages",
      json!({ "query": "packing", "attachment_kind": "text" }),
      "hits",
    ),
  ] {
    let restricted = call_with_store(&store.path, operation, &args, &ctx).unwrap().payload;
    let card = &restricted[key][0]["attachments"][0];
    assert_eq!(card["attachment_identifier"], "A-LIST");
    assert_eq!(card["file_unavailable"], true);
    let allowed = run(&store, operation, args);
    assert!(allowed[key][0]["attachments"][0].get("file_unavailable").is_none());
  }
}

#[test]
fn file_available_keeps_messages_whose_file_is_on_this_mac() {
  let store = sample_store();
  let list = |arguments: Value| run(&store, "list_messages", arguments);
  let photo = list(json!({ "chat_identifier": DIRECT, "attachment_kind": "photo", "file_available": true }));
  assert_eq!((guids(&photo), photo["total"].clone()), (vec!["M-008"], json!(1)));
  let group_files = list(json!({ "chat_identifier": GROUP, "file_available": true }));
  assert_eq!(guids(&group_files), vec!["G-004"]);
  // G-004's photo (map.png) is not on the server Mac: it counts for attachment_kind photo, not with file_available.
  assert_eq!(
    guids(&list(json!({ "chat_identifier": GROUP, "attachment_kind": "photo" }))),
    vec!["G-004"]
  );
  let missing = list(json!({ "chat_identifier": GROUP, "attachment_kind": "photo", "file_available": true }));
  assert_eq!(
    (missing["messages"].clone(), missing["total"].clone()),
    (json!([]), json!(0))
  );
  let search = |arguments: Value| run(&store, "search_messages", arguments);
  let text = search(json!({ "query": "packing", "attachment_kind": "text", "file_available": true }));
  assert_eq!(guids(&text), vec!["G-004"]);
  assert!(
    guids(&search(
      json!({ "query": "packing", "attachment_kind": "photo", "file_available": true })
    ))
    .is_empty()
  );
}

#[test]
fn the_filter_and_the_flag_agree_whatever_transfer_state_says() {
  let store = sample_store();
  // The photo is on disk although Messages' transfer_state says otherwise; the missing map says finished.
  let conn = store.connection();
  conn
    .execute("UPDATE attachment SET transfer_state = 0 WHERE guid = 'A-PHOTO'", [])
    .expect("state");
  drop(conn);
  let photo = run(
    &store,
    "list_messages",
    json!({ "chat_identifier": DIRECT, "attachment_kind": "photo", "file_available": true }),
  );
  assert_eq!(guids(&photo), vec!["M-008"]);
  assert!(photo["messages"][0]["attachments"][0].get("file_unavailable").is_none());
  let group = run(
    &store,
    "list_messages",
    json!({ "chat_identifier": GROUP, "attachment_kind": "photo" }),
  );
  let map = &by_guid(&group, "G-004")["attachments"][1];
  assert_eq!(map["file_unavailable"], true);
  let filtered = run(
    &store,
    "list_messages",
    json!({ "chat_identifier": GROUP, "attachment_kind": "photo", "file_available": true }),
  );
  assert_eq!(filtered["total"], 0);
}
