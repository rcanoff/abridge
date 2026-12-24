use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::*;
use crate::{ActionApproval, BotApprovals};
use tokio::sync::mpsc;
use tokio::time::timeout;

const DELETE: &str = "contacts_delete_contact";
/// Runs without asking. `Owner::call_provider` panics if it is ever reached.
const LIST: &str = "contacts_list_groups";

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
  bot.tool_names = vec![DELETE.into(), LIST.into()];
  bot.approvals = Some(BotApprovals {
    tool_names: vec![DELETE.into()],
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
async fn retired_grant_or_failed_listener_cancels_the_waiting_approval() {
  use crate::remote::admission;

  let (tx, mut prompts) = mpsc::unbounded_channel();
  let owner = Arc::new(Owner {
    prompts: tx,
    mutations: AtomicUsize::new(0),
  });
  let key = PeerKey::from_bytes([7; 32]).unwrap();
  for revoked in [true, false] {
    let (live, listener) = admission::channel(Grants::from([(key, paired(owner.clone()))]));
    let mut tasks = tokio::task::JoinSet::new();
    let (client, server) = duplex(16_384);
    let mut client = BufReader::new(client);
    listener.admit(key, server, &mut tasks);
    write_line(client.get_mut(), request(7).as_bytes()).await.unwrap();
    let ticket = timeout(Duration::from_secs(5), prompts.recv()).await.unwrap().unwrap();
    assert!(ticket.is_live());
    if revoked {
      admission::publish(&live, Grants::new());
    } else {
      drop(listener);
    }
    // Synchronous: the serving task has not run since the grant was retired.
    assert!(!ticket.is_live());
    ticket.decide(true);
    assert!(!ticket.begin_execution());
    let stopped = timeout(Duration::from_secs(5), tasks.join_next())
      .await
      .unwrap()
      .unwrap();
    assert!(stopped.unwrap_err().is_cancelled());
  }
  assert_eq!(owner.mutations.load(Ordering::SeqCst), 0);
}

async fn replies(client: &mut BufReader<tokio::io::DuplexStream>) -> Vec<Value> {
  timeout(Duration::from_secs(5), async {
    let mut replies = Vec::new();
    let mut bytes = Vec::new();
    while read_line(client, &mut bytes, MAX_RESPONSE).await.unwrap() {
      replies.push(serde_json::from_slice(&bytes).unwrap());
    }
    replies
  })
  .await
  .unwrap()
}

#[tokio::test]
async fn eof_behind_an_approval_answers_everything_without_new_provider_work() {
  let (tx, mut prompts) = mpsc::unbounded_channel();
  let owner = Arc::new(Owner {
    prompts: tx,
    mutations: AtomicUsize::new(0),
  });
  let (client, server) = duplex(16_384);
  let mut client = BufReader::new(client);
  let serving = tokio::spawn(transport::serve(server, paired(owner.clone())));
  write_line(client.get_mut(), request(1).as_bytes()).await.unwrap();
  let ticket = timeout(Duration::from_secs(5), prompts.recv()).await.unwrap().unwrap();
  let read = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":LIST,"arguments":{}}});
  let mut notification = read.clone();
  notification.as_object_mut().unwrap().remove("id");
  for line in [
    read.to_string(),
    notification.to_string(),
    json!({"jsonrpc":"2.0","id":3,"method":"tools/list"}).to_string(),
    request(4),
    json!({"jsonrpc":"2.0","id":5,"method":"ping"}).to_string(),
  ] {
    write_line(client.get_mut(), line.as_bytes()).await.unwrap();
  }
  client.shutdown().await.unwrap();

  let replies = replies(&mut client).await;
  assert_eq!(
    replies.iter().map(|reply| &reply["id"]).collect::<Vec<_>>(),
    [1, 2, 3, 4, 5]
  );
  for index in [0, 1, 3] {
    assert!(
      replies[index].to_string().contains("approval_cancelled"),
      "{}",
      replies[index]
    );
  }
  assert!(replies[2]["result"]["tools"].is_array());
  assert!(replies[4]["result"].is_object());
  ticket.decide(true);
  assert!(!ticket.begin_execution());
  serving.await.unwrap().unwrap();
  assert!(prompts.try_recv().is_err());
  assert_eq!(owner.mutations.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn retired_session_answers_by_id_instead_of_an_empty_frame() {
  let (tx, _prompts) = mpsc::unbounded_channel();
  let state = paired(Arc::new(Owner {
    prompts: tx,
    mutations: AtomicUsize::new(0),
  }));
  state.approvals.retire();
  let (client, server) = duplex(16_384);
  let mut client = BufReader::new(client);
  let serving = tokio::spawn(transport::serve(server, state));
  for line in [
    request(1),
    json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}).to_string(),
  ] {
    write_line(client.get_mut(), line.as_bytes()).await.unwrap();
  }
  client.shutdown().await.unwrap();
  let replies = replies(&mut client).await;
  assert_eq!(replies.iter().map(|reply| &reply["id"]).collect::<Vec<_>>(), [1, 2]);
  assert!(replies[0].to_string().contains("approval_cancelled"));
  assert_eq!(replies[1]["error"]["code"], -32004);
  serving.await.unwrap().unwrap();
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
async fn full_paired_queue_still_reads_cancel_and_fin_and_rejects_only_excess_calls() {
  let (tx, mut prompts) = mpsc::unbounded_channel();
  let owner = Arc::new(Owner {
    prompts: tx,
    mutations: AtomicUsize::new(0),
  });
  for (large, fin, overflow) in [
    (false, false, false),
    (false, true, false),
    (false, false, true),
    (true, false, true),
    (true, true, true),
  ] {
    let (client, server) = duplex(16_384);
    let mut client = BufReader::new(client);
    let serving = tokio::spawn(transport::serve(server, paired(owner.clone())));
    timeout(Duration::from_secs(10), async {
      write_line(client.get_mut(), request(1).as_bytes()).await.unwrap();
      let ticket = prompts.recv().await.unwrap();
      let end = if large { 3 } else { 33 };
      for id in 2..=end {
        let mut line = format!(r#"{{"jsonrpc":"2.0","method":"ping","id":{id}}}"#).into_bytes();
        if large {
          line.resize(abridge_remote::MAX_REQUEST, b' ');
        }
        write_line(client.get_mut(), &line).await.unwrap();
      }
      let mut bytes = Vec::new();
      if overflow {
        // A raw client can exceed the official connector's own admission cap. No decision
        // has been made yet; busy must not sit behind the prompt, become a second prompt or replay.
        write_line(client.get_mut(), request(88).as_bytes()).await.unwrap();
        assert!(read_line(&mut client, &mut bytes, MAX_RESPONSE).await.unwrap());
        let reply: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(reply["id"], 88);
        assert_eq!(reply["error"]["code"], -32003);
        assert!(!reply.to_string().contains("private-target"));
      }
      assert!(ticket.is_pending());
      if fin {
        client.shutdown().await.unwrap();
      } else {
        write_line(
          client.get_mut(),
          br#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}}"#,
        )
        .await
        .unwrap();
      }
      for id in 1..=if fin { end } else { end + 1 } {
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
          assert!(reply.to_string().contains("approval_cancelled"));
          ticket.decide(true);
          assert!(!ticket.begin_execution());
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
  assert!(prompts.try_recv().is_err());
  assert_eq!(owner.mutations.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn continuously_refilled_busy_replies_never_starve_an_already_accepted_call() {
  let (tx, mut prompts) = mpsc::unbounded_channel();
  let owner = Arc::new(Owner {
    prompts: tx,
    mutations: AtomicUsize::new(0),
  });
  let (client, server) = duplex(16);
  let mut client = BufReader::new(client);
  let serving = tokio::spawn(transport::serve(server, paired(owner.clone())));
  let ping = |id| format!(r#"{{"jsonrpc":"2.0","method":"ping","id":{id}}}"#);
  timeout(Duration::from_secs(5), async {
    // Block a long response so the 32 accepted frames and a backlog of errors coexist.
    write_line(client.get_mut(), br#"{"jsonrpc":"2.0","method":"tools/list","id":1}"#)
      .await
      .unwrap();
    write_line(client.get_mut(), request(2).as_bytes()).await.unwrap();
    for id in 3..=39 {
      write_line(client.get_mut(), ping(id).as_bytes()).await.unwrap();
    }
    let mut bytes = Vec::new();
    assert!(read_line(&mut client, &mut bytes, MAX_RESPONSE).await.unwrap());
    assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap()["id"], 1);
    // The following prompt must arrive even before the first busy reply fits in the socket.
    let ticket = prompts.recv().await.unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for id in 40..=45 {
      write_line(client.get_mut(), ping(id).as_bytes()).await.unwrap();
      assert!(read_line(&mut client, &mut bytes, MAX_RESPONSE).await.unwrap());
      let rpc: Value = serde_json::from_slice(&bytes).unwrap();
      assert_eq!(rpc["error"]["code"], -32003);
      assert!(seen.insert(rpc["id"].as_u64().unwrap()));
    }
    assert!(ticket.is_pending());
    ticket.decide(false);
    while seen.len() < 44 {
      assert!(read_line(&mut client, &mut bytes, MAX_RESPONSE).await.unwrap());
      let rpc: Value = serde_json::from_slice(&bytes).unwrap();
      let id = rpc["id"].as_u64().unwrap();
      assert!(seen.insert(id));
      match id {
        2 => assert!(rpc.to_string().contains("approval_denied")),
        3..=33 => assert!(rpc["result"].is_object()),
        34..=45 => assert!(rpc["result"].is_object() || rpc["error"]["code"] == -32003),
        _ => panic!("unexpected reply"),
      }
    }
    assert_eq!(seen, (2..=45).collect());
    drop(client);
    serving.await.unwrap().unwrap();
  })
  .await
  .unwrap();
  assert_eq!(owner.mutations.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn stalled_capacity_reply_cannot_mask_cancellation_or_corrupt_the_next_response() {
  let (tx, mut prompts) = mpsc::unbounded_channel();
  let owner = Arc::new(Owner {
    prompts: tx,
    mutations: AtomicUsize::new(0),
  });
  let (client, server) = duplex(16);
  let mut client = BufReader::new(client);
  let serving = tokio::spawn(transport::serve(server, paired(owner.clone())));
  timeout(Duration::from_secs(5), async {
    write_line(client.get_mut(), request(1).as_bytes()).await.unwrap();
    let ticket = prompts.recv().await.unwrap();
    for id in 2..=35 {
      let line = format!(r#"{{"jsonrpc":"2.0","method":"ping","id":{id}}}"#);
      write_line(client.get_mut(), line.as_bytes()).await.unwrap();
    }
    write_line(
      client.get_mut(),
      br#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}}"#,
    )
    .await
    .unwrap();
    // This final frame cannot fit in the duplex until the cancellation has been consumed.
    write_line(client.get_mut(), br#"{"jsonrpc":"2.0","method":"ping","id":36}"#)
      .await
      .unwrap();
    assert!(!ticket.is_pending());
    ticket.decide(true);
    let mut seen = std::collections::BTreeSet::new();
    let mut bytes = Vec::new();
    for _ in 1..=36 {
      assert!(read_line(&mut client, &mut bytes, MAX_RESPONSE).await.unwrap());
      let rpc: Value = serde_json::from_slice(&bytes).unwrap();
      let id = rpc["id"].as_u64().unwrap();
      assert!(seen.insert(id));
      match id {
        1 => assert!(rpc.to_string().contains("approval_cancelled")),
        2..=33 => assert!(rpc["result"].is_object()),
        34..=36 => assert_eq!(rpc["error"]["code"], -32003),
        _ => panic!("unexpected reply"),
      }
    }
    drop(client);
    serving.await.unwrap().unwrap();
  })
  .await
  .unwrap();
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
