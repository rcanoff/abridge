use std::{
  collections::VecDeque,
  io,
  sync::{
    Arc, Weak,
    atomic::{AtomicBool, Ordering},
  },
  time::Duration,
};

use abridge_remote::{MAX_REQUEST, MAX_RESPONSE, continue_line, write_line};
use axum::{
  Json,
  body::{Bytes, to_bytes},
  response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use tailcat_rust::{Listener, Server};
use tokio::{
  io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
  sync::oneshot,
  task::JoinSet,
  time::timeout,
};

use super::admission::Admission;
use crate::approval::{Deadline, Refusal, Registry};
use crate::mcp::{self, GuideReply, McpState};

/// One connection's approvals. Every way a serving task can end, even before its first poll,
/// drops this and permanently closes them.
#[derive(Default)]
pub(super) struct StreamScope(Arc<Registry>);

impl StreamScope {
  pub fn downgrade(&self) -> Weak<Registry> {
    Arc::downgrade(&self.0)
  }
}

impl Drop for StreamScope {
  fn drop(&mut self) {
    self.0.retire();
  }
}

pub(super) async fn accept(
  server: &Server,
  mut listener: Listener,
  mut admission: Admission,
  mut stopped: oneshot::Receiver<()>,
) {
  let mut streams = JoinSet::new();
  loop {
    tokio::select! {
      biased;
      _ = &mut stopped => break,
      changed = admission.changed() => {
        if changed.is_err() {
          break;
        }
        let applied = tokio::select! {
          biased;
          _ = &mut stopped => break,
          applied = admission.apply(server) => applied,
        };
        if applied.is_err() {
          break;
        }
      }
      _ = streams.join_next(), if !streams.is_empty() => {},
      incoming = listener.accept() => {
        let Ok(stream) = incoming else { break };
        // Tailcat authenticates this key. No request parameters, headers or URLs can switch credentials.
        admission.admit(stream.peer_key(), stream, &mut streams);
      }
    }
  }
  drop(admission);
  streams.shutdown().await;
}

// Match the connector's in-flight limit. Read ahead only while an approval could be pending:
// a sequential dispatch must not hide a cancellation or a FIN behind the owner's decision.
#[derive(Default)]
struct Pipeline {
  queued: VecDeque<(Vec<u8>, Deadline, Option<Value>)>,
  partial: Vec<u8>,
  busy: Vec<u8>,
  closed: bool,
}

impl Pipeline {
  // Keep the accepted work bounded. Continue reading the stream even at that limit: the next
  // frame might cancel the current decision or the client might close its write half.
  fn full(&self, incoming: usize) -> bool {
    self.queued.len() >= 32
      || self.queued.iter().map(|(bytes, _, _)| bytes.len()).sum::<usize>() + incoming > 2 * MAX_REQUEST
  }

  async fn receive(
    &mut self,
    stream: &mut BufReader<impl AsyncRead + Unpin>,
    approvals: &Registry,
    ahead: bool,
  ) -> io::Result<()> {
    if self.partial.is_empty() && stream.fill_buf().await?.is_empty() {
      self.closed = true;
      approvals.retire();
      return Ok(());
    }
    timeout(
      Duration::from_secs(60),
      continue_line(stream, &mut self.partial, MAX_REQUEST),
    )
    .await??;
    let frame = std::mem::take(&mut self.partial);
    let rpc = if ahead {
      serde_json::from_slice::<Value>(&frame).ok()
    } else {
      None
    };
    if let Some(rpc) = &rpc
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
    } else if ahead && self.full(frame.len()) {
      // Only a request gets a response. An overflowing notification must not run a tool.
      if let Some(id) = rpc.as_ref().and_then(|call| call.get("id")) {
        if !self.busy.is_empty() {
          self.busy.push(b'\n');
        }
        serde_json::to_writer(
          &mut self.busy,
          &json!({"jsonrpc":"2.0", "id":id,
          "error":{"code":-32003,"message":"Too many outstanding requests. This request was not run."}}),
        )?;
      }
    } else {
      self.queued.push_back((frame, Deadline::new(), None));
    }
    Ok(())
  }
}

#[cfg(test)]
pub(super) async fn serve(stream: impl AsyncRead + AsyncWrite + Unpin, state: Arc<McpState>) -> io::Result<()> {
  serve_scoped(stream, state, StreamScope::default(), Arc::default()).await
}

/// `guide_written` turns true once a general guide reply has been written in full to this stream.
pub(super) async fn serve_scoped(
  stream: impl AsyncRead + AsyncWrite + Unpin,
  state: Arc<McpState>,
  scope: StreamScope,
  guide_written: Arc<AtomicBool>,
) -> io::Result<()> {
  let (reader, mut writer) = tokio::io::split(stream);
  let mut stream = BufReader::new(reader);
  let mut pipeline = Pipeline::default();
  let approvals = &*scope.0;
  loop {
    let Some((request, deadline, cancelled)) = pipeline.queued.pop_front() else {
      if pipeline.closed {
        break;
      }
      pipeline.receive(&mut stream, approvals, false).await?;
      continue;
    };
    // Only the approval path reads ahead, so only there can work still be queued after the client
    // closed its half. The retired scope refuses queued tool calls. Other methods reach no provider
    // and still get their answers.
    let answers_only = (pipeline.closed && !is_tool_call(&request)).then(Registry::inactive);
    let dispatch = async {
      let mut response = if let Some(id) = cancelled {
        mcp::tool_error_response(id, Refusal::Cancelled.code(), Refusal::Cancelled.message())
      } else {
        let scope = answers_only.as_ref().unwrap_or(approvals);
        mcp::dispatch(Arc::clone(&state), &request, scope, deadline).await
      };
      if response.status() == http::StatusCode::UNAUTHORIZED {
        response = refused_response(&request);
      }
      if response.status() == http::StatusCode::NO_CONTENT {
        None
      } else {
        Some(response_bytes(response, &request, MAX_RESPONSE).await)
      }
    };
    tokio::pin!(dispatch);
    let mut pending = true;
    let mut reply = None;
    // A capacity error can be sent while the Mac owner is deciding. Pin each complete write
    // across incoming frames so a short write can never corrupt or duplicate a reply.
    // Carry excess replies into the next dispatch. Waiting for the busy backlog to empty
    // would let a continuously refilling client starve calls we have already accepted.
    while pending || reply.is_some() || (pipeline.queued.is_empty() && !pipeline.busy.is_empty()) {
      let frame = reply
        .take()
        .or_else(|| (!pipeline.busy.is_empty()).then(|| (Bytes::from(std::mem::take(&mut pipeline.busy)), false)));
      let (line, is_guide) = frame
        .as_ref()
        .map_or((&[][..], false), |(bytes, guide)| (&bytes[..], *guide));
      let write = timeout(Duration::from_secs(180), write_line(&mut writer, line));
      tokio::pin!(write);
      loop {
        // Only a peer that also stopped draining capacity errors can fill this *output* budget.
        // Disarm before pausing reads. Do not lose accepted replies or tear down the connection.
        let stalled = frame.is_some() && pipeline.busy.len() >= MAX_REQUEST;
        if stalled && pending {
          approvals.close();
        }
        tokio::select! {
          biased;
          result = &mut write, if frame.is_some() => {
            result??;
            if is_guide {
              guide_written.store(true, Ordering::Relaxed);
            }
            break;
          }
          result = &mut dispatch, if pending => { reply = result; pending = false; }
          result = pipeline.receive(&mut stream, approvals, true), if state.has_approvals() && !pipeline.closed && !stalled => result?,
        }
        if frame.is_none() {
          break;
        }
      }
    }
    approvals.activate();
  }
  writer.shutdown().await
}

fn is_tool_call(request: &[u8]) -> bool {
  serde_json::from_slice::<Value>(request).is_ok_and(|rpc| rpc["method"] == "tools/call")
}

/// A retired scope refuses work before it reaches a provider, with a bodiless HTTP status. A stream
/// needs a frame that names the request. The request is parsed again only on this exceptional path.
fn refused_response(request: &[u8]) -> Response {
  let mut rpc = serde_json::from_slice::<Value>(request).unwrap_or_default();
  let Some(id) = rpc.get_mut("id").map(Value::take) else {
    return http::StatusCode::NO_CONTENT.into_response();
  };
  if rpc["method"] == "tools/call" {
    return mcp::tool_error_response(id, Refusal::Cancelled.code(), Refusal::Cancelled.message());
  }
  Json(json!({
    "jsonrpc": "2.0",
    "id": id,
    "error": { "code": -32004, "message": "Access ended on the server Mac. This request was not run." }
  }))
  .into_response()
}

/// The reply's bytes, and whether they are a complete general guide.
pub(super) async fn response_bytes(response: Response, request: &[u8], limit: usize) -> (Bytes, bool) {
  let is_guide = response.extensions().get::<GuideReply>().is_some();
  match to_bytes(response.into_body(), limit).await {
    Ok(bytes) => (bytes, is_guide),
    Err(_) => {
      // Re-read the ID only on this exceptional path. Closing without a response could prompt a duplicate send.
      let id = serde_json::from_slice::<Value>(request)
        .ok()
        .and_then(|mut rpc| rpc.get_mut("id").map(Value::take));
      let error = json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": -32001, "message": "Response too large. The operation may have completed; check before retrying." }
      });
      (error.to_string().into(), false)
    }
  }
}
