mod admission;
mod approvals;

use super::*;
use crate::mcp::McpState;
use crate::{
  BotAccess, ProviderBridge, ProviderConfig, ProviderRequest, ProviderResponse, ServerConfig,
  usage_audit::UsageAuditStore,
};
use abridge_remote::{MAX_RESPONSE, read_line, write_line};
use serde_json::{Value, json};
use tailcat_rust::PeerKey;
use tokio::io::{AsyncWriteExt, BufReader, duplex};

struct NoProvider;

impl ProviderBridge for NoProvider {
  fn call_provider(&self, _: ProviderRequest) -> ProviderResponse {
    panic!("a paired bot cannot use a sibling's grants")
  }
}

fn test_config() -> ServerConfig {
  ServerConfig {
    host: "127.0.0.1".into(),
    port: 3020,
    bots: ["red", "blue"]
      .into_iter()
      .map(|name| BotAccess {
        bot_id: name.into(),
        bearer_token: format!("private-{name}"),
        tool_names: if name == "blue" {
          vec!["contacts_list_groups".into()]
        } else {
          vec![]
        },
        reminder_list_ids: None,
        calendar_ids: None,
        mail_account_tools: Default::default(),
        can_send_message_files: false,
        approvals: None,
        chat_ids: None,
        note_folder_ids: None,
        contact_ids: None,
      })
      .collect(),
    app_version: "test".into(),
    enabled_providers: vec![ProviderConfig {
      name: "contacts".into(),
      enabled: true,
    }],
    enabled_capabilities: vec!["contacts.read".into()],
    mail_accounts: vec![],
    mail_data_dir: String::new(),
  }
}

fn sessions(audit: &Arc<UsageAuditStore>) -> Vec<Arc<McpState>> {
  sessions_for(&test_config(), audit)
}

fn sessions_for(config: &ServerConfig, audit: &Arc<UsageAuditStore>) -> Vec<Arc<McpState>> {
  config
    .bots
    .iter()
    .map(|bot| {
      Arc::new(McpState::new(
        bot,
        config,
        Arc::new(NoProvider),
        None,
        audit.clone(),
        None,
      ))
    })
    .collect()
}

#[tokio::test]
async fn only_the_authenticated_peer_selects_the_bot() {
  let audit = Arc::new(UsageAuditStore::new());
  let states = sessions(&audit);
  let key = PeerKey::from_bytes([7; 32]).unwrap();
  let grants = map_grants(
    vec![RemotePeer {
      peer_key: abridge_remote::peer_id(key),
      bot_id: "red".into(),
    }],
    states.iter(),
  )
  .unwrap();
  assert!(!grants.contains_key(&PeerKey::from_bytes([8; 32]).unwrap()));
  let (client, server) = duplex(512);
  let serving = tokio::spawn(transport::serve(server, grants[&key].clone()));
  let mut client = BufReader::new(client);
  let mut line = Vec::new();
  for request in [
    json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"codex"},"bot_id":"blue"}}),
    json!({"method":"notifications/initialized"}),
    json!({"method":"vendor/unknown"}),
    json!({"id":2,"method":"tools/list","params":{"bearer_token":"private-blue"}}),
    json!({"id":3,"method":"tools/call","params":{"name":"contacts_list_groups","arguments":{}}}),
    json!({"id":4,"method":"tools/call","params":{"name":"abridge_get_skill_guide","arguments":{}}}),
  ] {
    let mut request = request;
    request["jsonrpc"] = json!("2.0");
    write_line(client.get_mut(), request.to_string().as_bytes())
      .await
      .unwrap();
    let Some(id) = request["id"].as_i64() else { continue };
    assert!(read_line(&mut client, &mut line, MAX_RESPONSE).await.unwrap());
    let response: Value = serde_json::from_slice(&line).unwrap();
    assert_eq!(response["id"], id);
    assert!(!response.to_string().contains("private-"));
    let result = &response["result"];
    match id {
      1 => assert!(!result.to_string().contains("Contacts")),
      2 => assert_eq!(
        result["tools"]
          .as_array()
          .unwrap()
          .iter()
          .map(|tool| tool["name"].as_str().unwrap())
          .collect::<Vec<_>>(),
        ["abridge_get_skill_guide"]
      ),
      3 => assert_eq!(result["isError"], true),
      4 => assert_eq!(result["isError"], false),
      _ => unreachable!(),
    }
  }
  client.shutdown().await.unwrap();
  serving.await.unwrap().unwrap();
  assert_eq!(audit.recent_client_handshakes()[0].bot_id.as_deref(), Some("red"));
  let entries = audit.entries();
  assert!(entries.iter().all(|e| e.bot_id.as_deref() == Some("red")));
  assert!(
    entries
      .iter()
      .any(|e| !e.success && e.tool_name.as_deref() == Some("contacts_list_groups"))
  );
}

#[tokio::test]
async fn oversized_reply_preserves_the_request_id_and_warns_against_replaying() {
  let request = br#"{"jsonrpc":"2.0","id":"original","method":"tools/call"}"#;
  let reply = |marked| {
    let mut response =
      axum::response::Response::new(axum::body::Body::from("a completed operation returned too much data"));
    if marked {
      response.extensions_mut().insert(crate::mcp::GuideReply);
    }
    response
  };
  for marked in [true, false] {
    let (bytes, guide) = transport::response_bytes(reply(marked), request, MAX_RESPONSE).await;
    assert_eq!(&bytes[..], b"a completed operation returned too much data");
    assert_eq!(guide, marked);
  }
  let (bytes, guide) = transport::response_bytes(reply(true), request, 8).await;
  assert!(!guide);
  let response: Value = serde_json::from_slice(&bytes).unwrap();
  assert_eq!(response["jsonrpc"], "2.0");
  assert_eq!(response["id"], "original");
  assert_eq!(response["error"]["code"], -32001);
  assert!(
    response["error"]["message"]
      .as_str()
      .unwrap()
      .contains("may have completed")
  );
}

#[tokio::test]
async fn oversized_request_is_rejected_before_provider_dispatch() {
  let audit = Arc::new(UsageAuditStore::new());
  let (mut client, server) = duplex(1024);
  let serving = tokio::spawn(transport::serve(server, sessions(&audit).remove(1)));
  let mut input =
    br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"contacts_list_groups"}}"#.to_vec();
  input.resize(abridge_remote::MAX_REQUEST + 1, b' ');
  input.push(b'\n');
  client.write_all(&input).await.unwrap();
  assert!(serving.await.unwrap().is_err());
  assert!(audit.entries().is_empty());
}
