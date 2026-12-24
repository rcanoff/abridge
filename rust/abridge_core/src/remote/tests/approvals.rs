use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::*;
use crate::{ActionApproval, BotApprovals};
use tokio::sync::mpsc;
use tokio::time::timeout;

const DELETE: &str = "contacts_delete_contact";

struct Owner {
  prompts: mpsc::UnboundedSender<Arc<ActionApproval>>,
  mutations: AtomicUsize,
}

impl ProviderBridge for Owner {
  fn call_provider(&self, _: ProviderRequest) -> ProviderResponse {
    panic!("a paired request must use its own approval")
  }
}

impl crate::ApprovalBridge for Owner {
  fn request_approval(&self, _: Arc<ActionApproval>, _: String) {
    panic!("expected a scoped Apple request")
  }

  fn call_with_approval(&self, request: ProviderRequest, ticket: Arc<ActionApproval>) -> ProviderResponse {
    assert_eq!(request.operation, "delete_contact");
    if ticket.is_pending() {
      self.prompts.send(ticket.clone()).unwrap();
    }
    if !ticket.wait_for_decision() || !ticket.begin_execution() {
      return ticket.failure();
    }
    self.mutations.fetch_add(1, Ordering::SeqCst);
    ProviderResponse {
      ok: true,
      payload_json: "{}".into(),
      error_json: None,
    }
  }
}

fn paired(owner: Arc<Owner>) -> Arc<McpState> {
  let mut config = test_config();
  config.enabled_capabilities.push("contacts.delete".into());
  let bot = &mut config.bots[0];
  bot.tool_names = vec![DELETE.into()];
  bot.approvals = Some(BotApprovals {
    tool_names: bot.tool_names.clone(),
    ..Default::default()
  });
  let state = Arc::new(McpState::new(
    &config.bots[0],
    &config,
    owner.clone(),
    Some(owner),
    Arc::new(UsageAuditStore::new()),
    None,
  ));
  state.approvals.activate();
  let key = PeerKey::from_bytes([7; 32]).unwrap();
  let grants = map_grants(
    vec![RemotePeer {
      peer_key: abridge_remote::peer_id(key),
      bot_id: "red".into(),
    }],
    [&state].into_iter(),
  )
  .unwrap();
  grants[&key].clone()
}

fn request(id: i64) -> String {
  json!({"jsonrpc":"2.0","method":"tools/call","id":id,"params":{"name":DELETE,"arguments":{"contact_identifier":"private-target"}}}).to_string()
}

#[tokio::test]
async fn paired_streams_keep_decisions_local_and_cancel_without_replaying() {
  let (tx, mut prompts) = mpsc::unbounded_channel();
  let owner = Arc::new(Owner {
    prompts: tx,
    mutations: AtomicUsize::new(0),
  });
  let state = paired(owner.clone());
  for mode in ["approve", "deny", "cancel", "fin", "disconnect"] {
    let (client, server) = duplex(16_384);
    let mut client = BufReader::new(client);
    let serving = tokio::spawn(transport::serve(server, state.clone()));
    write_line(client.get_mut(), request(7).as_bytes()).await.unwrap();
    let ticket = timeout(Duration::from_secs(5), prompts.recv()).await.unwrap().unwrap();
    assert_eq!(ticket.bot_id(), "red");
    assert_eq!(owner.mutations.load(Ordering::SeqCst), usize::from(mode != "approve"));
    let expected = match mode {
      "approve" => {
        ticket.decide(true);
        None
      }
      "deny" => {
        ticket.decide(false);
        Some("approval_denied")
      }
      "cancel" => {
        write_line(client.get_mut(), request(8).as_bytes()).await.unwrap();
        for id in [8, 7] {
          let cancel = json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":id}});
          write_line(client.get_mut(), cancel.to_string().as_bytes())
            .await
            .unwrap();
        }
        Some("approval_cancelled")
      }
      "fin" => {
        client.shutdown().await.unwrap();
        Some("approval_cancelled")
      }
      _ => {
        drop(client);
        let error = timeout(Duration::from_secs(5), serving).await.unwrap().unwrap();
        assert!(error.is_err());
        ticket.decide(true);
        assert!(!ticket.begin_execution());
        continue;
      }
    };
    for id in 7..=if mode == "cancel" { 8 } else { 7 } {
      let mut bytes = Vec::new();
      assert!(
        timeout(Duration::from_secs(5), read_line(&mut client, &mut bytes, MAX_RESPONSE))
          .await
          .unwrap()
          .unwrap()
      );
      let response: Value = serde_json::from_slice(&bytes).unwrap();
      assert_eq!(response["id"], id);
      assert!(!response.to_string().contains("private-target"));
      if let Some(expected) = expected {
        assert!(response.to_string().contains(expected), "{response}");
      } else {
        assert_eq!(response["result"]["isError"], false);
      }
    }
    drop(client);
    serving.await.unwrap().unwrap();
  }
  assert_eq!(owner.mutations.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_full_paired_queue_drains_in_order_and_keeps_the_session_usable() {
  let (tx, mut prompts) = mpsc::unbounded_channel();
  let owner = Arc::new(Owner {
    prompts: tx,
    mutations: AtomicUsize::new(0),
  });
  for large in [false, true] {
    let (client, server) = duplex(16_384);
    let mut client = BufReader::new(client);
    let serving = tokio::spawn(transport::serve(server, paired(owner.clone())));
    timeout(Duration::from_secs(10), async {
      write_line(client.get_mut(), request(1).as_bytes()).await.unwrap();
      let ticket = prompts.recv().await.unwrap();
      let end = if large { 4 } else { 35 };
      for id in 2..=end {
        let mut line = format!(r#"{{"jsonrpc":"2.0","method":"ping","id":{id}}}"#).into_bytes();
        if large {
          line.resize(abridge_remote::MAX_REQUEST, b' ');
        }
        write_line(client.get_mut(), &line).await.unwrap();
      }
      assert!(ticket.is_pending());
      ticket.decide(false);
      let mut bytes = Vec::new();
      for id in 1..=end + 1 {
        if id > end {
          write_line(
            client.get_mut(),
            format!(r#"{{"jsonrpc":"2.0","method":"ping","id":{id}}}"#).as_bytes(),
          )
          .await
          .unwrap();
        }
        assert!(read_line(&mut client, &mut bytes, MAX_RESPONSE).await.unwrap());
        let reply: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(reply["id"], id);
        if id == 1 {
          assert!(reply.to_string().contains("approval_denied"));
        } else {
          assert!(reply["result"].is_object());
        }
      }
    })
    .await
    .unwrap();
    drop(client);
    serving.await.unwrap().unwrap();
  }
  assert_eq!(owner.mutations.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn backpressured_response_still_accepts_cancellation_of_buffered_call() {
  let (tx, mut prompts) = mpsc::unbounded_channel();
  let owner = Arc::new(Owner {
    prompts: tx,
    mutations: AtomicUsize::new(0),
  });
  let (client, server) = duplex(64);
  let mut client = BufReader::new(client);
  let serving = tokio::spawn(transport::serve(server, paired(owner.clone())));
  timeout(Duration::from_secs(5), async {
    write_line(client.get_mut(), br#"{"jsonrpc":"2.0","method":"tools/list","id":1}"#)
      .await
      .unwrap();
    write_line(client.get_mut(), request(2).as_bytes()).await.unwrap();
    write_line(
      client.get_mut(),
      br#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":2}}"#,
    )
    .await
    .unwrap();
    write_line(
      client.get_mut(),
      br#"{"jsonrpc":"2.0","method":"ping","id":3,"params":{"delayed":"after cancellation"}}"#,
    )
    .await
    .unwrap();
    let mut response = Vec::new();
    for id in 1..=3 {
      assert!(read_line(&mut client, &mut response, MAX_RESPONSE).await.unwrap());
      let rpc: Value = serde_json::from_slice(&response).unwrap();
      assert_eq!(rpc["id"], id);
      if id == 2 {
        assert!(rpc.to_string().contains("approval_cancelled"));
      }
    }
    drop(client);
    serving.await.unwrap().unwrap();
  })
  .await
  .unwrap();
  assert!(prompts.try_recv().is_err());
  assert_eq!(owner.mutations.load(Ordering::SeqCst), 0);
}
