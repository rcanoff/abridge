//! Notes and Messages selections over real HTTP authentication. The server finds both stores through `HOME`, so the
//! test runs itself again in a child process whose `HOME` is a temporary directory with the two fixture stores.

use std::path::Path;
use std::process::Command;

use serde_json::{Value, json};

use crate::tools::{
  TOOL_GET_SKILL_GUIDE, TOOL_MESSAGES_LIST_CHATS, TOOL_MESSAGES_LIST_MESSAGES, TOOL_MESSAGES_SEARCH_MESSAGES,
  TOOL_NOTES_GET_NOTE, TOOL_NOTES_LIST_FOLDERS, TOOL_NOTES_LIST_NOTES, TOOL_NOTES_SEARCH_NOTES, TOOL_SEARCH_ITEMS,
};
use crate::{
  AgentResourceChoice, BotAccess, LiveAccess, ProviderBridge, ProviderConfig, ProviderRequest, ProviderResponse,
  ServerConfig,
};

#[path = "../../tests/support/port.rs"]
mod port;

const CHILD_HOME: &str = "ABRIDGE_NATIVE_SCOPE_TEST_HOME";
const RED: &str = "red-test-key";
const BLUE: &str = "blue-test-key";
const TOOLS: [&str; 7] = [
  TOOL_NOTES_LIST_FOLDERS,
  TOOL_NOTES_LIST_NOTES,
  TOOL_NOTES_GET_NOTE,
  TOOL_NOTES_SEARCH_NOTES,
  TOOL_MESSAGES_LIST_CHATS,
  TOOL_MESSAGES_LIST_MESSAGES,
  TOOL_MESSAGES_SEARCH_MESSAGES,
];

/// One folder and one chat of the fixture stores, with an item in each and a query that finds only that item.
struct Selection {
  folder: &'static str,
  note: &'static str,
  note_query: &'static str,
  chat: &'static str,
  message: &'static str,
  message_query: &'static str,
}

const PARENT_AND_GROUP: Selection = Selection {
  folder: "fold-1",
  note: "note-h",
  note_query: "alpha unique",
  chat: "iMessage;+;chat100200300",
  message: "G-003",
  message_query: "cabin",
};

const ARCHIVE_AND_DIRECT: Selection = Selection {
  folder: "fold-2",
  note: "note-d",
  note_query: "null data",
  chat: "iMessage;-;+15555550101",
  message: "M-002",
  message_query: "ramen",
};

struct NoBridge;

impl ProviderBridge for NoBridge {
  fn call_provider(&self, _: ProviderRequest) -> ProviderResponse {
    panic!("Notes and Messages reads must not use the bridge")
  }
}

#[test]
fn credentials_select_notes_and_chats() {
  // The marker alone decides the role, so a child never starts another process.
  if let Some(home) = std::env::var_os(CHILD_HOME) {
    assert_eq!(std::env::var_os("HOME").as_ref(), Some(&home));
    for store in [
      crate::notes::default_store_path(),
      crate::messages::default_store_path(),
    ] {
      assert!(store.starts_with(&home) && store.is_file());
    }
    return serve_both_agents();
  }

  let chats = crate::messages::test_sample_store();
  let home = chats.path.ancestors().nth(3).and_then(Path::to_str).expect("temp home");
  assert_eq!(crate::messages::store_path_for_home(home), chats.path);
  let (_db, notes) = crate::notes::test_sample_store();
  let notes_copy = crate::notes::store_path_for_home(home);
  std::fs::create_dir_all(notes_copy.parent().expect("notes folder")).expect("create notes folder");
  std::fs::copy(notes, notes_copy).expect("copy notes store");

  let thread = std::thread::current();
  let test = thread
    .name()
    .filter(|name| name.starts_with("mcp::native_scope_tests::"))
    .expect("test thread name");
  let output = Command::new(std::env::current_exe().expect("test binary"))
    .args(["--exact", test, "--test-threads=1"])
    .env_clear()
    .env("HOME", home)
    .env(CHILD_HOME, home)
    .env("TZ", "UTC")
    .output()
    .expect("run child test");
  let stdout = String::from_utf8_lossy(&output.stdout);
  assert!(
    output.status.success() && stdout.contains("test result: ok. 1 passed;"),
    "{stdout}\n{}",
    String::from_utf8_lossy(&output.stderr)
  );
}

fn serve_both_agents() {
  let folders = crate::list_note_folders_for_settings().expect("folders");
  let chats = crate::list_message_chats_for_settings().expect("chats");
  let parent = pick(&folders, |title| title.ends_with("Notes"));
  let archive = pick(&folders, |title| title.ends_with("Archive"));
  let group = pick(&chats, |title| title.starts_with("Trip Crew"));
  let direct = pick(&chats, |title| title.starts_with("+15555550101"));

  let red = agent("red", RED, &[parent], &[group]);
  let blue = agent("blue", BLUE, &[archive], &[direct]);
  let capabilities: Vec<String> = ["notes.read", "notes.search", "messages.read", "messages.search"]
    .map(str::to_owned)
    .into();
  let port = port::reserve_port().port;
  let config = ServerConfig {
    host: "127.0.0.1".into(),
    port,
    bots: vec![red, blue.clone()],
    app_version: "test".into(),
    enabled_providers: ["notes", "messages"]
      .map(|name| ProviderConfig {
        name: name.into(),
        enabled: true,
      })
      .into(),
    enabled_capabilities: capabilities.clone(),
    mail_accounts: vec![],
    mail_data_dir: String::new(),
  };
  let handle = crate::create_server(config, Box::new(NoBridge)).expect("server");
  handle.start().expect("start");
  // Only the first agent's selection changes; both keys and the listener stay.
  let reselect_red = |folder_ids: &[&str], chat_ids: &[&str]| {
    handle
      .update_access(LiveAccess {
        bots: vec![agent("red", RED, folder_ids, chat_ids), blue.clone()],
        enabled_capabilities: capabilities.clone(),
        writable_mail: vec![],
        sendable_mail: vec![],
        remote_enabled: false,
        host: None,
        peers: vec![],
      })
      .expect("update access");
  };
  let blue_is_unchanged = || {
    check(port, BLUE, &ARCHIVE_AND_DIRECT, true);
    check(port, BLUE, &PARENT_AND_GROUP, false);
  };

  assert_eq!(
    port::http_post("/mcp", "127.0.0.1", port, "{}", Some("unknown-key")).0,
    401
  );
  check(port, RED, &PARENT_AND_GROUP, true);
  check(port, RED, &ARCHIVE_AND_DIRECT, false);
  blue_is_unchanged();

  // IDs that no longer match anything keep the tools but show nothing.
  reselect_red(&["notes-folder-v1:gone"], &["chat-v1-gone"]);
  check(port, RED, &PARENT_AND_GROUP, false);
  check(port, RED, &ARCHIVE_AND_DIRECT, false);
  assert_eq!(call(port, RED, TOOL_NOTES_LIST_FOLDERS, json!({}), false), json!([]));
  assert_eq!(call(port, RED, TOOL_NOTES_LIST_NOTES, json!({}), false), json!([]));
  assert_eq!(
    call(port, RED, TOOL_MESSAGES_LIST_CHATS, json!({}), false),
    json!({"chats": [], "total": 0, "names_note": names_note(port, RED)})
  );
  blue_is_unchanged();

  reselect_red(&[archive], &[direct]);
  check(port, RED, &ARCHIVE_AND_DIRECT, true);
  check(port, RED, &PARENT_AND_GROUP, false);
  blue_is_unchanged();

  reselect_red(&[], &[]);
  let listed = rpc(port, RED, "tools/list", json!({}));
  let listed: Vec<&Value> = listed["tools"]
    .as_array()
    .expect("tools")
    .iter()
    .map(|tool| &tool["name"])
    .collect();
  assert_eq!(listed, [TOOL_GET_SKILL_GUIDE]);
  for tool in TOOLS.into_iter().chain([TOOL_SEARCH_ITEMS]) {
    assert_eq!(
      call(port, RED, tool, json!({}), true)["code"],
      "capability_disabled",
      "{tool}"
    );
  }
  blue_is_unchanged();
  handle.stop().expect("stop");
}

fn pick(choices: &[AgentResourceChoice], matches: impl Fn(&str) -> bool) -> &str {
  let mut found = choices.iter().filter(|choice| matches(&choice.title));
  let choice = found.next().expect("fixture choice");
  assert!(found.next().is_none(), "two choices match");
  &choice.id
}

fn agent(id: &str, key: &str, folder_ids: &[&str], chat_ids: &[&str]) -> BotAccess {
  let owned = |ids: &[&str]| Some(ids.iter().map(|id| (*id).to_owned()).collect());
  BotAccess {
    bot_id: id.into(),
    bearer_token: key.into(),
    tool_names: TOOLS.map(str::to_owned).into(),
    reminder_list_ids: None,
    calendar_ids: None,
    mail_account_tools: Default::default(),
    can_send_message_files: false,
    approvals: None,
    chat_ids: owned(chat_ids),
    note_folder_ids: owned(folder_ids),
    contact_ids: None,
  }
}

/// Lists and direct reads show the selection's items or treat them as missing. A search for one of them returns
/// that item alone, or an empty response with nothing else in it.
fn check(port: u16, key: &str, selection: &Selection, visible: bool) {
  let Selection {
    folder,
    note,
    note_query,
    chat,
    message,
    message_query,
  } = selection;
  for (tool, pointer, field, id) in [
    (TOOL_NOTES_LIST_FOLDERS, "", "identifier", folder),
    (TOOL_NOTES_LIST_NOTES, "", "identifier", note),
    (TOOL_MESSAGES_LIST_CHATS, "/chats", "chat_identifier", chat),
  ] {
    let found = call(port, key, tool, json!({}), false);
    let rows = found.pointer(pointer).and_then(Value::as_array).expect("list");
    assert_eq!(
      rows.iter().any(|row| row[field] == *id),
      visible,
      "{tool} {id}: {found}"
    );
  }

  let names_note = names_note(port, key);
  // The search across apps leaves out `items` when there are none; its note about names is always there.
  let no_items = json!({"store_notes": [{"store": "messages", "note": names_note}]});
  let no_hits = json!({"hits": [], "total": 0, "names_note": names_note});
  // Notes returns a bare array, so its list is the whole response.
  for (tool, query, list, id_field, id, empty) in [
    (TOOL_NOTES_SEARCH_NOTES, note_query, "", "identifier", note, &json!([])),
    (
      TOOL_SEARCH_ITEMS,
      note_query,
      "/items",
      "note_identifier",
      note,
      &no_items,
    ),
    (
      TOOL_MESSAGES_SEARCH_MESSAGES,
      message_query,
      "/hits",
      "message_identifier",
      message,
      &no_hits,
    ),
    (
      TOOL_SEARCH_ITEMS,
      message_query,
      "/items",
      "message_identifier",
      message,
      &no_items,
    ),
  ] {
    let found = call(port, key, tool, json!({"query": query}), false);
    if !visible {
      assert_eq!(&found, empty, "{tool} {query}");
      continue;
    }
    let items = found.pointer(list).and_then(Value::as_array).expect("results");
    assert_eq!(items.len(), 1, "{tool} {query}: {found}");
    assert_eq!(items[0][id_field], *id, "{tool} {query}");
    assert!(found.get("store_errors").is_none(), "{tool}: {found}");
    if tool == TOOL_MESSAGES_SEARCH_MESSAGES {
      assert_eq!(found["total"], 1);
    }
  }

  for (tool, field, target, absent, id, code) in [
    (
      TOOL_NOTES_GET_NOTE,
      "note_identifier",
      note,
      "note-absent",
      note,
      "not_found",
    ),
    (
      TOOL_MESSAGES_LIST_MESSAGES,
      "chat_identifier",
      chat,
      "iMessage;-;nobody",
      message,
      "chat_not_found",
    ),
  ] {
    let found = call(port, key, tool, json!({field: target}), !visible);
    if visible {
      if tool == TOOL_NOTES_GET_NOTE {
        assert_eq!(found["identifier"], *id, "{tool}: {found}");
      } else {
        let messages = found["messages"].as_array().expect("messages");
        assert!(
          messages.iter().any(|row| row["message_identifier"] == *id),
          "{tool} {id}: {found}"
        );
      }
    } else {
      // Neither message quotes the request, so a hidden item and one that never existed must read the same.
      assert_eq!(found, call(port, key, tool, json!({field: absent}), true), "{tool}");
      assert_eq!(found["code"], code, "{tool}");
    }
  }
}

/// The fixed note that contact names are off, read from a chat list that matches nothing.
fn names_note(port: u16, key: &str) -> Value {
  let mut found = call(port, key, TOOL_MESSAGES_LIST_CHATS, json!({"query": "zzabsent"}), false);
  let note = found["names_note"].take();
  assert!(
    note
      .as_str()
      .is_some_and(|text| text.starts_with("Contact names are not available")),
    "{note}"
  );
  assert_eq!(found, json!({"chats": [], "total": 0, "names_note": null}));
  note
}

fn call(port: u16, key: &str, tool: &str, args: Value, error: bool) -> Value {
  let result = rpc(port, key, "tools/call", json!({"name": tool, "arguments": args}));
  assert_eq!(result["isError"], error, "{tool}: {result}");
  assert_eq!(result["content"].as_array().map(Vec::len), Some(1), "{tool}: {result}");
  serde_json::from_str(result["content"][0]["text"].as_str().expect("text")).expect("tool JSON")
}

fn rpc(port: u16, key: &str, method: &str, params: Value) -> Value {
  let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).to_string();
  let (status, response) = port::http_post("/mcp", "127.0.0.1", port, &body, Some(key));
  assert_eq!(status, 200, "{response}");
  serde_json::from_str::<Value>(&response).expect("JSON-RPC")["result"].take()
}
