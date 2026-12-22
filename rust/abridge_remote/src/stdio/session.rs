use std::io;

use abridge_remote::{MAX_REQUEST, read_line, write_line};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite, BufReader};

const INITIALIZED: &[u8] = br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
pub(super) const CHANGED: &[u8] = br#"{"jsonrpc":"2.0","method":"notifications/tools/list_changed"}"#;
pub(super) const PING: &[u8] = br#"{"jsonrpc":"2.0","id":"abridge:idle","method":"ping"}"#;

// Skip params/results, especially large attachments. Only initialize needs its full body.
#[derive(Deserialize)]
struct Envelope {
  id: Option<Value>,
  method: Option<String>,
}

fn envelope(bytes: &[u8]) -> io::Result<Envelope> {
  let text = str::from_utf8(bytes).map_err(|_| io::ErrorKind::InvalidData)?;
  if !text.trim_start().starts_with('{') {
    return Err(io::ErrorKind::InvalidData.into());
  }
  let rpc: Envelope = serde_json::from_str(text).map_err(|_| io::ErrorKind::InvalidData)?;
  if rpc
    .id
    .as_ref()
    .is_some_and(|id| !(id.is_string() || id.is_i64() || id.is_u64()))
  {
    return Err(io::ErrorKind::InvalidData.into());
  }
  Ok(rpc)
}

struct Handshake {
  request: Vec<u8>,
  id: Value,
  version: Option<String>,
}

#[derive(Default)]
pub(super) struct Session {
  handshake: Option<Handshake>,
  initialized: bool,
  pending: Vec<Value>,
}

impl Session {
  pub(super) fn ready(&self) -> bool {
    self.initialized && self.handshake.as_ref().is_some_and(|init| init.version.is_some())
  }

  pub(super) fn idle(&self) -> bool {
    self.ready() && self.pending.is_empty()
  }

  pub(super) fn has_capacity(&self) -> bool {
    self.pending.len() < 32
  }

  pub(super) fn request(&mut self, bytes: &[u8]) -> io::Result<()> {
    let rpc = envelope(bytes)?;
    if let Some(id) = rpc.id
      && rpc.method.is_some()
    {
      if self.pending.contains(&id) {
        return Err(io::ErrorKind::InvalidData.into());
      }
      if rpc.method.as_deref() == Some("initialize") {
        self.handshake = Some(Handshake {
          request: bytes.to_vec(),
          id: id.clone(),
          version: None,
        });
        self.initialized = false;
      }
      self.pending.push(id);
    } else if rpc.method.as_deref() == Some("notifications/initialized") {
      self.initialized = true;
    }
    Ok(())
  }

  pub(super) fn response(&mut self, bytes: &mut Vec<u8>) -> io::Result<()> {
    let Some(id) = envelope(bytes)?.id else { return Ok(()) };
    if let Some(index) = self.pending.iter().position(|pending| *pending == id) {
      self.pending.swap_remove(index);
    }
    if let Some(init) = &mut self.handshake
      && init.version.is_none()
      && init.id == id
    {
      let mut reply: Value = serde_json::from_slice(bytes)?;
      if let Some(version) = reply["result"]["protocolVersion"].as_str().map(str::to_owned)
        && let Some(tools) = reply
          .pointer_mut("/result/capabilities/tools")
          .and_then(Value::as_object_mut)
      {
        init.version = Some(version);
        tools.insert("listChanged".into(), Value::Bool(true));
        bytes.clear();
        serde_json::to_writer(bytes, &reply)?;
      }
    }
    Ok(())
  }

  pub(super) async fn interrupted(&mut self, output: &mut (impl AsyncWrite + Unpin)) -> io::Result<()> {
    for id in self.pending.drain(..) {
      let error = json!({
        "jsonrpc":"2.0", "id":id,
        "error":{"code":-32002,"message":"Connection lost. The operation may have completed; check before retrying."}
      });
      write_line(output, error.to_string().as_bytes()).await?;
    }
    Ok(())
  }

  pub(super) async fn resume(&self, stream: &mut (impl AsyncRead + AsyncWrite + Unpin)) -> io::Result<()> {
    let init = self.handshake.as_ref().ok_or(io::ErrorKind::InvalidData)?;
    write_line(stream, &init.request).await?;
    let mut line = Vec::new();
    if !read_line(&mut BufReader::new(&mut *stream), &mut line, MAX_REQUEST).await? {
      return Err(io::ErrorKind::UnexpectedEof.into());
    }
    let reply: Value = serde_json::from_slice(&line)?;
    if reply["id"] != init.id
      || reply["result"]["protocolVersion"].as_str() != init.version.as_deref()
      || !reply["result"]["capabilities"]["tools"].is_object()
    {
      return Err(io::ErrorKind::InvalidData.into());
    }
    write_line(stream, INITIALIZED).await
  }
}

pub(super) fn is_pong(bytes: &[u8]) -> io::Result<bool> {
  let reply: Value = serde_json::from_slice(bytes)?;
  Ok(reply["id"] == "abridge:idle" && reply["result"].is_object())
}
