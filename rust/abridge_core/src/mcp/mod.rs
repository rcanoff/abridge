//! JSON-RPC dispatch for authenticated local HTTP and paired remote MCP clients.

mod access;
mod cross_search;
mod instructions;
#[cfg(test)]
mod native_scope_tests;
mod protocol;
mod tool_content;
mod trip;

use crate::approval::Deadline;
use std::sync::Arc;
use std::time::Instant;

use axum::{
  Extension, Json,
  http::StatusCode,
  response::{IntoResponse, Response},
};
use serde_json::Value;

use crate::{
  approval::{ActionApproval, Registry, Review},
  config::{BotAccess, ProviderRequest, ServerConfig},
  providers::{ProviderBridge, ScopedProvider},
  tools::{self, ToolDefinition},
  tunnel::TunnelTraffic,
  usage_audit::{EVENT_TOOL_CALL, UsageAuditStore},
};

/// Response extension on a successful general guide, so the stream that writes it can observe delivery.
#[derive(Clone)]
pub(crate) struct GuideReply;

/// One immutable state per credential. The shared union and the key are not available during dispatch.
pub struct McpState {
  bot_id: String,
  app_version: String,
  access: access::Access,
  provider: ScopedProvider,
  owner: Option<Arc<dyn crate::ApprovalBridge>>,
  audit_store: Arc<UsageAuditStore>,
  vision_text: bool,
  pub(crate) approvals: Registry,
}

impl McpState {
  pub(crate) fn bot_id(&self) -> &str {
    &self.bot_id
  }

  pub(crate) fn has_approvals(&self) -> bool {
    self.access.approvals.is_some()
  }

  pub fn new(
    bot: &BotAccess,
    config: &ServerConfig,
    bridge: Arc<dyn ProviderBridge>,
    owner: Option<Arc<dyn crate::ApprovalBridge>>,
    audit_store: Arc<UsageAuditStore>,
    mail: Option<&Arc<crate::mail::MailRuntime>>,
  ) -> Self {
    let access = access::Access::new(bot, config, mail.map(Arc::as_ref));
    let vision_text = attachment_vision_allowed(
      &config.enabled_capabilities,
      access.listed.contains(&tools::TOOL_RECOGNIZE_TEXT),
    );
    Self {
      bot_id: bot.bot_id.clone(),
      app_version: config.app_version.clone(),
      access,
      owner,
      provider: ScopedProvider {
        bridge,
        reminder_list_ids: bot.reminder_list_ids.clone(),
        calendar_ids: bot.calendar_ids.clone(),
        contact_ids: bot.contact_ids.clone(),
      },
      audit_store,
      vision_text,
      approvals: Registry::inactive(),
    }
  }
}

use protocol::{
  INVALID_REQUEST, JSONRPC_VERSION, METHOD_NOT_FOUND, PROTOCOL_VERSION, SERVER_NAME, json_rpc_error, json_rpc_result,
};

pub(crate) async fn handle_mcp(
  Extension(state): Extension<Arc<McpState>>,
  traffic: Option<Extension<Arc<TunnelTraffic>>>,
  body: axum::body::Bytes,
) -> Response {
  dispatch_request(
    state,
    &body,
    traffic.map(|Extension(value)| value),
    None,
    Deadline::new(),
  )
  .await
}

pub(crate) async fn dispatch(state: Arc<McpState>, body: &[u8], stream: &Registry, deadline: Deadline) -> Response {
  dispatch_request(state, body, None, Some(stream), deadline).await
}

async fn dispatch_request(
  state: Arc<McpState>,
  body: &[u8],
  traffic: Option<Arc<TunnelTraffic>>,
  stream: Option<&Registry>,
  deadline: Deadline,
) -> Response {
  // HTTP authentication precedes body extraction. The connection or agent may have been
  // revoked in the meantime, even when the requested tool never asks for approval.
  let transport = stream.or_else(|| traffic.as_ref().map(|lease| &lease.approvals));
  if state.approvals.is_retired() || transport.is_some_and(Registry::is_retired) {
    return StatusCode::UNAUTHORIZED.into_response();
  }

  let parsed: Value = match serde_json::from_slice(body) {
    Ok(value) => value,
    Err(_) => {
      return json_response(
        StatusCode::OK,
        json_rpc_error(None, INVALID_REQUEST, "invalid JSON-RPC request"),
      );
    }
  };

  let method = parsed.get("method").and_then(Value::as_str);
  let id = parsed.get("id").cloned();

  let Some(method) = method else {
    return json_response(StatusCode::OK, json_rpc_error(id, INVALID_REQUEST, "missing method"));
  };

  if parsed.get("jsonrpc").and_then(Value::as_str) != Some(JSONRPC_VERSION) {
    return json_response(
      StatusCode::OK,
      json_rpc_error(id, INVALID_REQUEST, "invalid jsonrpc version"),
    );
  }

  match method {
    "initialize" => handle_initialize(id, &parsed["params"], &state),
    "tools/list" => {
      if id.is_some()
        && let Some(traffic) = traffic
      {
        traffic.listed();
      }
      handle_tools_list(id, &state)
    }
    // Provider calls block for as long as Apple frameworks take; run them on the blocking pool so
    // they never hold a runtime worker that other requests (`/health`, `initialize`) need.
    "tools/call" => {
      let params = parsed.get("params").cloned().unwrap_or(Value::Null);
      let call_id = id.clone();
      let pending = if state.has_approvals() {
        id.as_ref()
          .zip(params.get("name").and_then(Value::as_str).and_then(tools::resolve_tool))
          .map(|(id, tool)| {
            state
              .approvals
              .register(state.bot_id(), tool.name, id, transport, deadline)
          })
      } else {
        None
      };
      let ticket = pending.as_ref().map(|guard| guard.0.clone());
      let scope = transport.cloned();
      tokio::task::spawn_blocking(move || {
        if state.approvals.is_retired() || scope.as_ref().is_some_and(Registry::is_retired) {
          return StatusCode::UNAUTHORIZED.into_response();
        }
        handle_tools_call(call_id, params, &state, traffic.as_deref(), ticket.as_ref())
      })
      .await
      .unwrap_or_else(|_| match id {
        Some(id) => tool_error_response(id, "provider_error", "provider call failed"),
        None => StatusCode::NO_CONTENT.into_response(),
      })
    }
    "notifications/cancelled" if id.is_none() => {
      if let Some(target) = parsed.pointer("/params/requestId") {
        transport
          .unwrap_or(&state.approvals)
          .cancel(target, transport.is_none());
      }
      StatusCode::NO_CONTENT.into_response()
    }
    "ping" | "notifications/initialized" => empty_result(id),
    _ if id.is_none() => StatusCode::NO_CONTENT.into_response(),
    _ => json_response(StatusCode::OK, json_rpc_error(id, METHOD_NOT_FOUND, "method not found")),
  }
}

fn handle_initialize(id: Option<Value>, params: &Value, state: &McpState) -> Response {
  let Some(id) = id else {
    return StatusCode::NO_CONTENT.into_response();
  };
  if !(id.is_string() || id.is_i64() || id.is_u64()) {
    return json_response(
      StatusCode::OK,
      json_rpc_error(None, INVALID_REQUEST, "invalid request id"),
    );
  }
  if !params.is_null() && !params.is_object() {
    return json_response(
      StatusCode::OK,
      json_rpc_error(Some(id), INVALID_REQUEST, "invalid initialize params"),
    );
  }

  let result = serde_json::json!({
    "protocolVersion": PROTOCOL_VERSION,
    "capabilities": { "tools": {} },
    "serverInfo": {
      "name": SERVER_NAME,
      "title": "ABridge",
      "description": instructions::server_description(&state.access.listed),
      "version": state.app_version
    },
    "instructions": instructions::server_instructions(&state.access.listed)
  });

  state
    .audit_store
    .record_initialize(&state.bot_id, params["clientInfo"]["name"].as_str().unwrap_or_default());

  json_response(StatusCode::OK, json_rpc_result(id, result))
}

fn handle_tools_list(id: Option<Value>, state: &McpState) -> Response {
  let Some(id) = id else {
    return StatusCode::NO_CONTENT.into_response();
  };

  let tools: Vec<Value> = state
    .access
    .listed
    .iter()
    .filter_map(|name| tools::resolve_tool(name))
    .map(|tool| tool_descriptor(tool, &state.access))
    .collect();

  json_response(
    StatusCode::OK,
    json_rpc_result(id, serde_json::json!({ "tools": tools })),
  )
}

fn handle_tools_call(
  id: Option<Value>,
  params: Value,
  state: &McpState,
  traffic: Option<&TunnelTraffic>,
  ticket: Option<&Arc<ActionApproval>>,
) -> Response {
  let started = Instant::now();

  let Some(id) = id else {
    return StatusCode::NO_CONTENT.into_response();
  };

  let record_tool_call = |tool_name: &'static str, success: bool| {
    state.audit_store.record(
      EVENT_TOOL_CALL,
      Some(tool_name),
      success,
      Some(started.elapsed().as_millis() as u64),
      Some(&state.bot_id),
    );
  };

  let Some(name) = params.get("name").and_then(Value::as_str) else {
    record_tool_call("<missing>", false);
    return tool_error_response(id, "invalid_params", "missing tool name");
  };

  let Some(tool) = tools::resolve_tool(name) else {
    record_tool_call("<unknown>", false);
    return tool_error_response(id, "unknown_tool", &format!("unknown tool: {name}"));
  };

  if !state.access.listed.contains(&tool.name) {
    record_tool_call(tool.name, false);
    if state.access.disabled_provider.contains(&tool.name) {
      return tool_error_response(
        id,
        "provider_disabled",
        &format!("provider not enabled: {}", tool.provider),
      );
    }
    if state.access.mail_unavailable.contains(&tool.name) {
      let error = crate::mail::MailError::no_accounts();
      return tool_error_response(id, error.code, &error.message);
    }
    return tool_error_response(
      id,
      "capability_disabled",
      "tool not enabled for this agent; nothing was changed or sent",
    );
  }

  let arguments = params
    .get("arguments")
    .cloned()
    .unwrap_or_else(|| serde_json::json!({}));

  // Loose-argument coercion, the advertised inputSchema, then typed normalization, before any provider hop.
  let arguments = match crate::typed_args::prepare_tool_arguments(tool, arguments) {
    Ok(value) => value,
    Err(message) => {
      record_tool_call(tool.name, false);
      return tool_error_response(id, "invalid_arguments", &message);
    }
  };
  if !state.access.allows_arguments(tool, &arguments) {
    record_tool_call(tool.name, false);
    return tool_error_response(
      id,
      "capability_disabled",
      "these arguments require additional agent access; nothing was changed or sent",
    );
  }

  let review = if let Some(policy) = state.access.review_policy(tool, &arguments) {
    let (Some(ticket), Some(bridge)) = (ticket, state.owner.as_deref()) else {
      record_tool_call(tool.name, false);
      return tool_error_response(
        id,
        "approval_cancelled",
        "Approval unavailable. Nothing was changed or sent.",
      );
    };
    Some(Review { ticket, bridge, policy })
  } else {
    None
  };

  let abridge_outcome = match tool.name {
    tools::TOOL_GET_SKILL_GUIDE => {
      let topic = arguments.get("topic").and_then(Value::as_str);
      let guide = instructions::skill_guide(&state.access.listed, topic);
      Some(guide.map(|guide| serde_json::json!({ "guide": guide })))
    }
    tools::TOOL_SEARCH_ITEMS => Some(cross_search::search(
      &arguments,
      &state.access.listed,
      &state.provider,
      cross_search::NativeStores {
        note_folder_ids: state.access.note_folder_ids.as_deref(),
        chat_ids: state.access.chat_ids.as_deref(),
        ..Default::default()
      },
      state.access.mail.get(tools::TOOL_MAIL_SEARCH_MESSAGES),
    )),
    _ => None,
  };
  if let Some(outcome) = abridge_outcome {
    return match outcome {
      Ok(payload) => {
        if tool.name == tools::TOOL_GET_SKILL_GUIDE
          && let Some(traffic) = traffic
        {
          traffic.verified();
        }
        record_tool_call(tool.name, true);
        let mut response = json_response(
          StatusCode::OK,
          json_rpc_result(
            id,
            serde_json::json!({
              "content": [{ "type": "text", "text": payload.to_string() }],
              "isError": false
            }),
          ),
        );
        if tool.name == tools::TOOL_GET_SKILL_GUIDE && arguments.get("topic").is_none() {
          response.extensions_mut().insert(GuideReply);
        }
        response
      }
      Err(message) => {
        record_tool_call(tool.name, false);
        tool_error_response(id, "invalid_arguments", &message)
      }
    };
  }

  let has_waypoints = arguments
    .get("waypoints")
    .and_then(Value::as_array)
    .is_some_and(|waypoints| !waypoints.is_empty());
  let trip_outcome = match tool.name {
    tools::TOOL_CALCULATE_ROUTE if has_waypoints => Some(trip::legs(trip::LegKind::Route, &arguments, &state.provider)),
    tools::TOOL_ESTIMATE_TRAVEL_TIME if has_waypoints => {
      Some(trip::legs(trip::LegKind::TravelTime, &arguments, &state.provider))
    }
    tools::TOOL_OPEN_NAVIGATION => Some(trip::open_navigation(&arguments, &state.provider, review)),
    _ => None,
  };
  if let Some(outcome) = trip_outcome {
    record_tool_call(tool.name, outcome.is_ok());
    let (is_error, text) = match outcome {
      Ok(payload) => (false, payload.to_string()),
      Err(error_json) => (true, error_json),
    };
    return json_response(
      StatusCode::OK,
      json_rpc_result(
        id,
        serde_json::json!({
          "content": [{ "type": "text", "text": text }],
          "isError": is_error
        }),
      ),
    );
  }

  let attachment_vision = tool.operation == "get_attachment" && state.vision_text;

  if tool.provider == "notes" {
    let folders = state.access.note_folder_ids.as_deref();
    let outcome = if tool.operation == "get_attachment" {
      crate::notes::get_attachment(&arguments, &state.provider, attachment_vision, folders)
    } else {
      crate::notes::call(tool.operation, &arguments, review, folders)
    };
    record_tool_call(tool.name, outcome.is_ok());
    let (is_error, content) = tool_content::content(outcome.map_err(|error| error.json_text()));
    return json_response(
      StatusCode::OK,
      json_rpc_result(
        id,
        serde_json::json!({
          "content": content,
          "isError": is_error
        }),
      ),
    );
  }

  if tool.provider == "messages" {
    let ctx = crate::messages::Context {
      provider: Some(&state.provider),
      contacts: crate::messages::contact_names_allowed(&state.access.listed),
      vision: attachment_vision,
      read_attachments: state.access.listed.contains(&tools::TOOL_MESSAGES_GET_ATTACHMENT),
      chat_ids: state.access.chat_ids.as_deref(),
    };
    let outcome = crate::messages::call(tool.operation, &arguments, &ctx, review);
    record_tool_call(tool.name, outcome.is_ok());
    let (is_error, content) = tool_content::content(outcome.map_err(|error| error.json_text()));
    return json_response(
      StatusCode::OK,
      json_rpc_result(
        id,
        serde_json::json!({
          "content": content,
          "isError": is_error
        }),
      ),
    );
  }

  if tool.provider == "mail" {
    let outcome = match state.access.mail.get(tool.name) {
      Some(mail) => crate::mail::tools::call(
        mail,
        tool.operation,
        &arguments,
        &state.provider,
        attachment_vision,
        review,
      )
      .map_err(|error| error.json_text()),
      None => Err(crate::mail::MailError::no_accounts().json_text()),
    };
    record_tool_call(tool.name, outcome.is_ok());
    let (is_error, content) = tool_content::content(outcome);
    return json_response(
      StatusCode::OK,
      json_rpc_result(
        id,
        serde_json::json!({
          "content": content,
          "isError": is_error
        }),
      ),
    );
  }

  if tool.name == tools::TOOL_GET_USAGE_LOG {
    let limit = parse_usage_log_limit(&arguments);
    record_tool_call(tool.name, true);
    let payload = state.audit_store.usage_log_response(Some(&state.bot_id), limit);
    let payload_json = match serde_json::to_value(&payload) {
      Ok(value) => match serde_json::to_string(&crate::agent_shape::shape_usage_log(&value)) {
        Ok(json) => json,
        Err(_) => {
          return tool_error_response(id, "serialization_error", "failed to serialize usage log");
        }
      },
      Err(_) => {
        return tool_error_response(id, "serialization_error", "failed to serialize usage log");
      }
    };
    return json_response(
      StatusCode::OK,
      json_rpc_result(
        id,
        serde_json::json!({
          "content": [{ "type": "text", "text": payload_json }],
          "isError": false
        }),
      ),
    );
  }

  let prepared = crate::agent_shape::prepare(tool, &arguments);
  let request = ProviderRequest {
    provider: tool.provider.into(),
    operation: prepared.operation.clone(),
    payload_json: prepared.payload_json.clone(),
    reminder_list_ids: None,
    calendar_ids: None,
    contact_ids: None,
  };
  let response = match review {
    Some(review) => match review.ticket.admit() {
      Ok(_slot) => review
        .bridge
        .call_with_approval(state.provider.scoped(request), review.ticket.clone()),
      Err(reason) => {
        record_tool_call(tool.name, false);
        return tool_error_response(id, reason.code(), reason.message());
      }
    },
    None => state.provider.call_provider(request),
  };

  record_tool_call(tool.name, response.ok);

  if response.ok {
    let shaped = crate::agent_shape::shape(tool.name, &prepared, &response.payload_json);
    let mut content = vec![serde_json::json!({ "type": "text", "text": shaped.text })];
    content.extend(shaped.images);
    json_response(
      StatusCode::OK,
      json_rpc_result(
        id,
        serde_json::json!({
          "content": content,
          "isError": false
        }),
      ),
    )
  } else {
    let error_text = response.error_json.unwrap_or_else(|| {
      serde_json::json!({ "code": "provider_error", "message": "provider call failed" }).to_string()
    });
    json_response(
      StatusCode::OK,
      json_rpc_result(
        id,
        serde_json::json!({
          "content": [{ "type": "text", "text": error_text }],
          "isError": true
        }),
      ),
    )
  }
}

fn empty_result(id: Option<Value>) -> Response {
  match id {
    Some(id) => json_response(StatusCode::OK, json_rpc_result(id, serde_json::json!({}))),
    None => StatusCode::NO_CONTENT.into_response(),
  }
}

fn tool_descriptor(tool: &ToolDefinition, access: &access::Access) -> Value {
  serde_json::json!({
    "name": tool.name,
    "description": tool.description,
    "inputSchema": access.schema(tool)
  })
}

fn parse_usage_log_limit(arguments: &Value) -> Option<usize> {
  arguments.get("limit").and_then(|value| match value {
    Value::Number(number) => number.as_u64().map(|limit| limit as usize),
    _ => None,
  })
}

/// Every attachment path, including automatic fallback and page reads, uses `recognize_text`.
pub(crate) fn attachment_vision_allowed(capabilities: &[String], recognize_text_listed: bool) -> bool {
  recognize_text_listed
    && capabilities
      .iter()
      .any(|enabled| enabled == crate::capabilities::VISION_TEXT)
}

pub(crate) fn tool_error_response(id: Value, code: &str, message: &str) -> Response {
  let text = serde_json::json!({ "code": code, "message": message }).to_string();
  json_response(
    StatusCode::OK,
    json_rpc_result(
      id,
      serde_json::json!({
        "content": [{ "type": "text", "text": text }],
        "isError": true
      }),
    ),
  )
}

fn json_response(status: StatusCode, body: Value) -> Response {
  (status, Json(body)).into_response()
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::messages::{Context, call_with_store, test_sample_store};
  use serde_json::json;

  #[test]
  fn queued_non_ask_work_checks_both_scopes_again_before_dispatch() {
    struct Unexpected;
    impl ProviderBridge for Unexpected {
      fn call_provider(&self, _: ProviderRequest) -> crate::ProviderResponse {
        panic!("no provider work after retirement")
      }
    }

    let runtime = tokio::runtime::Builder::new_current_thread()
      .max_blocking_threads(1)
      .build()
      .unwrap();
    let config = ServerConfig {
      host: "127.0.0.1".into(),
      port: 3020,
      bots: vec![],
      app_version: "test".into(),
      enabled_providers: vec![crate::ProviderConfig {
        name: "eventkit".into(),
        enabled: true,
      }],
      enabled_capabilities: vec!["eventkit.reminders.read".into()],
      mail_accounts: vec![],
      mail_data_dir: String::new(),
    };
    let list = "eventkit_reminders_list_lists";
    let bot = BotAccess {
      bot_id: "reader".into(),
      bearer_token: "test".into(),
      tool_names: vec![list.into()],
      reminder_list_ids: None,
      calendar_ids: None,
      mail_account_tools: Default::default(),
      can_send_message_files: false,
      approvals: None,
      chat_ids: None,
      note_folder_ids: None,
      contact_ids: None,
    };
    let body = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":list,"arguments":{}}}).to_string();
    for retire_stream in [true, false] {
      let state = Arc::new(McpState::new(
        &bot,
        &config,
        Arc::new(Unexpected),
        None,
        Arc::new(UsageAuditStore::new()),
        None,
      ));
      state.approvals.activate();
      let stream = Registry::default();
      runtime.block_on(async {
        let (release, blocker) = std::sync::mpsc::channel();
        let blocked = tokio::task::spawn_blocking(move || blocker.recv());
        let mut call = std::pin::pin!(dispatch(state.clone(), body.as_bytes(), &stream, Deadline::new()));
        std::future::poll_fn(|cx| {
          assert!(call.as_mut().poll(cx).is_pending());
          std::task::Poll::Ready(())
        })
        .await;
        if retire_stream {
          stream.retire();
        } else {
          state.approvals.retire();
        }
        release.send(()).unwrap();
        blocked.await.unwrap().unwrap();
        assert_eq!(call.await.status(), StatusCode::UNAUTHORIZED);
      });
    }
  }

  #[test]
  fn messages_attachment_ocr_needs_this_bots_text_tool_and_provider() {
    struct NoVision;
    impl ProviderBridge for NoVision {
      fn call_provider(&self, _: ProviderRequest) -> crate::ProviderResponse {
        panic!("no OCR without both grants")
      }
    }

    let store = test_sample_store();
    for (capability, provider, grant) in [
      ("vision.text", false, tools::TOOL_RECOGNIZE_TEXT),
      ("vision.barcodes", true, tools::TOOL_RECOGNIZE_TEXT),
      ("vision.text", true, tools::TOOL_DETECT_BARCODES),
    ] {
      let bot = BotAccess {
        bot_id: "reader".into(),
        bearer_token: "test".into(),
        tool_names: vec![tools::TOOL_MESSAGES_GET_ATTACHMENT.into(), grant.into()],
        reminder_list_ids: None,
        calendar_ids: None,
        mail_account_tools: Default::default(),
        can_send_message_files: false,
        approvals: None,
        chat_ids: None,
        note_folder_ids: None,
        contact_ids: None,
      };
      let config = ServerConfig {
        host: "127.0.0.1".into(),
        port: 3020,
        bots: vec![],
        app_version: "test".into(),
        enabled_providers: vec![
          crate::ProviderConfig {
            name: "vision".into(),
            enabled: provider,
          },
          crate::ProviderConfig {
            name: "messages".into(),
            enabled: true,
          },
        ],
        enabled_capabilities: vec!["messages.read".into(), capability.into()],
        mail_accounts: vec![],
        mail_data_dir: String::new(),
      };
      let state = McpState::new(
        &bot,
        &config,
        Arc::new(NoVision),
        None,
        Arc::new(UsageAuditStore::new()),
        None,
      );
      let ctx = Context {
        provider: Some(&state.provider),
        contacts: false,
        vision: state.vision_text,
        read_attachments: true,
        chat_ids: state.access.chat_ids.as_deref(),
      };
      let read = |args: Value| call_with_store(&store.path, "get_attachment", &args, &ctx);
      for args in [
        json!({ "attachment_identifier": "A-PHOTO", "text_source": "vision" }),
        json!({ "attachment_identifier": "A-PHOTO", "page": 1 }),
      ] {
        assert_eq!(read(args).unwrap_err().code, "vision_unavailable");
      }
      let automatic = read(json!({ "attachment_identifier": "A-PHOTO" })).unwrap();
      assert!(automatic.payload.get("text_source").is_none());
    }
  }
}
