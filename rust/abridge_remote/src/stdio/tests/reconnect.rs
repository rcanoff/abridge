use serde_json::{Value, json};
use tokio::io::DuplexStream;
use tokio::time::Instant;

use super::*;

type Peer = BufReader<DuplexStream>;

fn peers() -> (Peer, DuplexStream) {
  let (peer, stream) = duplex(1024);
  (BufReader::new(peer), stream)
}

async fn receive(peer: &mut Peer) -> Value {
  let mut line = Vec::new();
  assert!(read_line(peer, &mut line, MAX_RESPONSE).await.unwrap());
  serde_json::from_slice(&line).unwrap()
}

async fn send(peer: &mut Peer, message: Value) {
  write_line(peer.get_mut(), message.to_string().as_bytes())
    .await
    .unwrap();
}

fn initialize() -> Value {
  json!({"jsonrpc":"2.0","id":"setup","method":"initialize","params":{"clientInfo":{"name":"test"}}})
}

fn ready() -> Value {
  json!({"jsonrpc":"2.0","method":"notifications/initialized"})
}

async fn handshake(server: &mut Peer) {
  assert_eq!(receive(server).await, initialize());
  let result = json!({"protocolVersion":"2025-11-25","capabilities":{"tools":{}},"instructions":"test"});
  send(server, json!({"jsonrpc":"2.0","id":"setup","result":result})).await;
}

async fn start(agent: &mut Peer, server: &mut Peer) {
  send(agent, initialize()).await;
  handshake(server).await;
  let init = receive(agent).await;
  assert_eq!(init["id"], "setup");
  assert_eq!(init["result"]["instructions"], "test");
  assert_eq!(init["result"]["capabilities"]["tools"]["listChanged"], true);
  send(agent, ready()).await;
  assert_eq!(receive(server).await, ready());
}

async fn resume(agent: &mut Peer, server: &mut Peer) {
  handshake(server).await;
  assert_eq!(receive(server).await, ready());
  assert_eq!(
    receive(agent).await,
    json!({"jsonrpc":"2.0","method":"notifications/tools/list_changed"})
  );
}

async fn list(agent: &mut Peer, server: &mut Peer, id: u64, tools: &[&str]) {
  let request = json!({"jsonrpc":"2.0","id":id,"method":"tools/list"});
  send(agent, request.clone()).await;
  assert_eq!(receive(server).await, request);
  let response = json!({"jsonrpc":"2.0","id":id,"result":{"tools":tools}});
  send(server, response.clone()).await;
  assert_eq!(receive(agent).await, response);
}

async fn finish(agent: &mut Peer, server: &mut Peer) {
  agent.shutdown().await.unwrap();
  let mut extra = Vec::new();
  server.read_to_end(&mut extra).await.unwrap();
  assert!(extra.is_empty());
  server.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn refreshes_grants_and_removals_without_restarting_stdio() {
  let (mut agent, local) = peers();
  let (input, output) = tokio::io::split(local);
  let (mut mac, first) = peers();
  let (mut added, second) = peers();
  let (mut removed, third) = peers();
  let mut attempts = [Err(io::ErrorKind::ConnectionRefused.into()), Ok(second), Ok(third)].into_iter();
  let exercise = async {
    start(&mut agent, &mut mac).await;
    list(&mut agent, &mut mac, 1, &["guide"]).await;
    agent.write_all(br#"{"id":2,"meth"#).await.unwrap();
    tokio::task::yield_now().await;
    drop(mac);
    resume(&mut agent, &mut added).await;
    agent.write_all(b"od\":\"tools/list\"}\n").await.unwrap();
    assert_eq!(receive(&mut added).await, json!({"id":2,"method":"tools/list"}));
    let changed = json!({"id":2,"result":{"tools":["guide","maps"]}});
    send(&mut added, changed.clone()).await;
    assert_eq!(receive(&mut agent).await, changed);
    drop(added);
    resume(&mut agent, &mut removed).await;
    list(&mut agent, &mut removed, 3, &["guide"]).await;
    finish(&mut agent, &mut removed).await;
  };
  let run = bridge(input, output, first, async || attempts.next().unwrap());
  let (result, ()) = tokio::join!(run, exercise);
  result.unwrap();
}

#[tokio::test(start_paused = true)]
async fn interrupted_calls_get_one_error_each_and_are_never_replayed() {
  let (mut agent, local) = peers();
  let (input, output) = tokio::io::split(local);
  let (mut mac, first) = peers();
  let (mut restarted, second) = peers();
  let mut next = Some(second);
  let exercise = async {
    start(&mut agent, &mut mac).await;
    for id in [json!(123), json!("write"), json!(456)] {
      let call = json!({"id":id,"method":"tools/call","params":{"name":"send","arguments":{"text":"sensitive"}}});
      send(&mut agent, call.clone()).await;
      assert_eq!(receive(&mut mac).await, call);
    }
    let done = json!({"id":456,"result":{"ok":true}});
    send(&mut mac, done.clone()).await;
    assert_eq!(receive(&mut agent).await, done);
    mac.write_all(b"{\"id\":123,\"result\":").await.unwrap();
    drop(mac);
    let mut ids = Vec::new();
    for _ in 0..2 {
      let error = receive(&mut agent).await;
      assert!(
        error["error"]["message"]
          .as_str()
          .unwrap()
          .contains("may have completed")
      );
      assert!(!error.to_string().contains("sensitive"));
      ids.push(error["id"].clone());
    }
    assert!(ids.contains(&json!(123)) && ids.contains(&json!("write")));
    resume(&mut agent, &mut restarted).await;
    list(&mut agent, &mut restarted, 789, &["guide"]).await;
    finish(&mut agent, &mut restarted).await;
  };
  let run = bridge(input, output, first, async || Ok(next.take().unwrap()));
  let (result, ()) = tokio::join!(run, exercise);
  result.unwrap();
}

#[tokio::test(start_paused = true)]
async fn idle_probe_is_private_and_silent_loss_recovers() {
  let (mut agent, local) = peers();
  let (input, output) = tokio::io::split(local);
  let (mut mac, first) = peers();
  let (mut restarted, second) = peers();
  let mut next = Some(second);
  let exercise = async {
    start(&mut agent, &mut mac).await;
    let ping = receive(&mut mac).await;
    assert_eq!(ping["method"], "ping");
    let call = json!({"jsonrpc":"2.0","id":ping["id"],"method":"tools/list"});
    send(&mut agent, call.clone()).await;
    send(&mut mac, json!({"jsonrpc":"2.0","id":ping["id"],"result":{}})).await;
    assert_eq!(receive(&mut mac).await, call);
    let reply = json!({"jsonrpc":"2.0","id":ping["id"],"result":{"tools":["guide"]}});
    send(&mut mac, reply.clone()).await;
    assert_eq!(receive(&mut agent).await, reply);
    assert_eq!(receive(&mut mac).await["method"], "ping");
    resume(&mut agent, &mut restarted).await;
    finish(&mut agent, &mut restarted).await;
  };
  let run = bridge(input, output, first, async || Ok(next.take().unwrap()));
  let (result, ()) = tokio::join!(run, exercise);
  result.unwrap();
}

#[tokio::test(start_paused = true)]
async fn unavailable_or_revoked_mac_never_announces_a_refresh() {
  let (mut agent, local) = peers();
  let (input, output) = tokio::io::split(local);
  let (mut mac, first) = peers();
  let mut attempts = 0;
  let exercise = async {
    start(&mut agent, &mut mac).await;
    drop(mac);
    let mut bytes = Vec::new();
    agent.read_to_end(&mut bytes).await.unwrap();
    assert!(bytes.is_empty());
  };
  let start = Instant::now();
  let run = bridge(input, output, first, async || {
    attempts += 1;
    Err(io::ErrorKind::ConnectionRefused.into())
  });
  let (result, ()) = tokio::join!(run, exercise);
  assert!(result.is_err());
  assert!((2..=20).contains(&attempts));
  assert!((Duration::from_secs(5)..=Duration::from_secs(60)).contains(&start.elapsed()));
}

#[tokio::test(start_paused = true)]
async fn stdin_close_cancels_a_stalled_reconnect() {
  let (mut agent, local) = peers();
  let (input, output) = tokio::io::split(local);
  let (mut mac, first) = peers();
  let exercise = async {
    start(&mut agent, &mut mac).await;
    drop(mac);
    tokio::time::sleep(Duration::from_secs(1)).await;
    agent.shutdown().await.unwrap();
  };
  let run = bridge(input, output, first, async || std::future::pending().await);
  let (result, ()) = tokio::join!(timeout(Duration::from_secs(2), run), exercise);
  result.unwrap().unwrap();
}

#[tokio::test(start_paused = true)]
async fn half_written_request_cannot_cross_connections() {
  let (mut agent, local) = peers();
  let (input, output) = tokio::io::split(local);
  let (mut mac, first) = peers();
  let (mut restarted, second) = peers();
  let mut next = Some(second);
  let exercise = async {
    start(&mut agent, &mut mac).await;
    let request = json!({"method":"tools/call","id":9,"params":{"arguments":{"text":"a".repeat(4096)}}});
    send(&mut agent, request).await;
    mac.read_exact(&mut [0; 8]).await.unwrap();
    drop(mac);
    let error = receive(&mut agent).await;
    assert_eq!(error["id"], 9);
    assert!(
      error["error"]["message"]
        .as_str()
        .unwrap()
        .contains("may have completed")
    );
    resume(&mut agent, &mut restarted).await;
    finish(&mut agent, &mut restarted).await;
  };
  let run = bridge(input, output, first, async || Ok(next.take().unwrap()));
  let (result, ()) = tokio::join!(run, exercise);
  result.unwrap();
}

#[tokio::test(start_paused = true)]
async fn incompatible_handshake_never_receives_queued_calls() {
  let (mut agent, local) = peers();
  let (input, output) = tokio::io::split(local);
  let (mut mac, first) = peers();
  let (mut restarted, second) = peers();
  let mut next = Some(second);
  let exercise = async {
    start(&mut agent, &mut mac).await;
    drop(mac);
    assert_eq!(receive(&mut restarted).await, initialize());
    send(&mut agent, json!({"method":"tools/call","id":5})).await;
    let result = json!({"protocolVersion":"unknown","capabilities":{"tools":{}}});
    send(&mut restarted, json!({"jsonrpc":"2.0","id":"setup","result":result})).await;
    let mut extra = Vec::new();
    restarted.read_to_end(&mut extra).await.unwrap();
    agent.read_to_end(&mut extra).await.unwrap();
    assert!(extra.is_empty());
  };
  let run = bridge(input, output, first, async || Ok(next.take().unwrap()));
  let (result, ()) = tokio::join!(run, exercise);
  assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
}
