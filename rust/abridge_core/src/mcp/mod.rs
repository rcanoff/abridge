//! MCP JSON-RPC dispatch over authenticated HTTP POST /mcp.

mod cross_search;
mod instructions;
mod protocol;
mod tool_content;
mod trip;

use std::sync::Arc;
use std::time::Instant;

use axum::{
  Json,
  extract::State,
  http::StatusCode,
  response::{IntoResponse, Response},
};
use serde_json::Value;

use crate::{
  config::{ProviderConfig, ProviderRequest},
  providers::ProviderBridge,
  tools::{self, ToolDefinition},
  usage_audit::{EVENT_TOOL_CALL, UsageAuditStore},
};

#[derive(Clone)]
pub struct McpState {
  pub bearer_token: String,
  pub app_version: String,
  pub enabled_capabilities: Vec<String>,
  pub enabled_providers: Vec<ProviderConfig>,
  pub provider: Arc<dyn ProviderBridge>,
  pub audit_store: Arc<UsageAuditStore>,
  /// Mail accounts while any are configured.
  pub mail: Option<Arc<crate::mail::MailRuntime>>,
}

use protocol::{
  INVALID_REQUEST, JSONRPC_VERSION, METHOD_NOT_FOUND, PROTOCOL_VERSION, SERVER_NAME, json_rpc_error, json_rpc_result,
};

pub async fn handle_mcp(State(state): State<McpState>, body: axum::body::Bytes) -> Response {
  let parsed: Value = match serde_json::from_slice(&body) {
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
    "tools/list" => handle_tools_list(id, &state),
    // Provider calls block for as long as Apple frameworks take; run them on the blocking pool so
    // they never hold a runtime worker that other requests (`/health`, `initialize`) need.
    "tools/call" => {
      let params = parsed.get("params").cloned().unwrap_or(Value::Null);
      let state = state.clone();
      let call_id = id.clone();
      tokio::task::spawn_blocking(move || handle_tools_call(call_id, params, &state))
        .await
        .unwrap_or_else(|_| match id {
          Some(id) => tool_error_response(id, "provider_error", "provider call failed"),
          None => StatusCode::NO_CONTENT.into_response(),
        })
    }
    "notifications/initialized" => handle_notification_initialized(id),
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

  let listed = listed_tool_names(state);
  let result = serde_json::json!({
    "protocolVersion": PROTOCOL_VERSION,
    "capabilities": { "tools": {} },
    "serverInfo": {
      "name": SERVER_NAME,
      "title": "ABridge",
      "description": instructions::server_description(&listed),
      "version": state.app_version
    },
    "instructions": instructions::server_instructions(&listed)
  });

  state
    .audit_store
    .record_initialize(params["clientInfo"]["name"].as_str().unwrap_or_default());

  json_response(StatusCode::OK, json_rpc_result(id, result))
}

/// The tools `tools/list` advertises for this server's capabilities, providers, and mail accounts.
fn listed_tools(state: &McpState) -> Vec<&'static ToolDefinition> {
  let mut tools = tools::tools_for_capabilities(&state.enabled_capabilities);
  tools.retain(|tool| {
    (tool.name == tools::TOOL_SEARCH_ITEMS || provider_enabled(state, tool.provider))
      && (tool.provider != "mail" || state.mail.is_some())
  });
  tools.push(&tools::SKILL_GUIDE);
  tools
}

fn listed_tool_names(state: &McpState) -> Vec<&'static str> {
  listed_tools(state).into_iter().map(|tool| tool.name).collect()
}

fn handle_tools_list(id: Option<Value>, state: &McpState) -> Response {
  let Some(id) = id else {
    return StatusCode::NO_CONTENT.into_response();
  };

  let tools: Vec<Value> = listed_tools(state).into_iter().map(tool_descriptor).collect();

  json_response(
    StatusCode::OK,
    json_rpc_result(id, serde_json::json!({ "tools": tools })),
  )
}

fn handle_tools_call(id: Option<Value>, params: Value, state: &McpState) -> Response {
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

  if tool.name == tools::TOOL_SEARCH_ITEMS {
    if !tools::search_items_enabled(&state.enabled_capabilities) {
      record_tool_call(tool.name, false);
      return tool_error_response(
        id,
        "capability_disabled",
        "capability not enabled: notes.search, eventkit.reminders.search, eventkit.events.search, mail.search, or \
         messages.search",
      );
    }
  } else if tool.name != tools::TOOL_GET_SKILL_GUIDE
    && !capability_enabled(&state.enabled_capabilities, tool.capability)
  {
    record_tool_call(tool.name, false);
    return tool_error_response(
      id,
      "capability_disabled",
      &format!("capability not enabled: {}", tool.capability),
    );
  }

  if tool.provider != "abridge" && !provider_enabled(state, tool.provider) {
    record_tool_call(tool.name, false);
    return tool_error_response(
      id,
      "provider_disabled",
      &format!("provider not enabled: {}", tool.provider),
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

  let abridge_outcome = match tool.name {
    tools::TOOL_GET_SKILL_GUIDE => {
      let topic = arguments.get("topic").and_then(Value::as_str);
      let guide = instructions::skill_guide(&listed_tool_names(state), topic);
      Some(guide.map(|guide| serde_json::json!({ "guide": guide })))
    }
    tools::TOOL_SEARCH_ITEMS => Some(cross_search::search(
      &arguments,
      &state.enabled_capabilities,
      |name| provider_enabled(state, name),
      state.provider.as_ref(),
      None,
      None,
      state.mail.as_deref(),
    )),
    _ => None,
  };
  if let Some(outcome) = abridge_outcome {
    return match outcome {
      Ok(payload) => {
        record_tool_call(tool.name, true);
        json_response(
          StatusCode::OK,
          json_rpc_result(
            id,
            serde_json::json!({
              "content": [{ "type": "text", "text": payload.to_string() }],
              "isError": false
            }),
          ),
        )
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
    tools::TOOL_CALCULATE_ROUTE if has_waypoints => {
      Some(trip::legs(trip::LegKind::Route, &arguments, state.provider.as_ref()))
    }
    tools::TOOL_ESTIMATE_TRAVEL_TIME if has_waypoints => Some(trip::legs(
      trip::LegKind::TravelTime,
      &arguments,
      state.provider.as_ref(),
    )),
    tools::TOOL_OPEN_NAVIGATION => Some(trip::open_navigation(&arguments, state.provider.as_ref())),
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

  let attachment_vision = tool.operation == "get_attachment"
    && attachment_vision_allowed(&state.enabled_capabilities, provider_enabled(state, "vision"));

  if tool.provider == "notes" {
    let outcome = if tool.operation == "get_attachment" {
      crate::notes::get_attachment(&arguments, state.provider.as_ref(), attachment_vision)
    } else {
      crate::notes::call(tool.operation, &arguments)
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
      provider: Some(state.provider.as_ref()),
      // Names only when the caller may read contacts; the provider flag alone is always on from Swift.
      contacts: crate::messages::contact_names_allowed(
        &state.enabled_capabilities,
        provider_enabled(state, "contacts"),
      ),
      vision: attachment_vision,
    };
    let outcome = crate::messages::call(tool.operation, &arguments, &ctx);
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
    let outcome = match &state.mail {
      Some(mail) => crate::mail::tools::call(
        mail,
        tool.operation,
        &arguments,
        state.provider.as_ref(),
        attachment_vision,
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
    let payload = state.audit_store.usage_log_response(limit);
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
  let response = state.provider.call_provider(ProviderRequest {
    provider: tool.provider.into(),
    operation: prepared.operation.clone(),
    payload_json: prepared.payload_json.clone(),
  });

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

fn handle_notification_initialized(id: Option<Value>) -> Response {
  if id.is_none() {
    return StatusCode::NO_CONTENT.into_response();
  }

  json_response(
    StatusCode::OK,
    json_rpc_result(id.expect("id checked"), serde_json::json!({})),
  )
}

fn tool_descriptor(tool: &ToolDefinition) -> Value {
  serde_json::json!({
    "name": tool.name,
    "description": tool.description,
    "inputSchema": tools::input_schema(tool)
  })
}

fn parse_usage_log_limit(arguments: &Value) -> Option<usize> {
  arguments.get("limit").and_then(|value| match value {
    Value::Number(number) => number.as_u64().map(|limit| limit as usize),
    _ => None,
  })
}

fn capability_enabled(capabilities: &[String], capability: &str) -> bool {
  capabilities.iter().any(|enabled| enabled == capability)
}

/// Every attachment path, including automatic fallback and page reads, uses `recognize_text`.
pub(crate) fn attachment_vision_allowed(capabilities: &[String], vision_provider_enabled: bool) -> bool {
  vision_provider_enabled && capability_enabled(capabilities, crate::capabilities::VISION_TEXT)
}

fn provider_enabled(state: &McpState, provider: &str) -> bool {
  state
    .enabled_providers
    .iter()
    .any(|entry| entry.name == provider && entry.enabled)
}

fn tool_error_response(id: Value, code: &str, message: &str) -> Response {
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
  fn messages_attachment_ocr_needs_both_provider_and_text() {
    struct NoVision;
    impl ProviderBridge for NoVision {
      fn call_provider(&self, _: ProviderRequest) -> crate::ProviderResponse {
        panic!("no OCR without both grants")
      }
    }

    let store = test_sample_store();
    for (capability, provider) in [("vision.text", false), ("vision.barcodes", true)] {
      let ctx = Context {
        provider: Some(&NoVision),
        contacts: false,
        vision: attachment_vision_allowed(&["messages.read".into(), capability.into()], provider),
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
