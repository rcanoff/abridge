mod support;

use abridge_core::{ProviderConfig, ServerConfig, create_server, start_server, stop_server};
use support::mock_provider::MockProviderBridge;
use support::port::{allocate_test_port, http_post, http_post_json};

const TEST_TOKEN: &str = "integration-test-token";

fn config_on_port(port: u16) -> ServerConfig {
  ServerConfig {
    host: "127.0.0.1".into(),
    port,
    bots: support::bots(TEST_TOKEN),
    app_version: "test".into(),
    enabled_providers: vec![ProviderConfig {
      name: "eventkit".into(),
      enabled: true,
    }],
    enabled_capabilities: vec!["eventkit.reminders.read".into()],
    mail_accounts: vec![],
    mail_data_dir: String::new(),
  }
}

#[test]
fn tools_call_produces_audit_entry() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"eventkit_reminders_list_lists","arguments":{}}}"#;

  let handle = create_server(config_on_port(port), Box::new(mock.clone_for_server())).expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle.clone()).expect("stop");

  assert_eq!(status, 200);
  assert!(resp.contains(r#""isError":false"#), "{resp}");
  assert_eq!(*mock.call_count.lock().expect("lock"), 1);
  let recorded = mock.last_request.lock().expect("lock").clone().expect("request");
  assert_eq!(recorded.provider, "eventkit");
  assert_eq!(recorded.operation, "list_lists");
  assert_eq!(recorded.payload_json, "{}");

  let entries = handle.usage_audit_entries();
  let tool_call = entries
    .iter()
    .find(|entry| entry.event_type == "tool_call")
    .expect("tool_call audit entry");
  assert_eq!(tool_call.tool_name.as_deref(), Some("eventkit_reminders_list_lists"));
  assert!(tool_call.success);
  assert!(tool_call.duration_ms.is_some());
}

#[test]
fn initialize_produces_mcp_initialize_entry() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();
  let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}"#;

  let handle = create_server(config_on_port(port), Box::new(mock.clone_for_server())).expect("create_server");
  start_server(handle.clone()).expect("start");
  let (status, _resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle.clone()).expect("stop");

  assert_eq!(status, 200);

  let entries = handle.usage_audit_entries();
  let initialize = entries
    .iter()
    .find(|entry| entry.event_type == "mcp_initialize")
    .expect("mcp_initialize audit entry");
  assert!(initialize.success);
  assert!(initialize.tool_name.is_none());
  assert!(initialize.duration_ms.is_none());
  let clients = handle.recent_client_handshakes();
  assert_eq!(clients.len(), 1);
  assert_eq!(clients[0].client_id, "unknown");
  assert_eq!(clients[0].count, 1);
  assert_eq!(clients[0].timestamp_utc, initialize.timestamp_utc);
}

#[test]
fn only_successful_authenticated_initialize_updates_presence() {
  let port = allocate_test_port();
  let handle = create_server(config_on_port(port), Box::new(MockProviderBridge::new())).unwrap();
  handle.set_usage_logging_enabled(false);
  handle.start().unwrap();
  let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"omp-coding-agent"}}}"#;
  assert_eq!(http_post("/mcp", "127.0.0.1", port, body, Some("wrong")).0, 401);
  for invalid in [
    r#"{"jsonrpc":"1.0","id":1,"method":"initialize"}"#,
    r#"{"jsonrpc":"2.0","id":{},"method":"initialize"}"#,
    r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":"bad"}"#,
    r#"{"jsonrpc":"2.0","method":"initialize"}"#,
    r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
    r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
  ] {
    http_post_json("/mcp", "127.0.0.1", port, invalid, TEST_TOKEN);
  }
  assert!(handle.recent_client_handshakes().is_empty());

  let (status, response) = http_post(&format!("/mcp/{TEST_TOKEN}"), "127.0.0.1", port, body, None);
  assert_eq!(status, 200);
  assert!(response.contains("serverInfo"));
  let clients = handle.recent_client_handshakes();
  assert_eq!(clients.len(), 1);
  assert_eq!(clients[0].client_id, "omp");
  assert_eq!(clients[0].count, 1);
  assert!(clients[0].timestamp_utc.parse::<jiff::Timestamp>().is_ok());
  assert!(handle.usage_audit_entries().is_empty());
  handle.stop().unwrap();
}

#[test]
fn handshakes_coalesce_by_brand_and_outlive_audit_clearing() {
  let port = allocate_test_port();
  let handle = create_server(config_on_port(port), Box::new(MockProviderBridge::new())).unwrap();
  handle.start().unwrap();
  for client in [
    r#"{"name":"Claude Code"}"#,
    r#"{"name":"codex-mcp-client"}"#,
    r#"{"name":"omp-coding-agent/private-token","version":"private-version"}"#,
    r#"{"name":{"secret":"private-token"}}"#,
    r#"{"name":"  CLAUDE-CODE "}"#,
  ] {
    let body = format!(r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"clientInfo":{client}}}}}"#);
    let (_, response) = http_post_json("/mcp", "127.0.0.1", port, &body, TEST_TOKEN);
    assert!(response.contains("serverInfo"));
  }
  let clients = handle.recent_client_handshakes();
  assert_eq!(
    clients
      .iter()
      .map(|client| (client.client_id.as_str(), client.count))
      .collect::<Vec<_>>(),
    [("codex", 2), ("unknown", 4), ("claudeCode", 5)]
  );
  assert!(!format!("{clients:?} {:?}", handle.usage_audit_entries()).contains("private-"));

  handle.clear_usage_audit_entries();
  assert!(handle.usage_audit_entries().is_empty());
  assert_eq!(handle.recent_client_handshakes(), clients);
  assert!(handle.usage_logging_enabled());
  let body = r#"{"jsonrpc":"2.0","id":2,"method":"initialize","params":{}}"#;
  http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  let clients = handle.recent_client_handshakes();
  let latest = clients.last().unwrap();
  assert_eq!((latest.client_id.as_str(), latest.count), ("unknown", 6));
  assert_eq!(handle.usage_audit_entries().len(), 1);
  handle.stop().unwrap();
}

#[test]
fn lifecycle_events_recorded_on_start_and_stop() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();

  let handle = create_server(config_on_port(port), Box::new(mock.clone_for_server())).expect("create_server");
  start_server(handle.clone()).expect("start");
  stop_server(handle.clone()).expect("stop");

  let entries = handle.usage_audit_entries();
  let event_types: Vec<&str> = entries.iter().map(|entry| entry.event_type.as_str()).collect();

  assert!(event_types.contains(&"port_bind"));
  assert!(event_types.contains(&"server_start"));
  assert!(event_types.contains(&"server_stop"));
}

#[test]
fn disabled_logging_skips_new_records() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();

  let handle = create_server(config_on_port(port), Box::new(mock.clone_for_server())).expect("create_server");
  start_server(handle.clone()).expect("start");
  let count_after_start = handle.usage_audit_entries().len();

  handle.set_usage_logging_enabled(false);
  assert!(!handle.usage_logging_enabled());

  let body = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"eventkit_reminders_list_lists","arguments":{}}}"#;
  let (status, _resp) = http_post_json("/mcp", "127.0.0.1", port, body, TEST_TOKEN);
  stop_server(handle.clone()).expect("stop");

  assert_eq!(status, 200);
  assert_eq!(handle.usage_audit_entries().len(), count_after_start);
}

#[test]
fn record_api_key_rotation_via_uniffi_surface() {
  let port = allocate_test_port();
  let mock = MockProviderBridge::new();

  let handle = create_server(config_on_port(port), Box::new(mock.clone_for_server())).expect("create_server");

  handle.record_api_key_rotation(true);
  handle.record_api_key_rotation(false);

  let entries = handle.usage_audit_entries();
  let rotation = entries
    .iter()
    .find(|entry| entry.event_type == "api_key_rotation")
    .expect("api_key_rotation audit entry");
  assert!(rotation.success);
  assert!(!entries.last().expect("failed rotation").success);
}

#[test]
fn occupied_port_reports_a_failed_bind_without_an_address() {
  let busy = std::net::TcpListener::bind("127.0.0.1:0").expect("reserve port");
  let port = busy.local_addr().unwrap().port();
  let handle = create_server(config_on_port(port), Box::new(MockProviderBridge::new())).expect("create_server");
  assert!(start_server(handle.clone()).is_err());
  let entries = handle.usage_audit_entries();
  let failed = entries
    .iter()
    .find(|entry| entry.event_type == "port_bind")
    .expect("failed bind");
  assert!(!failed.success);
  assert!(failed.tool_name.is_none());
}
