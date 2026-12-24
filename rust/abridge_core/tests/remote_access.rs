mod support;

use abridge_core::{BotAccess, CoreError, RemoteHost, RemotePeer, ServerConfig, ServerHandle, create_server};
use std::sync::Arc;
use support::{mock_provider::MockProviderBridge, port::allocate_test_port};

fn server() -> Arc<ServerHandle> {
  let config = ServerConfig {
    host: "127.0.0.1".into(),
    port: allocate_test_port(),
    bots: ["red", "blue"]
      .into_iter()
      .map(|name| BotAccess {
        bot_id: name.into(),
        bearer_token: format!("local-{name}"),
        tool_names: vec![],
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
    enabled_providers: vec![],
    enabled_capabilities: vec![],
    mail_accounts: vec![],
    mail_data_dir: String::new(),
  };
  create_server(config, Box::new(MockProviderBridge::new())).unwrap()
}

fn grant(bot: &str) -> RemotePeer {
  RemotePeer {
    peer_key: "ab".repeat(32),
    bot_id: bot.into(),
  }
}

#[test]
fn local_launch_never_opens_pairing() {
  let server = server();
  assert!(matches!(
    server.enable_remote(None, vec![]),
    Err(CoreError::StateUnavailable)
  ));
  server.start().unwrap();
  assert!(server.remote_status(None).is_none());
  assert!(matches!(
    server.begin_remote_pairing(),
    Err(CoreError::StateUnavailable)
  ));
  server.stop().unwrap();
  assert!(server.remote_status(None).is_none());
}

#[test]
fn invalid_snapshot_does_not_authorize_or_stop_local_mcp() {
  let server = server();
  server.start().unwrap();
  let host = RemoteHost {
    secret: vec![5; 64].into(),
    region_id: 1,
  };
  let mut zero = grant("red");
  zero.peer_key = "00".repeat(32);
  for (host, peers) in [
    (None, vec![grant("red")]),
    (Some(host.clone()), vec![grant("unknown")]),
    (
      Some(RemoteHost {
        secret: vec![3; 63].into(),
        region_id: 1,
      }),
      vec![grant("red")],
    ),
    (
      Some(RemoteHost {
        secret: vec![5; 64].into(),
        region_id: 0,
      }),
      vec![grant("red")],
    ),
    (Some(host.clone()), vec![zero]),
    (Some(host), vec![grant("red"), grant("blue")]),
  ] {
    assert!(matches!(
      server.enable_remote(host, peers),
      Err(CoreError::InvalidConfig { .. })
    ));
    assert!(server.remote_status(None).is_none());
    assert!(server.status().running);
  }
  server.stop().unwrap();
}
