mod support;

use abridge_core::{ProviderConfig, ServerConfig, create_server, start_server, stop_server};
use serde_json::{Value, json};
use support::mock_provider::MockProviderBridge;
use support::port::{allocate_test_port, http_post_json};

const TEST_TOKEN: &str = "integration-test-token";
const APP_VERSION: &str = "1.2.3-4-gabc1234";
const PROTOCOL_VERSION: &str = "2024-11-05";
const SKILL_GUIDE: &str = "abridge_get_skill_guide";

fn tool_input_property_items_type(response: &str, tool_name: &str, property: &str) -> Option<String> {
  let envelope: Value = serde_json::from_str(response).ok()?;
  let tools = envelope.get("result")?.get("tools")?.as_array()?;
  let tool = tools
    .iter()
    .find(|tool| tool.get("name").and_then(Value::as_str) == Some(tool_name))?;
  tool
    .get("inputSchema")?
    .get("properties")?
    .get(property)?
    .get("items")?
    .get("type")?
    .as_str()
    .map(str::to_owned)
}

fn config_on_port(port: u16, enabled_capabilities: Vec<String>) -> ServerConfig {
  ServerConfig {
    host: "127.0.0.1".into(),
    port,
    bearer_token: TEST_TOKEN.into(),
    app_version: APP_VERSION.into(),
    enabled_providers: vec![ProviderConfig {
      name: "eventkit".into(),
      enabled: true,
    }],
    enabled_capabilities,
    mail_accounts: vec![],
    mail_data_dir: String::new(),
  }
}

fn contacts_config_on_port(port: u16, enabled_capabilities: Vec<String>) -> ServerConfig {
  ServerConfig {
    host: "127.0.0.1".into(),
    port,
    bearer_token: TEST_TOKEN.into(),
    app_version: APP_VERSION.into(),
    enabled_providers: vec![ProviderConfig {
      name: "contacts".into(),
      enabled: true,
    }],
    enabled_capabilities,
    mail_accounts: vec![],
    mail_data_dir: String::new(),
  }
}

fn mapkit_config_on_port(port: u16, enabled_capabilities: Vec<String>) -> ServerConfig {
  ServerConfig {
    host: "127.0.0.1".into(),
    port,
    bearer_token: TEST_TOKEN.into(),
    app_version: APP_VERSION.into(),
    enabled_providers: vec![ProviderConfig {
      name: "mapkit".into(),
      enabled: true,
    }],
    enabled_capabilities,
    mail_accounts: vec![],
    mail_data_dir: String::new(),
  }
}

fn corelocation_config_on_port(port: u16, enabled_capabilities: Vec<String>) -> ServerConfig {
  ServerConfig {
    host: "127.0.0.1".into(),
    port,
    bearer_token: TEST_TOKEN.into(),
    app_version: APP_VERSION.into(),
    enabled_providers: vec![ProviderConfig {
      name: "corelocation".into(),
      enabled: true,
    }],
    enabled_capabilities,
    mail_accounts: vec![],
    mail_data_dir: String::new(),
  }
}

fn vision_config_on_port(port: u16, enabled_capabilities: Vec<String>) -> ServerConfig {
  ServerConfig {
    host: "127.0.0.1".into(),
    port,
    bearer_token: TEST_TOKEN.into(),
    app_version: APP_VERSION.into(),
    enabled_providers: vec![ProviderConfig {
      name: "vision".into(),
      enabled: true,
    }],
    enabled_capabilities,
    mail_accounts: vec![],
    mail_data_dir: String::new(),
  }
}

fn mcp_post(body: &str, port: u16, mock: &MockProviderBridge) -> (u16, String) {
  let handle = create_server(
    config_on_port(port, vec!["eventkit.reminders.read".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let result = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");
  result
}

#[test]
fn mcp_initialize_returns_protocol_version() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = format!(
    r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"{PROTOCOL_VERSION}","capabilities":{{}},"clientInfo":{{"name":"t","version":"0"}}}}}}"#
  );
  let (status, resp) = mcp_post(&body, port, &mock);
  assert_eq!(status, 200);
  assert!(resp.contains(&format!(r#""protocolVersion":"{PROTOCOL_VERSION}""#)));
}

#[test]
fn mcp_initialize_reports_app_version() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = format!(
    r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"{PROTOCOL_VERSION}","capabilities":{{}},"clientInfo":{{"name":"t","version":"0"}}}}}}"#
  );
  let (status, resp) = mcp_post(&body, port, &mock);
  assert_eq!(status, 200);
  let envelope: Value = serde_json::from_str(&resp).expect("json");
  assert_eq!(envelope["result"]["serverInfo"]["version"], APP_VERSION);
  assert_eq!(envelope["result"]["serverInfo"]["title"], "ABridge");
  assert_eq!(
    envelope["result"]["serverInfo"]["description"],
    "Turned on in ABridge: Reminders."
  );
}

#[test]
fn mcp_initialize_returns_instructions() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = format!(
    r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"{PROTOCOL_VERSION}","capabilities":{{}},"clientInfo":{{"name":"t","version":"0"}}}}}}"#
  );
  let (status, resp) = mcp_post(&body, port, &mock);
  assert_eq!(status, 200);
  let envelope: Value = serde_json::from_str(&resp).expect("json");
  let instructions = envelope["result"]["instructions"].as_str().expect("instructions");
  assert!(instructions.contains(SKILL_GUIDE), "{instructions}");
  assert!(instructions.contains("once per conversation"), "{instructions}");
  // Only the Reminders read capability is on.
  assert!(
    instructions.contains("eventkit_reminders_list_reminders"),
    "{instructions}"
  );
  for absent in [
    "abridge_search_items",
    "contacts_search_contacts",
    "notes_",
    "mapkit_",
    "vision_",
    "mail_",
    "messages_",
  ] {
    assert!(!instructions.contains(absent), "{absent} in {instructions}");
  }
  assert!(instructions.contains("Absent keys mean null, false, or empty"));
  assert!(instructions.contains("0 is kept"));
  assert!(instructions.contains("not the caller's"));
}

#[test]
fn mcp_initialize_returns_server_protocol_not_client_echo() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2099-01-01","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}"#;
  let (status, resp) = mcp_post(body, port, &mock);
  assert_eq!(status, 200);
  assert!(resp.contains(&format!(r#""protocolVersion":"{PROTOCOL_VERSION}""#)));
  assert!(!resp.contains(r#""protocolVersion":"2099-01-01""#));
}

fn assert_only_skill_guide(resp: &str) {
  let envelope: Value = serde_json::from_str(resp).expect("json");
  let tools = envelope["result"]["tools"].as_array().expect("tools");
  assert_eq!(tools.len(), 1, "{tools:?}");
  assert_eq!(tools[0]["name"], SKILL_GUIDE);
}

fn call_skill_guide(port: u16, arguments: Option<Value>) -> (bool, Value) {
  let mut params = json!({ "name": SKILL_GUIDE });
  if let Some(arguments) = arguments {
    params["arguments"] = arguments;
  }
  let body = json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": params });
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, &body.to_string(), TEST_TOKEN);
  assert_eq!(status, 200);
  let envelope: Value = serde_json::from_str(&resp).expect("json");
  let result = &envelope["result"];
  let content = &result["content"][0];
  assert_eq!(content["type"], "text", "{resp}");
  let payload = serde_json::from_str(content["text"].as_str().expect("text")).expect("JSON payload");
  (result["isError"].as_bool().expect("isError"), payload)
}

#[test]
fn skill_guide_scopes_topics_to_listed_tools() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let config = config_on_port(
    port,
    vec!["eventkit.reminders.read".into(), "eventkit.events.read".into()],
  );
  let handle = create_server(config, Box::new(mock.clone_for_server())).expect("create_server");
  start_server(handle.clone()).expect("start");
  let (overview_error, overview) = call_skill_guide(port, None);
  let (topic_error, topic) = call_skill_guide(port, Some(json!({ "topic": "reminders" })));
  stop_server(handle).expect("stop");

  assert_eq!(*mock.call_count.lock().expect("lock"), 0);
  assert!(!overview_error, "{overview}");
  let overview = overview["guide"].as_str().expect("overview");
  assert!(overview.starts_with('#'), "{overview}");
  assert!(overview.contains("reminders"), "{overview}");
  assert!(overview.contains("events"), "{overview}");
  assert!(!overview.contains("vision"), "{overview}");
  assert!(!topic_error, "{topic}");
  let guide = topic["guide"].as_str().expect("topic guide");
  assert!(guide.starts_with('#'), "{guide}");
  assert!(guide.contains("eventkit_reminders_list_reminders"), "{guide}");
  assert!(!guide.contains("eventkit_reminders_create_reminder"), "{guide}");
  assert!(!guide.contains("eventkit_events_"), "{guide}");
}

#[test]
fn skill_guide_rejects_unavailable_topics_and_bad_arguments() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let config = config_on_port(port, vec!["eventkit.reminders.read".into()]);
  let handle = create_server(config, Box::new(mock.clone_for_server())).expect("create_server");
  start_server(handle.clone()).expect("start");
  let invalid_arguments = |arguments| {
    let (is_error, payload) = call_skill_guide(port, Some(arguments));
    assert!(is_error, "{payload}");
    assert_eq!(payload["code"], "invalid_arguments", "{payload}");
    payload
  };
  for topic in ["events", "unknown"] {
    let payload = invalid_arguments(json!({ "topic": topic }));
    let message = payload["message"].as_str().expect("error message");
    assert!(message.contains("reminders"), "{message}");
    assert!(!message.contains("events"), "{message}");
    assert!(!message.contains("vision"), "{message}");
  }
  invalid_arguments(json!({ "topic": 1 }));
  invalid_arguments(json!({ "topic": "reminders", "extra": true }));
  invalid_arguments(json!([]));
  stop_server(handle).expect("stop");
  assert_eq!(*mock.call_count.lock().expect("lock"), 0);
}

#[test]
fn mcp_tools_list_filtered_by_capability() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#;

  let handle_with_read = create_server(
    config_on_port(port, vec!["eventkit.reminders.read".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle_with_read.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle_with_read).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("eventkit_reminders_list_lists"));
  assert!(resp.contains("eventkit_reminders_list_reminders"));
  let envelope: Value = serde_json::from_str(&resp).expect("json");
  let guide = envelope["result"]["tools"]
    .as_array()
    .expect("tools")
    .iter()
    .find(|tool| tool["name"] == SKILL_GUIDE)
    .expect("guide");
  let description = guide["description"].as_str().expect("description");
  assert!(description.to_ascii_lowercase().contains("first"), "{description}");

  let port_empty = allocate_test_port();
  let handle_empty =
    create_server(config_on_port(port_empty, vec![]), Box::new(mock.clone_for_server())).expect("create_server");
  start_server(handle_empty.clone()).expect("start");
  let (status_empty, resp_empty) = http_post_json("/mcp", "127.0.0.1", port_empty, body, TEST_TOKEN);
  let (is_error, payload) = call_skill_guide(port_empty, Some(json!({})));
  stop_server(handle_empty).expect("stop");

  assert_eq!(status_empty, 200);
  assert_only_skill_guide(&resp_empty);
  assert!(!is_error, "{payload}");
  let guide = payload["guide"].as_str().expect("overview");
  assert!(guide.starts_with('#'), "{guide}");
  assert!(!guide.contains("reminders"), "{guide}");
  assert_eq!(*mock.call_count.lock().expect("lock"), 0);
}

#[test]
fn mcp_tools_list_excludes_disabled_provider() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    ServerConfig {
      host: "127.0.0.1".into(),
      port,
      bearer_token: TEST_TOKEN.into(),
      app_version: APP_VERSION.into(),
      enabled_providers: vec![ProviderConfig {
        name: "eventkit".into(),
        enabled: false,
      }],
      enabled_capabilities: vec!["eventkit.reminders.read".into()],
      mail_accounts: vec![],
      mail_data_dir: String::new(),
    },
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert_only_skill_guide(&resp);
}

#[test]
fn mcp_tools_list_includes_list_calendars_when_calendars_read_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.calendars.read".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("eventkit_calendars_list_calendars"));
  assert!(!resp.contains("eventkit_reminders_list_lists"));
}

#[test]
fn mcp_tools_list_includes_create_calendar_when_calendars_create_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.calendars.create".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("eventkit_calendars_create_calendar"));
  assert!(!resp.contains("eventkit_calendars_list_calendars"));
}

#[test]
fn mcp_tools_list_includes_update_calendar_when_calendars_edit_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.calendars.edit".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("eventkit_calendars_update_calendar"));
  assert!(!resp.contains("eventkit_calendars_create_calendar"));
}

#[test]
fn mcp_tools_list_includes_search_events_when_events_search_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.events.search".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("eventkit_events_search_events"));
  assert!(resp.contains("abridge_search_items"));
  assert!(!resp.contains("eventkit_events_list_events"));
}

#[test]
fn tools_call_dispatches_search_events() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":16,"method":"tools/call","params":{"name":"eventkit_events_search_events","arguments":{"query":"standup"}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.events.search".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "search_events");
  assert!(recorded.payload_json.contains("standup"));
}

#[test]
fn search_items_keeps_a_provider_failure_instead_of_failing_the_call() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":21,"method":"tools/call","params":{"name":"abridge_search_items","arguments":{"query":"standup","stores":["events"]}}}"#;
  let handle = create_server(
    config_on_port(port, vec!["eventkit.events.search".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#), "{resp}");
  assert!(resp.contains("store_errors"), "{resp}");
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.operation, "search_events");
}

#[test]
fn mcp_tools_list_includes_list_events_when_events_read_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.events.read".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("eventkit_events_list_events"));
  assert!(resp.contains("eventkit_events_get_event"));
  assert!(!resp.contains("eventkit_calendars_list_calendars"));
}

#[test]
fn tools_call_dispatches_list_events() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":15,"method":"tools/call","params":{"name":"eventkit_events_list_events","arguments":{"start_date":"2023-11-14T22:13:20Z","end_date":"2023-11-15T22:13:20Z"}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.events.read".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "list_events");
  assert!(recorded.payload_json.contains("start_date"));
}

#[test]
fn tools_call_dispatches_get_event() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":17,"method":"tools/call","params":{"name":"eventkit_events_get_event","arguments":{"event_identifier":"evt-42"}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.events.read".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "get_event");
  assert!(recorded.payload_json.contains("evt-42"));
}

#[test]
fn mcp_tools_list_includes_create_event_when_events_create_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.events.create".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("eventkit_events_create_event"));
  assert!(!resp.contains("eventkit_events_get_event"));
}

#[test]
fn tools_call_dispatches_create_event() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":18,"method":"tools/call","params":{"name":"eventkit_events_create_event","arguments":{"calendar_identifier":"cal-work","title":"Standup","start_date":"2023-11-14T22:13:20Z","end_date":"2023-11-14T22:43:20Z"}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.events.create".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "create_event");
  assert!(recorded.payload_json.contains("cal-work"));
  assert!(recorded.payload_json.contains("Standup"));
}

#[test]
fn mcp_tools_list_includes_update_event_when_events_edit_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.events.edit".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("eventkit_events_update_event"));
  assert!(resp.contains("eventkit_events_move_event"));
  assert!(!resp.contains("eventkit_events_create_event"));
}

#[test]
fn tools_call_dispatches_update_event() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":19,"method":"tools/call","params":{"name":"eventkit_events_update_event","arguments":{"event_identifier":"evt-42","title":"Updated title","notes":"2%"}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.events.edit".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "update_event");
  assert!(recorded.payload_json.contains("evt-42"));
  assert!(recorded.payload_json.contains("Updated title"));
}

#[test]
fn tools_call_dispatches_move_event() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":21,"method":"tools/call","params":{"name":"eventkit_events_move_event","arguments":{"event_identifier":"evt-42","calendar_identifier":"cal-2"}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.events.edit".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "move_event");
  assert!(recorded.payload_json.contains("evt-42"));
  assert!(recorded.payload_json.contains("cal-2"));
}

#[test]
fn mcp_tools_list_includes_delete_event_when_events_delete_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.events.delete".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("eventkit_events_delete_event"));
  assert!(!resp.contains("eventkit_events_update_event"));
}

#[test]
fn tools_call_dispatches_delete_event() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":20,"method":"tools/call","params":{"name":"eventkit_events_delete_event","arguments":{"event_identifier":"evt-42"}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.events.delete".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "delete_event");
  assert!(recorded.payload_json.contains("evt-42"));
}

#[test]
fn mcp_tools_list_includes_delete_calendar_when_calendars_delete_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.calendars.delete".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("eventkit_calendars_delete_calendar"));
  assert!(!resp.contains("eventkit_calendars_update_calendar"));
}

#[test]
fn tools_call_dispatches_delete_calendar() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":14,"method":"tools/call","params":{"name":"eventkit_calendars_delete_calendar","arguments":{"calendar_identifier":"cal-work"}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.calendars.delete".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "delete_calendar");
  assert!(recorded.payload_json.contains("cal-work"));
}

#[test]
fn tools_call_dispatches_update_calendar() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"eventkit_calendars_update_calendar","arguments":{"calendar_identifier":"cal-work","title":"Updated"}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.calendars.edit".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "update_calendar");
  assert!(recorded.payload_json.contains("cal-work"));
  assert!(recorded.payload_json.contains("Updated"));
}

#[test]
fn tools_call_dispatches_create_calendar() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"eventkit_calendars_create_calendar","arguments":{"title":"Work"}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.calendars.create".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "create_calendar");
  assert!(recorded.payload_json.contains("Work"));
}

#[test]
fn tools_call_dispatches_list_calendars() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"eventkit_calendars_list_calendars","arguments":{}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.calendars.read".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "list_calendars");
  assert_eq!(recorded.payload_json, "{}");
}

#[test]
fn tools_call_dispatches_to_provider() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"eventkit_reminders_list_lists","arguments":{}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.reminders.read".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "list_lists");
  assert_eq!(recorded.payload_json, "{}");
}

#[test]
fn tools_call_capability_disabled_without_provider_call() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"eventkit_reminders_list_lists","arguments":{}}}"#;

  let handle = create_server(config_on_port(port, vec![]), Box::new(mock.clone_for_server())).expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":true"#));
  assert!(resp.contains("capability_disabled"));
  assert_eq!(*mock.call_count.lock().expect("lock"), 0);
}

#[test]
fn tools_call_dispatches_list_reminders() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"eventkit_reminders_list_reminders","arguments":{"calendar_identifier":"list-1"}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.reminders.read".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "list_reminders");
  assert!(recorded.payload_json.contains("list-1"));
}

#[test]
fn tools_call_dispatches_get_reminder() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"eventkit_reminders_get_reminder","arguments":{"calendar_item_identifier":"rem-42"}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.reminders.read".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "get_reminder");
  assert!(recorded.payload_json.contains("rem-42"));
}

#[test]
fn mcp_tools_list_includes_search_reminders_when_search_capability_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":13,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.reminders.search".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("eventkit_reminders_search_reminders"));
  assert!(!resp.contains("eventkit_reminders_list_reminders"));
}

#[test]
fn tools_call_dispatches_search_reminders() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":14,"method":"tools/call","params":{"name":"eventkit_reminders_search_reminders","arguments":{"completion_status":"incomplete","calendar_identifier":"list-1"}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.reminders.search".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "search_reminders");
  assert!(recorded.payload_json.contains("incomplete"));
  assert!(recorded.payload_json.contains("calendar_identifier"));
  assert!(recorded.payload_json.contains("list-1"));
}

#[test]
fn mcp_tools_list_includes_get_reminder() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":12,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.reminders.read".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("eventkit_reminders_get_reminder"));
}

#[test]
fn mcp_tools_list_includes_create_reminder_when_create_capability_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":15,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.reminders.create".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("eventkit_reminders_create_reminder"));
  assert!(resp.contains("eventkit_reminders_create_list"));
  assert!(!resp.contains("eventkit_reminders_list_reminders"));
}

#[test]
fn tools_call_dispatches_create_reminder() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":16,"method":"tools/call","params":{"name":"eventkit_reminders_create_reminder","arguments":{"calendar_identifier":"list-1","title":"Buy milk","notes":"2%","priority":5}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.reminders.create".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "create_reminder");
  assert!(recorded.payload_json.contains("list-1"));
  assert!(recorded.payload_json.contains("Buy milk"));
  assert!(recorded.payload_json.contains("notes"));
}

#[test]
fn mcp_tools_list_includes_update_reminder_when_edit_capability_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":18,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.reminders.edit".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("eventkit_reminders_update_reminder"));
  assert!(resp.contains("eventkit_reminders_move_reminder"));
  assert!(!resp.contains("eventkit_reminders_create_reminder"));
}

#[test]
fn tools_call_dispatches_move_reminder() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":20,"method":"tools/call","params":{"name":"eventkit_reminders_move_reminder","arguments":{"calendar_item_identifier":"rem-42","calendar_identifier":"list-2"}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.reminders.edit".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "move_reminder");
  assert!(recorded.payload_json.contains("rem-42"));
  assert!(recorded.payload_json.contains("list-2"));
}

#[test]
fn tools_call_dispatches_update_reminder() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":19,"method":"tools/call","params":{"name":"eventkit_reminders_update_reminder","arguments":{"calendar_item_identifier":"rem-42","title":"Updated title","notes":"2%","priority":4}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.reminders.edit".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "update_reminder");
  assert!(recorded.payload_json.contains("rem-42"));
  assert!(recorded.payload_json.contains("Updated title"));
  assert!(recorded.payload_json.contains("notes"));
}

#[test]
fn mcp_tools_list_includes_complete_tools_when_complete_capability_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":21,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.reminders.complete".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("eventkit_reminders_complete_reminder"));
  assert!(resp.contains("eventkit_reminders_uncomplete_reminder"));
  assert!(!resp.contains("eventkit_reminders_update_reminder"));
}

#[test]
fn tools_call_dispatches_complete_reminder() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":22,"method":"tools/call","params":{"name":"eventkit_reminders_complete_reminder","arguments":{"calendar_item_identifier":"rem-42"}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.reminders.complete".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "complete_reminder");
  assert!(recorded.payload_json.contains("rem-42"));
}

#[test]
fn tools_call_dispatches_uncomplete_reminder() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":23,"method":"tools/call","params":{"name":"eventkit_reminders_uncomplete_reminder","arguments":{"calendar_item_identifier":"rem-99"}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.reminders.complete".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "uncomplete_reminder");
  assert!(recorded.payload_json.contains("rem-99"));
}

#[test]
fn mcp_tools_list_includes_set_reminder_alarms_when_alarms_capability_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":24,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.reminders.alarms".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("eventkit_reminders_set_reminder_alarms"));
  assert!(!resp.contains("eventkit_reminders_update_reminder"));
  assert_eq!(
    tool_input_property_items_type(&resp, "eventkit_reminders_set_reminder_alarms", "alarms").as_deref(),
    Some("object")
  );
}

#[test]
fn tools_call_dispatches_set_reminder_alarms() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":25,"method":"tools/call","params":{"name":"eventkit_reminders_set_reminder_alarms","arguments":{"calendar_item_identifier":"rem-42","alarms":[{"relative_offset":-300}]}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.reminders.alarms".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "set_reminder_alarms");
  assert!(recorded.payload_json.contains("rem-42"));
  assert!(recorded.payload_json.contains("relative_offset"));
}

#[test]
fn mcp_tools_list_includes_set_event_alarms_when_events_alarms_capability_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":27,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.events.alarms".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("eventkit_events_set_event_alarms"));
  assert!(!resp.contains("eventkit_events_update_event"));
  assert_eq!(
    tool_input_property_items_type(&resp, "eventkit_events_set_event_alarms", "alarms").as_deref(),
    Some("object")
  );
}

#[test]
fn tools_call_dispatches_set_event_alarms() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":28,"method":"tools/call","params":{"name":"eventkit_events_set_event_alarms","arguments":{"event_identifier":"evt-42","alarms":[{"relative_offset":-300}]}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.events.alarms".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "set_event_alarms");
  assert!(recorded.payload_json.contains("evt-42"));
  assert!(recorded.payload_json.contains("relative_offset"));
}

#[test]
fn mcp_tools_list_includes_set_reminder_recurrence_when_recurrence_capability_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":26,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.reminders.recurrence".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("eventkit_reminders_set_reminder_recurrence"));
  assert!(!resp.contains("eventkit_reminders_update_reminder"));
  assert_eq!(
    tool_input_property_items_type(&resp, "eventkit_reminders_set_reminder_recurrence", "recurrence_rules").as_deref(),
    Some("object")
  );
}

#[test]
fn tools_call_dispatches_set_reminder_recurrence() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":27,"method":"tools/call","params":{"name":"eventkit_reminders_set_reminder_recurrence","arguments":{"calendar_item_identifier":"rem-42","recurrence_rules":[{"frequency":"daily","interval":1}]}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.reminders.recurrence".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "set_reminder_recurrence");
  assert!(recorded.payload_json.contains("rem-42"));
  assert!(recorded.payload_json.contains("recurrence_rules"));
}

#[test]
fn mcp_tools_list_includes_set_event_recurrence_when_events_recurrence_capability_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":29,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.events.recurrence".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("eventkit_events_set_event_recurrence"));
  assert!(!resp.contains("eventkit_events_update_event"));
  assert_eq!(
    tool_input_property_items_type(&resp, "eventkit_events_set_event_recurrence", "recurrence_rules").as_deref(),
    Some("object")
  );
}

#[test]
fn tools_call_dispatches_set_event_recurrence() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":30,"method":"tools/call","params":{"name":"eventkit_events_set_event_recurrence","arguments":{"event_identifier":"evt-42","recurrence_rules":[{"frequency":"daily","interval":1}]}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.events.recurrence".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "set_event_recurrence");
  assert!(recorded.payload_json.contains("evt-42"));
  assert!(recorded.payload_json.contains("recurrence_rules"));
}

#[test]
fn mcp_tools_list_includes_invitation_tools_when_events_invitations_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":31,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.events.invitations".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("eventkit_events_accept_invitation"));
  assert!(resp.contains("eventkit_events_decline_invitation"));
  assert!(resp.contains("eventkit_events_tentative_invitation"));
  assert!(!resp.contains("eventkit_events_delete_event"));
}

#[test]
fn tools_call_dispatches_accept_invitation() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":32,"method":"tools/call","params":{"name":"eventkit_events_accept_invitation","arguments":{"event_identifier":"evt-42"}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.events.invitations".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "accept_invitation");
  assert!(recorded.payload_json.contains("evt-42"));
}

#[test]
fn tools_call_dispatches_decline_invitation() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":33,"method":"tools/call","params":{"name":"eventkit_events_decline_invitation","arguments":{"event_identifier":"evt-42"}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.events.invitations".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "decline_invitation");
  assert!(recorded.payload_json.contains("evt-42"));
}

#[test]
fn tools_call_dispatches_tentative_invitation() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":34,"method":"tools/call","params":{"name":"eventkit_events_tentative_invitation","arguments":{"event_identifier":"evt-42"}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.events.invitations".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "tentative_invitation");
  assert!(recorded.payload_json.contains("evt-42"));
}

#[test]
fn mcp_tools_list_includes_delete_reminder_when_delete_capability_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":28,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.reminders.delete".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("eventkit_reminders_delete_reminder"));
  assert!(resp.contains("eventkit_reminders_delete_list"));
  assert!(!resp.contains("eventkit_reminders_update_reminder"));
}

#[test]
fn tools_call_dispatches_delete_reminder() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":29,"method":"tools/call","params":{"name":"eventkit_reminders_delete_reminder","arguments":{"calendar_item_identifier":"rem-42"}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.reminders.delete".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "delete_reminder");
  assert!(recorded.payload_json.contains("rem-42"));
}

#[test]
fn tools_call_dispatches_delete_list() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":30,"method":"tools/call","params":{"name":"eventkit_reminders_delete_list","arguments":{"calendar_identifier":"list-42"}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.reminders.delete".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "delete_list");
  assert!(recorded.payload_json.contains("list-42"));
}

#[test]
fn tools_call_dispatches_create_list() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":17,"method":"tools/call","params":{"name":"eventkit_reminders_create_list","arguments":{"title":"Shopping","source_identifier":"src-local"}}}"#;

  let handle = create_server(
    config_on_port(port, vec!["eventkit.reminders.create".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "create_list");
  assert!(recorded.payload_json.contains("Shopping"));
  assert!(recorded.payload_json.contains("source_identifier"));
}

#[test]
fn mcp_tools_list_includes_list_contacts_when_contacts_read_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    contacts_config_on_port(port, vec!["contacts.read".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("contacts_list_contacts"));
  assert!(resp.contains("contacts_list_groups"));
  assert!(resp.contains("contacts_get_contact"));
  assert!(!resp.contains("eventkit_reminders_list_reminders"));
}

#[test]
fn tools_call_dispatches_list_groups() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"contacts_list_groups","arguments":{"container_identifier":"container-1"}}}"#;

  let handle = create_server(
    contacts_config_on_port(port, vec!["contacts.read".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "contacts");
  assert_eq!(recorded.operation, "list_groups");
  assert!(recorded.payload_json.contains("container-1"));
}

#[test]
fn tools_call_dispatches_update_group() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":14,"method":"tools/call","params":{"name":"contacts_update_group","arguments":{"group_identifier":"group-1","name":"Friends"}}}"#;

  let handle = create_server(
    contacts_config_on_port(port, vec!["contacts.edit".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "contacts");
  assert_eq!(recorded.operation, "update_group");
  assert!(recorded.payload_json.contains("group-1"));
  assert!(recorded.payload_json.contains("Friends"));
}

#[test]
fn tools_call_dispatches_create_group() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"contacts_create_group","arguments":{"container_identifier":"container-1","name":"Family"}}}"#;

  let handle = create_server(
    contacts_config_on_port(port, vec!["contacts.create".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "contacts");
  assert_eq!(recorded.operation, "create_group");
  assert!(recorded.payload_json.contains("container-1"));
  assert!(recorded.payload_json.contains("Family"));
}

#[test]
fn tools_call_dispatches_get_contact() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"contacts_get_contact","arguments":{"contact_identifier":"contact-42"}}}"#;

  let handle = create_server(
    contacts_config_on_port(port, vec!["contacts.read".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "contacts");
  assert_eq!(recorded.operation, "get_contact");
  assert!(recorded.payload_json.contains("contact-42"));
}

#[test]
fn tools_call_dispatches_list_contacts() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"contacts_list_contacts","arguments":{"container_identifier":"container-1"}}}"#;

  let handle = create_server(
    contacts_config_on_port(port, vec!["contacts.read".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "contacts");
  assert_eq!(recorded.operation, "list_contacts");
  assert!(recorded.payload_json.contains("container-1"));
}

#[test]
fn mcp_tools_list_includes_search_contacts_when_contacts_search_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":3,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    contacts_config_on_port(port, vec!["contacts.search".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("contacts_search_contacts"));
  assert!(!resp.contains("contacts_list_contacts"));
  assert!(!resp.contains("contacts_get_contact"));
}

#[test]
fn mcp_tools_list_includes_delete_contact_when_contacts_delete_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":4,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    contacts_config_on_port(port, vec!["contacts.delete".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("contacts_delete_contact"));
  assert!(resp.contains("contacts_delete_group"));
  assert!(!resp.contains("contacts_list_contacts"));
  assert!(!resp.contains("contacts_get_contact"));
  assert!(!resp.contains("contacts_update_contact"));
  assert!(!resp.contains("contacts_link_contacts"));
  assert!(!resp.contains("contacts_unlink_contacts"));
}

#[test]
fn mcp_tools_list_includes_edit_contacts_when_contacts_edit_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":14,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    contacts_config_on_port(port, vec!["contacts.edit".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("contacts_update_contact"));
  assert!(resp.contains("contacts_link_contacts"));
  assert!(resp.contains("contacts_unlink_contacts"));
  assert!(!resp.contains("contacts_list_contacts"));
  assert!(!resp.contains("contacts_delete_contact"));
}

#[test]
fn tools_call_dispatches_link_contacts() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":15,"method":"tools/call","params":{"name":"contacts_link_contacts","arguments":{"from_contact_identifier":"contact-from","to_contact_identifier":"contact-to"}}}"#;

  let handle = create_server(
    contacts_config_on_port(port, vec!["contacts.edit".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "contacts");
  assert_eq!(recorded.operation, "link_contacts");
  assert!(recorded.payload_json.contains("contact-from"));
  assert!(recorded.payload_json.contains("contact-to"));
}

#[test]
fn tools_call_dispatches_unlink_contacts() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":16,"method":"tools/call","params":{"name":"contacts_unlink_contacts","arguments":{"contact_identifier":"contact-42"}}}"#;

  let handle = create_server(
    contacts_config_on_port(port, vec!["contacts.edit".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "contacts");
  assert_eq!(recorded.operation, "unlink_contacts");
  assert!(recorded.payload_json.contains("contact-42"));
}

#[test]
fn tools_call_dispatches_delete_contact() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"contacts_delete_contact","arguments":{"contact_identifier":"contact-42"}}}"#;

  let handle = create_server(
    contacts_config_on_port(port, vec!["contacts.delete".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "contacts");
  assert_eq!(recorded.operation, "delete_contact");
  assert!(recorded.payload_json.contains("contact-42"));
}

#[test]
fn tools_call_dispatches_delete_group() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":14,"method":"tools/call","params":{"name":"contacts_delete_group","arguments":{"group_identifier":"group-42"}}}"#;

  let handle = create_server(
    contacts_config_on_port(port, vec!["contacts.delete".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "contacts");
  assert_eq!(recorded.operation, "delete_group");
  assert!(recorded.payload_json.contains("group-42"));
}

#[test]
fn tools_call_dispatches_search_contacts() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"contacts_search_contacts","arguments":{"name":"Jane","email_address":"jane@example.com","container_identifier":"container-1"}}}"#;

  let handle = create_server(
    contacts_config_on_port(port, vec!["contacts.search".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "contacts");
  assert_eq!(recorded.operation, "search_contacts");
  assert!(recorded.payload_json.contains("Jane"));
  assert!(recorded.payload_json.contains("jane@example.com"));
  assert!(recorded.payload_json.contains("container-1"));
}

#[test]
fn mcp_tools_list_includes_search_places_when_mapkit_search_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":3,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    mapkit_config_on_port(port, vec!["mapkit.search".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("mapkit_search_places"));
}

#[test]
fn mcp_tools_list_includes_search_nearby_when_mapkit_search_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":3,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    mapkit_config_on_port(port, vec!["mapkit.search".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("mapkit_search_nearby"));
}

#[test]
fn tools_call_dispatches_search_places() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"mapkit_search_places","arguments":{"query":"coffee"}}}"#;

  let handle = create_server(
    mapkit_config_on_port(port, vec!["mapkit.search".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "mapkit");
  assert_eq!(recorded.operation, "search_places");
  assert!(recorded.payload_json.contains("coffee"));
}

#[test]
fn tools_call_dispatches_search_nearby() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"mapkit_search_nearby","arguments":{"coordinate":{"latitude":37.3346,"longitude":-122.0090},"radius_meters":500}}}"#;

  let handle = create_server(
    mapkit_config_on_port(port, vec!["mapkit.search".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "mapkit");
  assert_eq!(recorded.operation, "search_nearby");
  assert!(recorded.payload_json.contains("37.3346"));
}

#[test]
fn mcp_tools_list_includes_reverse_geocode_when_mapkit_geocode_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":13,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    mapkit_config_on_port(port, vec!["mapkit.geocode".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("mapkit_reverse_geocode"));
}

#[test]
fn tools_call_dispatches_reverse_geocode() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":14,"method":"tools/call","params":{"name":"mapkit_reverse_geocode","arguments":{"coordinate":{"latitude":37.3346,"longitude":-122.0090}}}}"#;

  let handle = create_server(
    mapkit_config_on_port(port, vec!["mapkit.geocode".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "mapkit");
  assert_eq!(recorded.operation, "reverse_geocode");
  assert!(recorded.payload_json.contains("37.3346"));
}

#[test]
fn mcp_tools_list_includes_forward_geocode_when_mapkit_geocode_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":15,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    mapkit_config_on_port(port, vec!["mapkit.geocode".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("mapkit_forward_geocode"));
}

#[test]
fn tools_call_dispatches_forward_geocode() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":16,"method":"tools/call","params":{"name":"mapkit_forward_geocode","arguments":{"address":"1 Apple Park Way, Cupertino, CA"}}}"#;

  let handle = create_server(
    mapkit_config_on_port(port, vec!["mapkit.geocode".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "mapkit");
  assert_eq!(recorded.operation, "forward_geocode");
  assert!(recorded.payload_json.contains("1 Apple Park Way"));
}

#[test]
fn mcp_tools_list_includes_calculate_route_when_mapkit_routing_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":17,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    mapkit_config_on_port(port, vec!["mapkit.routing".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("mapkit_calculate_route"));
}

#[test]
fn tools_call_dispatches_calculate_route() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":18,"method":"tools/call","params":{"name":"mapkit_calculate_route","arguments":{"source":{"coordinate":{"latitude":37.3346,"longitude":-122.0090}},"destination":{"coordinate":{"latitude":37.7749,"longitude":-122.4194}}}}}"#;

  let handle = create_server(
    mapkit_config_on_port(port, vec!["mapkit.routing".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "mapkit");
  assert_eq!(recorded.operation, "calculate_route");
  assert!(recorded.payload_json.contains("37.3346"));
  assert!(recorded.payload_json.contains("37.7749"));
}

#[test]
fn mcp_tools_list_includes_estimate_travel_time_when_mapkit_routing_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":19,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    mapkit_config_on_port(port, vec!["mapkit.routing".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("mapkit_estimate_travel_time"));
}

#[test]
fn tools_call_dispatches_estimate_travel_time() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":20,"method":"tools/call","params":{"name":"mapkit_estimate_travel_time","arguments":{"source":{"coordinate":{"latitude":37.3346,"longitude":-122.0090}},"destination":{"coordinate":{"latitude":37.7749,"longitude":-122.4194}}}}}"#;

  let handle = create_server(
    mapkit_config_on_port(port, vec!["mapkit.routing".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "mapkit");
  assert_eq!(recorded.operation, "estimate_travel_time");
  assert!(recorded.payload_json.contains("37.3346"));
  assert!(recorded.payload_json.contains("37.7749"));
}

#[test]
fn mcp_tools_list_includes_get_current_location_when_corelocation_read_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":21,"method":"tools/list","params":{}}"#;
  let handle = create_server(
    corelocation_config_on_port(port, vec!["corelocation.read".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");
  assert_eq!(status, 200);
  assert!(resp.contains("corelocation_get_current_location"));
}

#[test]
fn tools_call_dispatches_get_current_location() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":22,"method":"tools/call","params":{"name":"corelocation_get_current_location","arguments":{}}}"#;
  let handle = create_server(
    corelocation_config_on_port(port, vec!["corelocation.read".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");
  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "corelocation");
  assert_eq!(recorded.operation, "get_current_location");
  assert_eq!(recorded.payload_json, "{}");
}

#[test]
fn mcp_tools_list_includes_get_place_when_mapkit_read_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":21,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    mapkit_config_on_port(port, vec!["mapkit.read".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("mapkit_get_place"));
}

#[test]
fn tools_call_dispatches_get_place() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":22,"method":"tools/call","params":{"name":"mapkit_get_place","arguments":{"identifier":"I1234567890"}}}"#;

  let handle = create_server(
    mapkit_config_on_port(port, vec!["mapkit.read".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "mapkit");
  assert_eq!(recorded.operation, "get_place");
  assert!(recorded.payload_json.contains("I1234567890"));
}

#[test]
fn mcp_tools_list_includes_open_navigation_when_mapkit_navigation_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":21,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    mapkit_config_on_port(port, vec!["mapkit.navigation".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("mapkit_open_navigation"));
}

#[test]
fn tools_call_dispatches_open_navigation() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":22,"method":"tools/call","params":{"name":"mapkit_open_navigation","arguments":{"source":{"coordinate":{"latitude":37.3346,"longitude":-122.0090}},"destination":{"coordinate":{"latitude":37.7749,"longitude":-122.4194}}}}}"#;

  let handle = create_server(
    mapkit_config_on_port(port, vec!["mapkit.navigation".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "mapkit");
  assert_eq!(recorded.operation, "open_navigation");
  assert_eq!(
    recorded.payload_json,
    r#"{"url":"https://maps.apple.com/directions?source=37.3346,-122.009&destination=37.7749,-122.4194&mode=driving"}"#
  );
  assert!(resp.contains("maps_url"));
}

#[test]
fn mcp_tools_list_includes_recognize_text_when_vision_text_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":3,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    vision_config_on_port(port, vec!["vision.text".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("vision_recognize_text"));
}

#[test]
fn tools_call_dispatches_recognize_text() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"vision_recognize_text","arguments":{"image_data":"aGVsbG8="}}}"#;

  let handle = create_server(
    vision_config_on_port(port, vec!["vision.text".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "vision");
  assert_eq!(recorded.operation, "recognize_text");
  assert!(recorded.payload_json.contains("image_data"));
}

#[test]
fn mcp_tools_list_includes_recognize_documents_when_vision_document_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":3,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    vision_config_on_port(port, vec!["vision.document".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("vision_recognize_documents"));
}

#[test]
fn tools_call_dispatches_recognize_documents() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"vision_recognize_documents","arguments":{"image_data":"aGVsbG8="}}}"#;

  let handle = create_server(
    vision_config_on_port(port, vec!["vision.document".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "vision");
  assert_eq!(recorded.operation, "recognize_documents");
  assert!(recorded.payload_json.contains("image_data"));
}

#[test]
fn mcp_tools_list_includes_detect_barcodes_when_vision_barcodes_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":3,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    vision_config_on_port(port, vec!["vision.barcodes".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("vision_detect_barcodes"));
}

#[test]
fn tools_call_dispatches_detect_barcodes() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"vision_detect_barcodes","arguments":{"image_data":"aGVsbG8="}}}"#;

  let handle = create_server(
    vision_config_on_port(port, vec!["vision.barcodes".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "vision");
  assert_eq!(recorded.operation, "detect_barcodes");
  assert!(recorded.payload_json.contains("image_data"));
}

#[test]
fn mcp_tools_list_includes_detect_face_landmarks_when_vision_faces_enabled() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":3,"method":"tools/list","params":{}}"#;

  let handle = create_server(
    vision_config_on_port(port, vec!["vision.faces".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains("vision_detect_face_landmarks"));
}

#[test]
fn tools_call_dispatches_detect_face_landmarks() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"vision_detect_face_landmarks","arguments":{"image_data":"aGVsbG8="}}}"#;

  let handle = create_server(
    vision_config_on_port(port, vec!["vision.faces".into()]),
    Box::new(mock.clone_for_server()),
  )
  .expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#));
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "vision");
  assert_eq!(recorded.operation, "detect_face_landmarks");
  assert!(recorded.payload_json.contains("image_data"));
}

#[test]
fn tools_call_unknown_tool() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"nope","arguments":{}}}"#;

  let (status, resp) = mcp_post(body, port, &mock);

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":true"#));
  assert!(resp.contains("unknown_tool"));
  assert_eq!(*mock.call_count.lock().expect("lock"), 0);
}
