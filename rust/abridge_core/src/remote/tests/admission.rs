use tokio::{
  io::{AsyncReadExt, DuplexStream},
  task::JoinSet,
  time::{Duration, timeout},
};

use super::*;
use crate::remote::admission::{self, Admission};

const LIMIT: Duration = Duration::from_secs(5);

fn key(byte: u8) -> PeerKey {
  PeerKey::from_bytes([byte; 32]).unwrap()
}

fn peer(byte: u8, bot: &str) -> RemotePeer {
  RemotePeer {
    peer_key: abridge_remote::peer_id(key(byte)),
    bot_id: bot.into(),
  }
}

fn connect(admission: &Admission, tasks: &mut JoinSet<std::io::Result<()>>, byte: u8) -> BufReader<DuplexStream> {
  let (client, server) = duplex(16_384);
  admission.admit(key(byte), server, tasks);
  BufReader::new(client)
}

async fn answers(client: &mut BufReader<DuplexStream>) -> bool {
  timeout(LIMIT, async {
    // A closed stream can already refuse the write.
    let _ = write_line(client.get_mut(), br#"{"jsonrpc":"2.0","method":"ping","id":1}"#).await;
    matches!(read_line(client, &mut Vec::new(), MAX_RESPONSE).await, Ok(true))
  })
  .await
  .unwrap()
}

#[test]
fn each_owner_has_exactly_one_key() {
  let audit = Arc::new(UsageAuditStore::new());
  let states = sessions(&audit);
  let grants = map_grants(vec![peer(7, "red"), peer(8, "blue")], states.iter()).unwrap();
  assert!(Arc::ptr_eq(&grants[&key(7)], &states[0]));
  assert!(Arc::ptr_eq(&grants[&key(8)], &states[1]));
  for peers in [
    vec![peer(7, "red"), peer(8, "red")],
    vec![peer(7, "red"), peer(7, "blue")],
    vec![peer(7, "green")],
  ] {
    assert!(map_grants(peers, states.iter()).is_err());
  }
}

#[tokio::test]
async fn removing_one_peer_keeps_the_other_stream() {
  let audit = Arc::new(UsageAuditStore::new());
  let states = sessions(&audit);
  let grants = |peers| map_grants(peers, states.iter()).unwrap();
  let (live, mut admission) = admission::channel(grants(vec![peer(7, "red"), peer(8, "blue")]));
  let mut tasks = JoinSet::new();
  let mut red = connect(&admission, &mut tasks, 7);
  let mut blue = connect(&admission, &mut tasks, 8);
  assert!(answers(&mut red).await && answers(&mut blue).await);

  admission::publish(&live, grants(vec![peer(8, "blue")]));
  assert!(!answers(&mut red).await);
  assert!(answers(&mut blue).await);
  // Even before the network policy catches up, only the unchanged peer can open streams.
  assert!(!answers(&mut connect(&admission, &mut tasks, 7)).await);
  assert!(answers(&mut connect(&admission, &mut tasks, 8)).await);
  let change = admission.pending();
  assert!(change.revoked == [key(7)] && change.allowed.is_empty());
}

#[tokio::test]
async fn resuming_never_revives_an_old_stream() {
  let audit = Arc::new(UsageAuditStore::new());
  let states = sessions(&audit);
  let grants = |peers| map_grants(peers, states.iter()).unwrap();
  let (live, mut admission) = admission::channel(grants(vec![peer(7, "red")]));
  let mut tasks = JoinSet::new();
  let mut old = connect(&admission, &mut tasks, 7);
  assert!(answers(&mut old).await);

  // The listener observes only the last snapshot, but must still revoke the earlier epoch.
  admission::publish(&live, grants(vec![]));
  admission::publish(&live, grants(vec![peer(7, "red")]));
  assert!(!answers(&mut connect(&admission, &mut tasks, 7)).await);
  let change = admission.pending();
  assert!(change.revoked == [key(7)] && change.allowed == [key(7)]);
  admission.commit(change);
  assert!(answers(&mut connect(&admission, &mut tasks, 7)).await);
  assert!(!answers(&mut old).await);
}

#[tokio::test]
async fn changed_permissions_retire_the_previous_stream() {
  let audit = Arc::new(UsageAuditStore::new());
  let before = sessions(&audit);
  let after = sessions(&audit);
  let (live, admission) = admission::channel(map_grants(vec![peer(7, "red")], before.iter()).unwrap());
  let mut tasks = JoinSet::new();
  let mut client = connect(&admission, &mut tasks, 7);
  assert!(answers(&mut client).await);
  admission::publish(&live, map_grants(vec![peer(7, "red")], after.iter()).unwrap());
  assert!(!answers(&mut client).await);
}

const GUIDE: &str = "abridge_get_skill_guide";

async fn reply(client: &mut BufReader<DuplexStream>, method: &str, params: Value) -> Value {
  let request = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}).to_string();
  let mut line = Vec::new();
  timeout(LIMIT, async {
    write_line(client.get_mut(), request.as_bytes()).await.unwrap();
    assert!(read_line(client, &mut line, MAX_RESPONSE).await.unwrap());
  })
  .await
  .unwrap();
  // Requests run in order, so a second answer proves the first write was fully accounted for.
  assert!(answers(client).await);
  serde_json::from_slice(&line).unwrap()
}

/// Blue has no permissions here, and usage logging is off.
fn unprivileged_sessions() -> Vec<Arc<McpState>> {
  let audit = Arc::new(UsageAuditStore::new());
  audit.set_logging_enabled(false);
  let mut config = test_config();
  config.bots[1].tool_names.clear();
  sessions_for(&config, &audit)
}

#[tokio::test]
async fn only_a_general_guide_marks_its_exact_peer() {
  let states = unprivileged_sessions();
  for general in [json!({"name":GUIDE,"arguments":{}}), json!({"name":GUIDE})] {
    let grants = map_grants(vec![peer(7, "red"), peer(8, "blue")], states.iter()).unwrap();
    let (live, admission) = admission::channel(grants);
    let sent = |peer: RemotePeer| admission::guide_sent(&live.borrow(), &peer);
    let mut tasks = JoinSet::new();
    let mut red = connect(&admission, &mut tasks, 7);
    let mut blue = connect(&admission, &mut tasks, 8);
    assert!(answers(&mut red).await && answers(&mut blue).await);
    assert!(!sent(peer(8, "blue")));

    for (method, params) in [
      ("initialize", json!({"clientInfo":{"name":"grok"}})),
      ("tools/list", json!({})),
    ] {
      assert!(reply(&mut blue, method, params).await["result"].is_object());
      assert!(!sent(peer(8, "blue")));
    }
    for params in [
      json!({"name":GUIDE,"arguments":{"topic":"contacts"}}),
      json!({"name":GUIDE,"arguments":{"unknown":true}}),
      json!({"name":"contacts_list_groups","arguments":{}}),
    ] {
      assert_eq!(reply(&mut blue, "tools/call", params).await["result"]["isError"], true);
      assert!(!sent(peer(8, "blue")));
    }
    // A notification gets no reply.
    let notification = json!({"jsonrpc":"2.0","method":"tools/call","params":general}).to_string();
    write_line(blue.get_mut(), notification.as_bytes()).await.unwrap();
    assert!(answers(&mut blue).await);
    assert!(!sent(peer(8, "blue")));

    let response = reply(&mut blue, "tools/call", general).await;
    assert_eq!(response["result"]["isError"], false);
    assert!(
      response["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("ABridge skill guide")
    );
    assert!(sent(peer(8, "blue")));
    for other in [peer(7, "red"), peer(7, "blue"), peer(8, "red"), peer(9, "blue")] {
      assert!(!sent(other));
    }
    for peer_key in [String::new(), "not a key".into(), "08".repeat(31), "00".repeat(32)] {
      assert!(!sent(RemotePeer {
        peer_key,
        bot_id: "blue".into(),
      }));
    }
  }
}

#[tokio::test]
async fn topic_guide_does_not_count_as_a_general_guide() {
  let states = sessions(&Arc::new(UsageAuditStore::new()));
  let (live, admission) = admission::channel(map_grants(vec![peer(8, "blue")], states.iter()).unwrap());
  let mut tasks = JoinSet::new();
  let mut blue = connect(&admission, &mut tasks, 8);
  let topic = json!({"name":GUIDE,"arguments":{"topic":"contacts"}});
  assert_eq!(reply(&mut blue, "tools/call", topic).await["result"]["isError"], false);
  assert!(!admission::guide_sent(&live.borrow(), &peer(8, "blue")));
}

#[tokio::test]
async fn guide_send_lasts_only_as_long_as_its_grant() {
  let before = unprivileged_sessions();
  let after = unprivileged_sessions();
  let grants = |peers, states: &[Arc<McpState>]| map_grants(peers, states.iter()).unwrap();
  for restored in [true, false] {
    let (live, admission) = admission::channel(grants(vec![peer(7, "red"), peer(8, "blue")], &before));
    let sent = || admission::guide_sent(&live.borrow(), &peer(8, "blue"));
    let mut tasks = JoinSet::new();
    let mut blue = connect(&admission, &mut tasks, 8);
    reply(&mut blue, "tools/call", json!({"name":GUIDE})).await;
    assert!(sent());

    admission::publish(&live, grants(vec![peer(8, "blue")], &before));
    assert!(sent());
    if restored {
      admission::publish(&live, grants(vec![], &before));
      assert!(!sent());
      admission::publish(&live, grants(vec![peer(8, "blue")], &before));
    } else {
      admission::publish(&live, grants(vec![peer(8, "blue")], &after));
    }
    assert!(live.borrow().contains_key(&key(8)));
    assert!(!sent());
  }
}

#[tokio::test]
async fn interrupted_guide_write_does_not_count_as_sent() {
  let states = unprivileged_sessions();
  let (live, admission) = admission::channel(map_grants(vec![peer(8, "blue")], states.iter()).unwrap());
  let sent = || admission::guide_sent(&live.borrow(), &peer(8, "blue"));
  let mut tasks = JoinSet::new();
  // The guide is far longer than this buffer, so its write cannot finish until the client drains it.
  let (mut client, server) = duplex(64);
  admission.admit(key(8), server, &mut tasks);
  let request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":GUIDE}}).to_string();
  timeout(LIMIT, async {
    write_line(&mut client, request.as_bytes()).await.unwrap();
    // The first byte proves the reply's write began.
    client.read_exact(&mut [0]).await.unwrap();
  })
  .await
  .unwrap();
  assert!(!sent());

  drop(client);
  let stopped = timeout(LIMIT, tasks.join_next()).await.unwrap().unwrap();
  assert_eq!(stopped.unwrap().unwrap_err().kind(), std::io::ErrorKind::BrokenPipe);
  assert!(!sent());

  // The same grant is still live: only the write failed.
  let mut client = connect(&admission, &mut tasks, 8);
  reply(&mut client, "tools/call", json!({"name":GUIDE})).await;
  assert!(sent());
}

fn saved_host() -> RemoteHost {
  let mut host = RemoteHost::restore(None, false).unwrap();
  host.region_id = 7;
  host
}

#[test]
fn paused_host_admits_nobody() {
  let config = RemoteHost::restore(Some(saved_host()), false)
    .unwrap()
    .config(&Grants::new())
    .unwrap();
  assert!(matches!(config.admission, tailcat_rust::Admission::Only(peers) if peers.is_empty()));
  assert!(RemoteHost::restore(None, true).is_err());
  for has_peers in [false, true] {
    let mut host = saved_host();
    host.region_id = 0;
    assert!(RemoteHost::restore(Some(host), has_peers).is_err());
  }
}

fn bot_sessions() -> Vec<Arc<BotSession>> {
  sessions(&Arc::new(UsageAuditStore::new()))
    .into_iter()
    .map(|state| {
      Arc::new(BotSession {
        token: String::new().into(),
        tunnel: Default::default(),
        state,
      })
    })
    .collect()
}

/// Test seam for a retired listener whose network shutdown ends only when `closed` does.
impl RemoteShutdown {
  pub(crate) fn held(runtime: &Handle, closed: impl Future<Output = ()> + Send + 'static) -> Self {
    let (publish, ready) = watch::channel(None);
    let task = runtime.spawn(async move {
      closed.await;
      drop(publish);
    });
    Self { ready, task }
  }

  pub(crate) fn is_finished(&self) -> bool {
    self.task.is_finished()
  }
}

// The following tests never await, so the single-threaded runtime never polls the network task.
#[tokio::test]
async fn update_pauses_and_restores_only_the_matching_host() {
  let bots = bot_sessions();
  let host = saved_host();
  let red = || vec![peer(7, "red")];
  let mut access = RemoteAccess::start(&Handle::current(), Some(host.clone()), vec![], &bots, None).unwrap();
  access.update(Some(host.clone()), red(), &bots).unwrap();
  let grant = Arc::clone(&access.grants.borrow()[&key(7)]);

  let mut other_region = host.clone();
  other_region.region_id = 8;
  for (host, peers) in [
    (Some(saved_host()), red()),
    (Some(other_region), red()),
    (None, red()),
    (Some(host.clone()), vec![peer(7, "red"), peer(8, "green")]),
  ] {
    assert!(access.update(host, peers, &bots).is_err());
    assert!(Arc::ptr_eq(&access.grants.borrow()[&key(7)], &grant));
  }

  // Adding a second owner leaves the first one's epoch alone.
  access
    .update(Some(host.clone()), vec![peer(7, "red"), peer(8, "blue")], &bots)
    .unwrap();
  assert!(Arc::ptr_eq(&access.grants.borrow()[&key(7)], &grant));

  access.update(Some(host.clone()), vec![], &bots).unwrap();
  assert!(access.grants.borrow().is_empty());
  access.update(Some(host.clone()), red(), &bots).unwrap();
  assert!(!Arc::ptr_eq(&access.grants.borrow()[&key(7)], &grant));
  assert!(access.host.secret == host.secret);
  drop(access.stop());
}

#[tokio::test]
async fn first_confirmation_keeps_the_generated_host() {
  let bots = bot_sessions();
  let mut access = RemoteAccess::start(&Handle::current(), None, vec![], &bots, None).unwrap();
  let generated = access.host.secret.clone();
  access.update(None, vec![], &bots).unwrap();
  assert!(access.host.secret == generated);
  // Automatic selection has completed and the owner saved the confirmed host.
  access.host.region_id = 7;
  let host = access.host.clone();
  access.update(Some(host), vec![peer(7, "red")], &bots).unwrap();
  assert!(access.host.secret == generated);
  assert_eq!(access.grants.borrow().len(), 1);
  drop(access.stop());
}

#[tokio::test]
async fn forgotten_host_rotates_only_after_the_invitation_ends() {
  let bots = bot_sessions();
  let host = saved_host();
  let mut access = RemoteAccess::start(
    &Handle::current(),
    Some(host.clone()),
    vec![peer(7, "red")],
    &bots,
    None,
  )
  .unwrap();
  let pairing = RemotePairing::new();
  access.pairing = Arc::downgrade(&pairing);
  assert!(access.begin_pairing(&Handle::current()).is_err());
  assert!(!pairing.snapshot().failed);

  access.update(None, vec![], &bots).unwrap();
  assert!(access.grants.borrow().is_empty());
  assert!(access.host.secret == host.secret);
  pairing.cancel();
  access.update(None, vec![], &bots).unwrap();
  assert!(access.host.secret != host.secret);
  drop(access.stop());
}

/// A listener that has come up, at a synthetic address: distinct node and discovery keys, a PSK
/// and map region 1.
fn listening() -> Ready {
  let address = format!(
    "tcpGFwWCAB{}AWFrWCAC{}AmFxWCAD{}A2FpAQ",
    "AQEB".repeat(10),
    "AgIC".repeat(10),
    "AwMD".repeat(10)
  );
  let mut host = saved_host();
  host.region_id = 1;
  Ready {
    host,
    address: Address::parse(&address).unwrap(),
  }
}

#[tokio::test]
async fn ready_listener_reports_a_buffered_send_even_when_the_client_never_reads_it() {
  let states = unprivileged_sessions();
  let grants = map_grants(vec![peer(7, "red"), peer(8, "blue")], states.iter()).unwrap();
  let (live, listener) = admission::channel(grants);
  let mut tasks = JoinSet::new();
  let mut client = connect(&listener, &mut tasks, 8);
  // Allow the complete reply into the buffer, close the request side and discard the unread reply.
  // The Mac can observe a send, not a receipt.
  let request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":GUIDE}}).to_string();
  write_line(client.get_mut(), request.as_bytes()).await.unwrap();
  client.get_mut().shutdown().await.unwrap();
  timeout(LIMIT, tasks.join_next())
    .await
    .unwrap()
    .unwrap()
    .unwrap()
    .unwrap();
  drop(client);

  // Nothing below awaits, so the network task is never polled.
  let up = listening();
  let mut access = RemoteAccess::start(&Handle::current(), Some(up.host.clone()), vec![], &[], None).unwrap();
  access.grants = live;
  let blue = peer(8, "blue");
  assert!(matches!(access.status(Some(&blue)), RemoteStatus::Starting));
  let (_publish, ready) = watch::channel(Some(up));
  access.ready = ready;
  assert!(matches!(access.status(Some(&blue)), RemoteStatus::GuideSent));
  for other in [None, Some(&peer(7, "red")), Some(&peer(8, "red"))] {
    assert!(matches!(access.status(other), RemoteStatus::Ready));
  }

  drop(listener);
  assert!(matches!(access.status(Some(&blue)), RemoteStatus::Unavailable));
  assert!(!admission::guide_sent(&access.grants.borrow(), &blue));
  drop(access.stop());
}

#[tokio::test]
async fn closed_listener_is_unavailable_before_its_task_ends() {
  let up = listening();
  let mut access = RemoteAccess::start(&Handle::current(), Some(up.host.clone()), vec![], &[], None).unwrap();
  let (_publish, ready) = watch::channel(Some(up));
  let (grants, listener) = admission::channel(Grants::new());
  access.ready = ready;
  access.grants = grants;
  assert!(matches!(access.status(None), RemoteStatus::Ready));
  let first = access.begin_pairing(&Handle::current()).unwrap();
  assert!(access.begin_pairing(&Handle::current()).is_err());
  first.cancel();

  drop(listener);
  assert!(!access.task.is_finished());
  assert!(matches!(access.status(None), RemoteStatus::Unavailable));
  assert!(access.begin_pairing(&Handle::current()).is_err());
  drop(access.stop());
}

#[tokio::test]
async fn valid_update_relaunches_a_closed_listener() {
  let bots = bot_sessions();
  let host = saved_host();
  let red = || vec![peer(7, "red")];
  let mut access = RemoteAccess::start(&Handle::current(), Some(host.clone()), red(), &bots, None).unwrap();
  let old = Arc::clone(&access.grants.borrow()[&key(7)]);
  let pairing = RemotePairing::new();
  access.pairing = Arc::downgrade(&pairing);
  // Only the receiver decides. Replacing it stands in for a failed start or accept loop.
  let close = |access: &mut RemoteAccess| {
    let current = Arc::clone(&access.grants.borrow());
    access.grants = watch::channel(current).0;
  };
  close(&mut access);

  for (host, peers) in [
    (Some(saved_host()), red()),
    (None, red()),
    (Some(host.clone()), vec![peer(7, "green")]),
  ] {
    assert!(access.update(host, peers, &bots).is_err());
    assert!(matches!(access.status(None), RemoteStatus::Unavailable));
  }
  assert!(!pairing.snapshot().failed);

  access.update(Some(host.clone()), red(), &bots).unwrap();
  assert!(matches!(access.status(None), RemoteStatus::Starting));
  assert!(access.host.secret == host.secret && access.host.region_id == host.region_id);
  assert_eq!(access.grants.borrow().len(), 1);
  assert!(!Arc::ptr_eq(&access.grants.borrow()[&key(7)], &old));
  assert!(pairing.snapshot().failed);

  // Paused devices keep the saved identity. Only a forgotten host gets a fresh one.
  close(&mut access);
  access.update(Some(host.clone()), vec![], &bots).unwrap();
  assert!(matches!(access.status(None), RemoteStatus::Starting));
  assert!(access.host.secret == host.secret);
  close(&mut access);
  access.update(None, vec![], &bots).unwrap();
  assert!(matches!(access.status(None), RemoteStatus::Starting));
  assert!(access.host.secret != host.secret);
  drop(access.stop());
}
