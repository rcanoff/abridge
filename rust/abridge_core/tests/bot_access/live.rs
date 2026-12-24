use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use super::*;
use abridge_core::LiveAccess;

pub(super) fn policy(config: ServerConfig) -> LiveAccess {
  LiveAccess {
    bots: config.bots,
    enabled_capabilities: config.enabled_capabilities,
    writable_mail: vec![],
    sendable_mail: vec![],
    remote_enabled: false,
    host: None,
    peers: vec![],
  }
}

fn denied(port: u16, key: &str) {
  assert_eq!(http_post("/mcp", "127.0.0.1", port, "{}", Some(key)).0, 401);
}

#[test]
fn live_grants_removals_and_rotation_reach_the_running_listener_and_restart() {
  let red = bot("red", RED, &[LIST]);
  let blue = bot("blue", BLUE, &[]);
  let cfg = config(vec![red.clone(), blue.clone()]);
  let port = cfg.port;
  let handle = create_server(cfg, Box::new(MockProviderBridge::new())).unwrap();
  handle.start().unwrap();
  assert!(names(port, RED).iter().any(|name| name == LIST));
  let mut limited = policy(config(vec![blue.clone(), red]));
  limited.enabled_capabilities.clear();
  handle.update_access(limited).unwrap();
  assert_eq!(names(port, RED), [GUIDE]);
  let rotated = "new-key";
  let replacement = bot("red", rotated, &[LIST]);
  let mut changed = blue;
  changed.tool_names.push(GET.into());
  handle
    .update_access(policy(config(vec![changed, replacement.clone()])))
    .unwrap();
  denied(port, RED);
  assert!(names(port, rotated).iter().any(|name| name == LIST));
  let allowed = names(port, BLUE);
  assert!(allowed.iter().any(|name| name == GET));
  assert!(!allowed.iter().any(|name| name == LIST));
  handle.update_access(policy(config(vec![replacement]))).unwrap();
  denied(port, BLUE);
  handle.stop().unwrap();
  assert!(handle.update_access(policy(config(vec![]))).is_err());
  handle.start().unwrap();
  denied(port, BLUE);
  denied(port, RED);
  assert!(names(port, rotated).iter().any(|name| name == LIST));
  handle.stop().unwrap();
}

#[test]
fn global_off_refuses_an_already_authenticated_tunnel_body_but_keeps_local_access() {
  let red = bot("red", RED, &[LIST]);
  let cfg = config(vec![red.clone()]);
  let port = cfg.port;
  let handle = create_server(cfg, Box::new(MockProviderBridge::new())).unwrap();
  handle.start().unwrap();
  let lease = handle.open_tunnel("red".into()).unwrap();
  let token = lease.bearer_token();
  let body = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":LIST,"arguments":{}}}).to_string();
  let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
  stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
  write!(
    stream,
    "POST /mcp HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\nExpect: 100-continue\r\n\
     Connection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
    body.len()
  )
  .unwrap();
  // Hyper sends Continue only once the authorized handler polls the body.
  let mut reader = BufReader::new(stream);
  let mut status = String::new();
  reader.read_line(&mut status).unwrap();
  assert!(status.starts_with("HTTP/1.1 100"));
  handle.update_access(policy(config(vec![red]))).unwrap();
  reader.get_mut().write_all(body.as_bytes()).unwrap();
  let mut reply = String::new();
  reader.read_to_string(&mut reply).unwrap();
  assert!(reply.trim_start().starts_with("HTTP/1.1 401"));
  denied(port, &token);
  assert!(names(port, RED).iter().any(|name| name == LIST));
  handle.stop().unwrap();
}

#[test]
fn invalid_updates_do_not_leave_previous_credentials_live() {
  let red = bot("red", RED, &[LIST]);
  let cfg = config(vec![red.clone()]);
  let port = cfg.port;
  let handle = create_server(cfg, Box::new(MockProviderBridge::new())).unwrap();
  handle.start().unwrap();
  let lease = handle.open_tunnel("red".into()).unwrap();
  let invalid = policy(config(vec![red, bot("duplicate", RED, &[GET])]));
  assert!(handle.update_access(invalid).is_err());
  denied(port, &lease.bearer_token());
  denied(port, RED);
  handle.stop().unwrap();
}
