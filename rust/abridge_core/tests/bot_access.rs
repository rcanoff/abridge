//! Real HTTP requests against a shared listener. Only the Apple callback is a fixture.
#[path = "bot_access/approvals.rs"]
mod approvals;
#[path = "bot_access/live.rs"]
mod live;
mod support;

use std::sync::{Arc, Mutex};

use abridge_core::{
  ActionApproval, ApprovalBridge, BotAccess, BotApprovals, ProviderConfig, ProviderRequest, ProviderResponse,
  ServerConfig, create_server, create_server_with_approvals, list_bot_tools, validate_config,
};
use serde_json::{Value, json};
use support::mock_provider::MockProviderBridge;
use support::port::{allocate_test_port, http_post};

const RED: &str = "red-test-key";
const BLUE: &str = "blue-test-key";
const GUIDE: &str = "abridge_get_skill_guide";
const SEARCH: &str = "abridge_search_items";
const LOG: &str = "diagnostics_get_usage_log";
const LIST: &str = "eventkit_reminders_list_lists";
const GET: &str = "eventkit_reminders_get_reminder";

fn bot(id: &str, key: &str, names: &[&str]) -> BotAccess {
  BotAccess {
    bot_id: id.into(),
    bearer_token: key.into(),
    tool_names: names.iter().map(|name| (*name).into()).collect(),
    reminder_list_ids: None,
    calendar_ids: None,
    mail_account_tools: Default::default(),
    can_send_message_files: false,
    approvals: None,
    chat_ids: None,
    note_folder_ids: None,
    contact_ids: None,
  }
}

fn config(bots: Vec<BotAccess>) -> ServerConfig {
  ServerConfig {
    host: "127.0.0.1".into(),
    port: allocate_test_port(),
    bots,
    app_version: "test".into(),
    enabled_providers: ["eventkit", "contacts", "diagnostics", "mapkit"]
      .into_iter()
      .map(|name| ProviderConfig {
        name: name.into(),
        enabled: true,
      })
      .collect(),
    enabled_capabilities: [
      "eventkit.reminders.read",
      "eventkit.reminders.search",
      "eventkit.reminders.edit",
      "eventkit.reminders.create",
      "eventkit.reminders.complete",
      "eventkit.reminders.alarms",
      "eventkit.reminders.recurrence",
      "eventkit.events.search",
      "eventkit.events.edit",
      "eventkit.events.alarms",
      "eventkit.events.recurrence",
      "eventkit.calendars.create",
      "diagnostics.read",
      "contacts.read",
      "mapkit.navigation",
      "mapkit.read",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect(),
    mail_accounts: vec![],
    mail_data_dir: String::new(),
  }
}

fn rpc(port: u16, key: &str, method: &str, params: Value) -> Value {
  let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
  let (path, header) = if key == BLUE {
    (format!("/mcp/{key}"), None)
  } else {
    ("/mcp".into(), Some(key))
  };
  let (status, response) = http_post(&path, "127.0.0.1", port, &body.to_string(), header);
  assert_eq!(status, 200, "{response}");
  serde_json::from_str::<Value>(&response).unwrap()["result"].take()
}

fn call(port: u16, key: &str, tool: &str, args: Value, error: bool) -> Value {
  let result = rpc(port, key, "tools/call", json!({"name":tool, "arguments":args}));
  assert_eq!(result["isError"], error, "{tool}: {result}");
  serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
}

fn names(port: u16, key: &str) -> Vec<String> {
  rpc(port, key, "tools/list", json!({}))["tools"]
    .as_array()
    .unwrap()
    .iter()
    .map(|tool| tool["name"].as_str().unwrap().to_owned())
    .collect()
}

#[test]
fn tunnel_uses_only_its_bot_and_only_successful_tunneled_requests_verify_it() {
  let config = config(vec![bot("red", RED, &[]), bot("blue", BLUE, &[LIST])]);
  let port = config.port;
  let handle = create_server(config, Box::new(MockProviderBridge::new())).unwrap();
  assert!(handle.open_tunnel("red".into()).is_err());
  handle.start().unwrap();
  handle.set_usage_logging_enabled(false);
  assert!(handle.open_tunnel("unknown".into()).is_err());
  let red = handle.open_tunnel("red".into()).unwrap();
  let blue = handle.open_tunnel("blue".into()).unwrap();
  let token = red.bearer_token();
  assert_ne!(token, RED);
  assert_eq!(names(port, RED), [GUIDE]);
  call(port, RED, GUIDE, json!({}), false);
  call(port, &blue.bearer_token(), GUIDE, json!({}), false);
  assert_eq!(red.last_list_micros(), 0);
  assert_eq!(names(port, &token), [GUIDE]);
  assert!(red.last_list_micros() > 0);
  assert_eq!(call(port, &token, LIST, json!({}), true)["code"], "capability_disabled");
  call(port, &token, GUIDE, json!({"topic":"contacts"}), true);
  assert_eq!(red.last_guide_micros(), 0);
  call(port, &token, GUIDE, json!({}), false);
  assert!(red.last_guide_micros() > 0);
  handle.stop().unwrap();
}

#[test]
fn tunnel_keys_die_on_pause_replacement_drop_and_restart_without_revoking_the_bot() {
  let config = config(vec![bot("red", RED, &[])]);
  let port = config.port;
  let handle = create_server(config, Box::new(MockProviderBridge::new())).unwrap();
  handle.start().unwrap();
  let denied = |key: &str| {
    assert_eq!(http_post("/mcp", "127.0.0.1", port, "{}", Some(key)).0, 401);
  };
  let first = handle.open_tunnel("red".into()).unwrap();
  let key = first.bearer_token();
  assert_eq!(http_post(&format!("/mcp/{key}"), "127.0.0.1", port, "{}", None).0, 401);
  first.cancel();
  denied(&key);
  let previous = handle.open_tunnel("red".into()).unwrap();
  let next = handle.open_tunnel("red".into()).unwrap();
  denied(&previous.bearer_token());
  previous.cancel();
  let active = next.bearer_token();
  assert_eq!(names(port, &active), [GUIDE]);
  drop(next);
  denied(&active);
  let last = handle.open_tunnel("red".into()).unwrap();
  handle.stop().unwrap();
  handle.start().unwrap();
  denied(&last.bearer_token());
  assert_eq!(names(port, RED), [GUIDE]);
  handle.stop().unwrap();
}

#[test]
fn header_and_path_cannot_borrow_a_sibling_or_another_bots_guide() {
  let mut red = bot(
    "red",
    RED,
    &[
      LIST,
      "eventkit_reminders_create_list",
      "eventkit_calendars_create_calendar",
    ],
  );
  red.reminder_list_ids = Some(vec!["red-list".into()]);
  red.calendar_ids = Some(vec![]);
  let blue = bot("blue", BLUE, &[GET, "contacts_list_groups", LOG]);
  let config = config(vec![red, blue]);
  let port = config.port;
  let mock = MockProviderBridge::new();
  let handle = create_server(config, Box::new(mock.clone_for_server())).unwrap();
  handle.start().unwrap();

  let init = json!({"clientInfo":{"name":"codex"},"bot_id":"blue"});
  assert!(
    !rpc(port, RED, "initialize", init.clone())
      .to_string()
      .contains("Contacts")
  );
  assert!(rpc(port, BLUE, "initialize", init).to_string().contains("Contacts"));
  assert_eq!(names(port, RED), [LIST, GUIDE]);
  assert!(names(port, BLUE).iter().any(|name| name == GET));
  let guide = call(port, RED, GUIDE, json!({"topic":"reminders"}), false);
  assert!(guide["guide"].as_str().unwrap().contains(LIST));
  assert!(!guide.to_string().contains(GET));
  call(port, RED, GUIDE, json!({"topic":"contacts"}), true);
  for denied in [
    GET,
    LOG,
    SEARCH,
    "eventkit_reminders_create_list",
    "eventkit_calendars_create_calendar",
  ] {
    assert_eq!(call(port, RED, denied, json!({}), true)["code"], "capability_disabled");
  }
  assert_eq!(call(port, BLUE, LIST, json!({}), true)["code"], "capability_disabled");
  assert_eq!(*mock.call_count.lock().unwrap(), 0);
  call(
    port,
    RED,
    LIST,
    json!({"reminder_list_ids":["blue-list"],"calendar_ids":null}),
    false,
  );
  let request = mock.last_request.lock().unwrap().take().unwrap();
  assert_eq!(request.reminder_list_ids.unwrap(), ["red-list"]);
  assert_eq!(request.calendar_ids, Some(vec![]));
  call(port, BLUE, GET, json!({"calendar_item_identifier":"r1"}), false);
  assert!(
    mock
      .last_request
      .lock()
      .unwrap()
      .take()
      .unwrap()
      .reminder_list_ids
      .is_none()
  );

  let clients = handle.recent_client_handshakes();
  assert_eq!(
    clients
      .iter()
      .map(|c| (c.client_id.as_str(), c.bot_id.as_deref()))
      .collect::<Vec<_>>(),
    [("codex", Some("red")), ("codex", Some("blue"))]
  );
  assert!(
    handle
      .usage_audit_entries()
      .iter()
      .any(|entry| entry.bot_id.as_deref() == Some("red") && entry.tool_name.as_deref() == Some(GET) && !entry.success)
  );
  call(port, RED, GUIDE, json!({}), false);
  let log = call(port, BLUE, LOG, json!({"limit":2}), false);
  assert_eq!(log["entries"][0]["tool_name"], GET);
  assert_eq!(log["entries"][1]["tool_name"], LOG);
  let all = call(port, BLUE, LOG, json!({}), false).to_string();
  for private in [GUIDE, "bot_id", "server_start", RED, BLUE] {
    assert!(!all.contains(private), "{all}");
  }
  handle.stop().unwrap();
}

#[test]
fn aggregate_uses_only_each_bots_search_tools_and_scopes() {
  let mut red = bot("red", RED, &["eventkit_reminders_search_reminders"]);
  red.reminder_list_ids = Some(vec!["r1".into()]);
  let mut blue = bot("blue", BLUE, &["eventkit_events_search_events"]);
  blue.calendar_ids = Some(vec!["c1".into()]);
  let config = config(vec![red, blue]);
  let port = config.port;
  let mock = MockProviderBridge::new();
  let handle = create_server(config, Box::new(mock.clone_for_server())).unwrap();
  handle.start().unwrap();
  for (key, operation, other) in [
    (RED, "search_reminders", "events"),
    (BLUE, "search_events", "reminders"),
  ] {
    assert!(names(port, key).iter().any(|name| name == SEARCH));
    let found = call(
      port,
      key,
      SEARCH,
      json!({"query":"alpha", "stores":["events","reminders"]}),
      false,
    );
    assert!(
      found["store_errors"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["store"] == other && e["code"] == "capability_disabled")
    );
    let request = mock.last_request.lock().unwrap().take().unwrap();
    assert_eq!(request.operation, operation);
    if key == RED {
      assert_eq!(request.reminder_list_ids.unwrap(), ["r1"]);
    } else {
      assert_eq!(request.calendar_ids.unwrap(), ["c1"]);
    }
  }
  assert_eq!(*mock.call_count.lock().unwrap(), 2);
  handle.stop().unwrap();
}

#[test]
fn message_files_are_scoped_separately_from_text() {
  let send = "messages_send_message";
  let list = "messages_list_messages";
  let search = "messages_search_messages";
  let red = bot("red", RED, &[send, list, search]);
  let mut blue = bot("blue", BLUE, &[send, list, search, "messages_get_attachment"]);
  blue.can_send_message_files = true;
  let mut config = config(vec![red, blue]);
  config.enabled_providers.push(ProviderConfig {
    name: "messages".into(),
    enabled: true,
  });
  config
    .enabled_capabilities
    .extend(["messages.read".into(), "messages.search".into(), "messages.send".into()]);
  let port = config.port;
  let handle = create_server(config, Box::new(MockProviderBridge::new())).unwrap();
  handle.start().unwrap();
  for (key, files) in [(RED, false), (BLUE, true)] {
    let listed = rpc(port, key, "tools/list", json!({}));
    let fields = |name: &str| {
      &listed["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == name)
        .unwrap()["inputSchema"]["properties"]
    };
    assert!(fields(send).get("text").is_some());
    assert_eq!(fields(send).get("file_paths").is_some(), files);
    for tool in [list, search] {
      assert_eq!(fields(tool).get("file_available").is_some(), files);
      assert!(fields(tool).get("attachment_kind").is_some());
    }
  }
  // No recipient and no usable file, even if authorization regresses.
  let error = call(
    port,
    RED,
    send,
    json!({"text":"hello", "file_paths":["relative.txt"]}),
    true,
  );
  assert_eq!(error["code"], "capability_disabled");
  assert!(
    error["message"]
      .as_str()
      .unwrap()
      .contains("nothing was changed or sent")
  );
  handle.stop().unwrap();
}

#[test]
fn inline_grants_do_not_unlock_setters_or_cross_domains() {
  let update = "eventkit_reminders_update_reminder";
  let event = "eventkit_events_update_event";
  let set = "eventkit_reminders_set_reminder_alarms";
  let red = bot(
    "red",
    RED,
    &[
      update,
      event,
      "eventkit.reminders.alarms",
      "eventkit.events.recurrence",
      "mapkit_open_navigation",
    ],
  );
  let blue = bot(
    "blue",
    BLUE,
    &[
      update,
      set,
      "eventkit.events.alarms",
      "eventkit.reminders.recurrence",
      "mapkit_get_place",
    ],
  );
  let config = config(vec![red, blue]);
  let port = config.port;
  let mock = MockProviderBridge::new();
  let handle = create_server(config, Box::new(mock.clone_for_server())).unwrap();
  handle.start().unwrap();
  let alarms = json!({"calendar_item_identifier":"r", "alarms":[]});
  for (tool, args) in [
    (set, alarms.clone()),
    (update, json!({"calendar_item_identifier":"r", "recurrence_rules":null})),
    (update, json!({"calendar_item_identifier":"r", "is_completed":true})),
    (
      update,
      json!({"calendar_item_identifier":"r", "calendar_identifier":"other"}),
    ),
    (event, json!({"event_identifier":"e", "alarms":null})),
    (
      "mapkit_open_navigation",
      json!({"source":{"identifier":"p"}, "destination":{"identifier":"q"}}),
    ),
  ] {
    assert_eq!(call(port, RED, tool, args, true)["code"], "capability_disabled");
  }
  assert_eq!(*mock.call_count.lock().unwrap(), 0);
  call(port, BLUE, set, alarms.clone(), false);
  call(port, RED, update, alarms, false);
  call(
    port,
    RED,
    event,
    json!({"event_identifier":"e", "recurrence_rules":[]}),
    false,
  );
  assert_eq!(*mock.call_count.lock().unwrap(), 3);
  handle.stop().unwrap();
}

const CONTACT_TOOLS: [&str; 7] = [
  "contacts_create_contact",
  "contacts_delete_contact",
  "contacts_get_contact",
  "contacts_list_contacts",
  "contacts_list_groups",
  "contacts_search_contacts",
  "contacts_update_contact",
];

fn contacts_bot(id: &str, key: &str, contact_ids: Option<&[&str]>) -> BotAccess {
  let mut bot = bot(id, key, &CONTACT_TOOLS);
  bot.tool_names.push(LIST.into());
  bot.contact_ids = contact_ids.map(|ids| ids.iter().map(|id| (*id).into()).collect());
  bot
}

fn contacts_config(bots: Vec<BotAccess>) -> ServerConfig {
  let mut config = config(bots);
  config
    .enabled_capabilities
    .extend(["contacts.search", "contacts.create", "contacts.edit", "contacts.delete"].map(str::to_owned));
  config
}

fn contact_names(port: u16, key: &str) -> Vec<String> {
  let mut names = names(port, key);
  names.retain(|name| name.starts_with("contacts_"));
  names.sort_unstable();
  names
}

#[test]
fn contact_scope_comes_only_from_the_authenticated_agent() {
  const EMPTY: &str = "green-test-key";
  let red = contacts_bot("red", RED, Some(&["private-card"]));
  let blue = contacts_bot("blue", BLUE, None);
  let green = contacts_bot("green", EMPTY, Some(&[]));
  let config = contacts_config(vec![red, blue.clone(), green]);
  assert!(!format!("{config:?}").contains("private-card"));
  let port = config.port;
  let mock = MockProviderBridge::new();
  let handle = create_server(config, Box::new(mock.clone_for_server())).unwrap();
  handle.start().unwrap();

  assert_eq!(
    contact_names(port, RED),
    [
      "contacts_delete_contact",
      "contacts_get_contact",
      "contacts_list_contacts",
      "contacts_search_contacts",
      "contacts_update_contact",
    ]
  );
  assert_eq!(contact_names(port, BLUE), CONTACT_TOOLS);
  assert!(contact_names(port, EMPTY).is_empty());
  for (key, tool) in [
    (RED, "contacts_list_groups"),
    (RED, "contacts_create_contact"),
    (EMPTY, "contacts_list_contacts"),
    (EMPTY, "contacts_get_contact"),
  ] {
    let args = json!({"contact_identifier":"private-card", "contact_ids":["private-card"]});
    assert_eq!(call(port, key, tool, args, true)["code"], "capability_disabled");
  }
  assert_eq!(*mock.call_count.lock().unwrap(), 0);

  let sent = |key: &str, tool: &str, args: Value| {
    call(port, key, tool, args, false);
    mock.last_request.lock().unwrap().take().unwrap().contact_ids
  };
  let only = Some(vec!["private-card".to_owned()]);
  for (tool, args) in [
    ("contacts_list_contacts", json!({"contact_ids":["other"]})),
    ("contacts_search_contacts", json!({"query":"a", "contact_ids":null})),
    ("contacts_search_contacts", json!({"name":"a", "contact_ids":[]})),
    (
      "contacts_get_contact",
      json!({"contact_identifier":"other", "contact_ids":["other"]}),
    ),
    (
      "contacts_delete_contact",
      json!({"contact_identifier":"other", "contact_ids":["other"]}),
    ),
  ] {
    assert_eq!(sent(RED, tool, args.clone()), only, "{tool}");
    assert_eq!(sent(BLUE, tool, args), None, "{tool}");
  }
  assert_eq!(sent(RED, LIST, json!({})), None);
  assert!(!format!("{:?}", handle.usage_audit_entries()).contains("private-card"));

  // Clearing one agent's selection takes effect on the running listener and leaves the other alone.
  let cleared = contacts_bot("red", RED, Some(&[]));
  handle
    .update_access(live::policy(contacts_config(vec![cleared, blue])))
    .unwrap();
  assert!(contact_names(port, RED).is_empty());
  assert_eq!(contact_names(port, BLUE), CONTACT_TOOLS);
  handle.stop().unwrap();
}

struct Denier(Arc<Mutex<Vec<ProviderRequest>>>);

impl ApprovalBridge for Denier {
  fn request_approval(&self, _: Arc<ActionApproval>, _: String) {
    panic!("expected a scoped Apple request")
  }

  fn call_with_approval(&self, request: ProviderRequest, ticket: Arc<ActionApproval>) -> ProviderResponse {
    self.0.lock().unwrap().push(request);
    ticket.decide(false);
    ticket.failure()
  }
}

#[test]
fn asking_carries_the_same_contact_scope() {
  let update = "contacts_update_contact";
  let mut red = contacts_bot("red", RED, Some(&["card"]));
  red.approvals = Some(BotApprovals {
    tool_names: vec![update.into()],
    ..Default::default()
  });
  let config = contacts_config(vec![red]);
  let port = config.port;
  let mock = MockProviderBridge::new();
  let asked = Arc::default();
  let owner = Denier(Arc::clone(&asked));
  let handle = create_server_with_approvals(config, Box::new(mock.clone_for_server()), Box::new(owner)).unwrap();
  handle.start().unwrap();
  let args = json!({"contact_identifier":"other", "nickname":"a", "contact_ids":["other"]});
  assert_eq!(call(port, RED, update, args, true)["code"], "approval_denied");
  let asked = asked.lock().unwrap();
  assert_eq!(asked.len(), 1);
  assert_eq!(asked[0].contact_ids, Some(vec!["card".to_owned()]));
  assert_eq!(*mock.call_count.lock().unwrap(), 0);
  handle.stop().unwrap();
}

#[test]
fn revoked_or_conflicting_credentials_never_select_a_bot() {
  let mut config = config(vec![bot("red", RED, &[LIST]), bot("blue", BLUE, &[GET])]);
  let port = config.port;
  let first = create_server(config.clone(), Box::new(MockProviderBridge::new())).unwrap();
  first.start().unwrap();
  assert_eq!(names(port, RED), [LIST, GUIDE]);
  assert_eq!(
    http_post("/mcp/blue-test-key", "127.0.0.1", port, "{}", Some(RED)).0,
    401
  );
  first.stop().unwrap();
  config.bots.remove(0);
  let next = create_server(config, Box::new(MockProviderBridge::new())).unwrap();
  next.start().unwrap();
  for (path, key) in [
    ("/mcp", Some(RED)),
    ("/mcp/red-test-key", None),
    ("/mcp", Some("unknown")),
  ] {
    let (status, body) = http_post(path, "127.0.0.1", port, "{}", key);
    assert_eq!(status, 401);
    assert!(!body.contains(RED));
  }
  assert_eq!(names(port, BLUE), [GET, GUIDE]);
  next.stop().unwrap();
}

#[test]
fn bot_identity_is_unambiguous_and_debug_redacts_credentials() {
  for other in [bot("red", BLUE, &[]), bot("blue", RED, &[]), bot(" ", BLUE, &[])] {
    let config = config(vec![bot("red", RED, &[]), other]);
    let message = validate_config(&config).unwrap_err().to_string();
    for key in [RED, BLUE] {
      assert!(!message.contains(key));
      assert!(!format!("{config:?}").contains(key));
    }
  }
}

#[test]
fn catalog_separates_inline_grants_from_public_mcp_names() {
  let tools = list_bot_tools();
  for name in [
    "eventkit.reminders.alarms",
    "eventkit.reminders.recurrence",
    "eventkit.events.alarms",
    "eventkit.events.recurrence",
  ] {
    assert!(tools.iter().any(|t| t.name == name && t.capability_id == name));
  }
  assert!(
    tools
      .iter()
      .any(|t| t.name == GET && t.capability_id == "eventkit.reminders.read")
  );
  assert!(tools.iter().all(|t| ![LOG, SEARCH, GUIDE].contains(&t.name.as_str())));
}
