use std::{io, sync::Arc, time::Duration};

use abridge_remote::{MAX_REQUEST, MAX_RESPONSE, read_line, write_line};
use axum::body::{Body, Bytes, to_bytes};
use serde_json::{Value, json};
use tailcat_rust::Listener;
use tokio::{
  io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
  sync::oneshot,
  task::JoinSet,
  time::timeout,
};

use super::credentials::Grants;
use crate::mcp::{self, McpState};

pub(super) async fn accept(mut listener: Listener, grants: Grants, mut stopped: oneshot::Receiver<()>) {
  let mut streams = JoinSet::new();
  loop {
    tokio::select! {
      biased;
      _ = &mut stopped => break,
      _ = streams.join_next(), if !streams.is_empty() => {},
      incoming = listener.accept() => {
        let Ok(stream) = incoming else { break };
        // Tailcat authenticates this key. No request parameters, headers or URLs can switch credentials.
        if let Some(state) = grants.get(&stream.peer_key()) {
          streams.spawn(serve(stream, Arc::clone(state)));
        }
      }
    }
  }
  streams.shutdown().await;
}

pub(super) async fn serve(stream: impl AsyncRead + AsyncWrite + Unpin, state: Arc<McpState>) -> io::Result<()> {
  let mut stream = BufReader::new(stream);
  let mut request = Vec::new();
  // Idle agents can keep a stream open. Once a frame begins, a stalled peer cannot pin it indefinitely.
  while !stream.fill_buf().await?.is_empty() {
    timeout(
      Duration::from_secs(60),
      read_line(&mut stream, &mut request, MAX_REQUEST),
    )
    .await??;
    let response = mcp::dispatch(Arc::clone(&state), &request).await;
    if response.status() == http::StatusCode::NO_CONTENT {
      continue;
    }
    let bytes = response_bytes(response.into_body(), &request, MAX_RESPONSE).await;
    timeout(Duration::from_secs(180), write_line(stream.get_mut(), &bytes)).await??;
  }
  stream.shutdown().await
}

pub(super) async fn response_bytes(body: Body, request: &[u8], limit: usize) -> Bytes {
  match to_bytes(body, limit).await {
    Ok(bytes) => bytes,
    Err(_) => {
      // Re-read the ID only on this exceptional path. Closing without a response could prompt a duplicate send.
      let id = serde_json::from_slice::<Value>(request)
        .ok()
        .and_then(|mut rpc| rpc.get_mut("id").map(Value::take));
      json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": -32001, "message": "Response too large. The operation may have completed; check before retrying." }
      }).to_string().into()
    }
  }
}
