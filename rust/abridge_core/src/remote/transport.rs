use std::{collections::VecDeque, io, sync::Arc, time::Duration};

use abridge_remote::{MAX_REQUEST, MAX_RESPONSE, continue_line, write_line};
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
use crate::approval::{Deadline, Refusal, Registry};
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

// Match the connector's in-flight limit. Read ahead only while an approval could be pending:
// a sequential dispatch must not hide a cancellation or a FIN behind the owner's decision.
#[derive(Default)]
struct Pipeline {
  queued: VecDeque<(Vec<u8>, Deadline, Option<Value>)>,
  partial: Vec<u8>,
  closed: bool,
}

impl Pipeline {
  // The connector limits outstanding requests (including the active one). Reserve one frame
  // beyond its byte budget for cancellation/EOF. Apply backpressure to a larger raw pipeline.
  fn can_read_ahead(&self) -> bool {
    !self.closed
      && self.queued.len() < 32
      && self.queued.iter().map(|(bytes, _, _)| bytes.len()).sum::<usize>() <= 2 * MAX_REQUEST
  }

  async fn receive(
    &mut self,
    stream: &mut BufReader<impl AsyncRead + Unpin>,
    approvals: &Registry,
    ahead: bool,
  ) -> io::Result<()> {
    if self.partial.is_empty() && stream.fill_buf().await?.is_empty() {
      self.closed = true;
      approvals.close();
      return Ok(());
    }
    timeout(
      Duration::from_secs(60),
      continue_line(stream, &mut self.partial, MAX_REQUEST),
    )
    .await??;
    let frame = std::mem::take(&mut self.partial);
    if ahead
      && let Ok(rpc) = serde_json::from_slice::<Value>(&frame)
      && rpc["jsonrpc"] == "2.0"
      && rpc["method"] == "notifications/cancelled"
      && rpc.get("id").is_none()
      && let Some(id) = rpc.pointer("/params/requestId")
    {
      approvals.cancel(id, false);
      for (queued, _, cancelled) in &mut self.queued {
        if let Ok(call) = serde_json::from_slice::<Value>(queued)
          && call["method"] == "tools/call"
          && call.get("id") == Some(id)
        {
          *cancelled = Some(id.clone());
        }
      }
    } else {
      self.queued.push_back((frame, Deadline::new(), None));
    }
    Ok(())
  }
}

pub(super) async fn serve(stream: impl AsyncRead + AsyncWrite + Unpin, state: Arc<McpState>) -> io::Result<()> {
  let (reader, mut writer) = tokio::io::split(stream);
  let mut stream = BufReader::new(reader);
  let mut pipeline = Pipeline::default();
  let approvals = Registry::default();
  loop {
    let Some((request, deadline, cancelled)) = pipeline.queued.pop_front() else {
      if pipeline.closed {
        break;
      }
      pipeline.receive(&mut stream, &approvals, false).await?;
      continue;
    };
    // Keep consuming bounded input during both execution and output backpressure. In particular,
    // a slow consumer cannot extend a queued request's deadline or hide its cancellation.
    let send = async {
      let response = if let Some(id) = cancelled {
        mcp::tool_error_response(id, Refusal::Cancelled.code(), Refusal::Cancelled.message())
      } else {
        mcp::dispatch(Arc::clone(&state), &request, &approvals, deadline).await
      };
      if response.status() != http::StatusCode::NO_CONTENT {
        let bytes = response_bytes(response.into_body(), &request, MAX_RESPONSE).await;
        timeout(Duration::from_secs(180), write_line(&mut writer, &bytes)).await??;
      }
      Ok::<(), io::Error>(())
    };
    tokio::pin!(send);
    loop {
      tokio::select! {
        biased;
        result = &mut send => break result?,
        result = pipeline.receive(&mut stream, &approvals, true), if state.has_approvals() && pipeline.can_read_ahead() => result?,
      }
    }
  }
  writer.shutdown().await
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
