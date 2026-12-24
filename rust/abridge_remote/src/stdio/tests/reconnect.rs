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

async fn handshake(server: &mut Peer, access: &str) {
  assert_eq!(receive(server).await, initialize());
  let result = json!({
    "protocolVersion":"2025-11-25","capabilities":{"tools":{}},
    "serverInfo":{"name":"ABridge","version":"test","description":access},"instructions":access
  });
  send(server, json!({"jsonrpc":"2.0","id":"setup","result":result})).await;
}

async fn start(agent: &mut Peer, server: &mut Peer) {
  send(agent, initialize()).await;
  handshake(server, "Guide only").await;
  let init = receive(agent).await;
  assert_eq!(init["id"], "setup");
  assert_eq!(init["result"]["serverInfo"]["name"], "ABridge");
  assert!(!init.to_string().contains("Guide only"));
  assert!(
    init["result"]["instructions"]
      .as_str()
      .unwrap()
      .contains("abridge_get_skill_guide")
  );
  assert_eq!(init["result"]["capabilities"]["tools"]["listChanged"], true);
  send(agent, ready()).await;
  assert_eq!(receive(server).await, ready());
}

async fn resume(agent: &mut Peer, server: &mut Peer) {
  resumed_with(agent, server, "Guide only").await;
}

async fn resumed_with(agent: &mut Peer, server: &mut Peer, access: &str) {
  handshake(server, access).await;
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

async fn guide(agent: &mut Peer, server: &mut Peer, id: u64, maps: bool) -> String {
  let descriptor = json!({"name":"abridge_get_skill_guide","description":"Usage","inputSchema":{"type":"object"}});
  let mut tools = vec![descriptor.clone()];
  if maps {
    tools
      .push(json!({"name":"mapkit_search_places","description":"Search for places","inputSchema":{"type":"object"}}));
  }
  send(server, json!({"id":id,"result":{"tools":tools}})).await;
  let response = receive(agent).await;
  assert_eq!(response["id"], id);
  let guide = &response["result"]["tools"][0];
  assert_eq!(response["result"]["tools"].as_array().unwrap().len(), tools.len());
  if maps {
    assert_eq!(response["result"]["tools"][1], tools[1]);
  }
  assert_eq!(guide["inputSchema"], descriptor["inputSchema"]);
  guide["description"].as_str().unwrap().to_owned()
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
    send(&mut agent, json!({"id":1,"method":"tools/list"})).await;
    assert_eq!(receive(&mut mac).await["id"], 1);
    assert!(guide(&mut agent, &mut mac, 1, false).await.contains("Guide only"));
    agent.write_all(br#"{"id":2,"meth"#).await.unwrap();
    tokio::task::yield_now().await;
    drop(mac);
    resumed_with(&mut agent, &mut added, "Maps enabled").await;
    agent.write_all(b"od\":\"tools/list\"}\n").await.unwrap();
    assert_eq!(receive(&mut added).await, json!({"id":2,"method":"tools/list"}));
    let updated = guide(&mut agent, &mut added, 2, true).await;
    assert!(updated.contains("Maps enabled"));
    assert!(!updated.contains("Guide only"));
    drop(added);
    resume(&mut agent, &mut removed).await;
    send(&mut agent, json!({"id":3,"method":"tools/list"})).await;
    assert_eq!(receive(&mut removed).await["id"], 3);
    let reduced = guide(&mut agent, &mut removed, 3, false).await;
    assert!(reduced.contains("Guide only"));
    assert!(!reduced.contains("Maps enabled"));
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
  assert_interrupted_write(false).await;
}

#[tokio::test(start_paused = true)]
async fn stalled_write_reports_the_interruption_and_resumes_without_replay() {
  assert_interrupted_write(true).await;
}

async fn assert_interrupted_write(stall: bool) {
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
    if stall {
      tokio::time::sleep(DRAIN_LIMIT + Duration::from_secs(1)).await;
      assert_eq!(mac.write_u8(1).await.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
    }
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
