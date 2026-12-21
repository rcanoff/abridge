//! In-memory client presence and the optional, bounded diagnostics log for one server handle.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_ENTRIES: usize = 1000;

pub const EVENT_TOOL_CALL: &str = "tool_call";
pub const EVENT_SERVER_START: &str = "server_start";
pub const EVENT_SERVER_STOP: &str = "server_stop";
pub const EVENT_PORT_BIND: &str = "port_bind";
pub const EVENT_MCP_INITIALIZE: &str = "mcp_initialize";
pub const EVENT_API_KEY_ROTATION: &str = "api_key_rotation";

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct UsageLogResponse {
  pub logging_enabled: bool,
  pub entries: Vec<UsageAuditEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record, serde::Serialize)]
pub struct UsageAuditEntry {
  pub timestamp_utc: String,
  pub event_type: String,
  pub tool_name: Option<String>,
  pub success: bool,
  pub duration_ms: Option<u64>,
  /// Local UI only. Diagnostics is filtered by identity before serialization.
  #[serde(skip)]
  #[uniffi(default = None)]
  pub bot_id: Option<String>,
}

/// Last authenticated initialize per bot and recognized client brand (or `unknown`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ClientHandshake {
  pub client_id: String,
  pub timestamp_utc: String,
  /// Sequence across all brands on this handle, independent of the wall clock and logging.
  pub count: u64,
  #[uniffi(default = None)]
  pub bot_id: Option<String>,
}

// Only these constants may leave the request. Client metadata can be arbitrary secret text.
fn client_id(name: &str) -> &'static str {
  const AGENTS: &[(&str, &[&str])] = &[
    ("claudeCode", &["claude-code", "claude code"]),
    ("codex", &["codex-mcp-client", "codex-cli", "codex_cli_rs"]),
    ("grok", &["grok-cli"]),
    ("pi", &["pi-coding-agent", "pi-mcp-adapter"]),
    ("omp", &["omp-coding-agent", "oh-my-pi"]),
    ("hermes", &["hermes-agent", "hermes agent"]),
    ("openClaw", &["openclaw-mcp-client"]),
    ("antigravity", &["agy"]),
  ];
  let name = name.trim();
  for &(id, aliases) in AGENTS {
    if name.eq_ignore_ascii_case(id) || aliases.iter().any(|alias| name.eq_ignore_ascii_case(alias)) {
      return id;
    }
  }
  "unknown"
}

struct AuditState {
  entries: VecDeque<UsageAuditEntry>,
  logging_enabled: bool,
  handshakes: Vec<ClientHandshake>,
}

impl AuditState {
  fn push(&mut self, entry: UsageAuditEntry) {
    if self.entries.len() >= MAX_ENTRIES {
      self.entries.pop_front();
    }
    self.entries.push_back(entry);
  }
}

pub struct UsageAuditStore {
  inner: Mutex<AuditState>,
}

impl Default for UsageAuditStore {
  fn default() -> Self {
    Self::new()
  }
}

impl UsageAuditStore {
  pub fn new() -> Self {
    Self {
      inner: Mutex::new(AuditState {
        entries: VecDeque::new(),
        logging_enabled: true,
        handshakes: Vec::new(),
      }),
    }
  }

  pub fn record(
    &self,
    event_type: &'static str,
    tool_name: Option<&'static str>,
    success: bool,
    duration_ms: Option<u64>,
    bot_id: Option<&str>,
  ) {
    let Ok(mut state) = self.inner.lock() else {
      tracing::warn!("usage audit store lock poisoned; skipping record");
      return;
    };
    if !state.logging_enabled {
      return;
    }

    state.push(UsageAuditEntry {
      timestamp_utc: utc_now_iso8601(),
      event_type: event_type.into(),
      tool_name: tool_name.map(str::to_owned),
      success,
      duration_ms,
      bot_id: bot_id.map(str::to_owned),
    });
  }

  pub fn record_initialize(&self, bot_id: &str, name: &str) {
    let id = client_id(name);
    let Ok(mut state) = self.inner.lock() else {
      tracing::warn!("usage audit store lock poisoned; skipping record");
      return;
    };

    let timestamp_utc = utc_now_iso8601();
    if state.logging_enabled {
      state.push(UsageAuditEntry {
        timestamp_utc: timestamp_utc.clone(),
        event_type: EVENT_MCP_INITIALIZE.into(),
        tool_name: None,
        success: true,
        duration_ms: None,
        bot_id: Some(bot_id.into()),
      });
    }
    // Unknown clients share one bucket per bot; a client cannot evict another bot's handshake.
    let clients = &mut state.handshakes;
    let count = clients.last().map_or(1, |last| last.count.saturating_add(1));
    clients.retain(|client| client.bot_id.as_deref() != Some(bot_id) || client.client_id != id);
    clients.push(ClientHandshake {
      client_id: id.into(),
      timestamp_utc,
      count,
      bot_id: Some(bot_id.into()),
    });
  }

  pub fn recent_client_handshakes(&self) -> Vec<ClientHandshake> {
    match self.inner.lock() {
      Ok(state) => state.handshakes.clone(),
      Err(_) => Vec::new(),
    }
  }

  pub fn clear_entries(&self) {
    if let Ok(mut state) = self.inner.lock() {
      state.entries.clear();
    }
  }

  pub fn entries(&self) -> Vec<UsageAuditEntry> {
    self.usage_log_response(None, None).entries
  }

  pub fn usage_log_response(&self, bot_id: Option<&str>, limit: Option<usize>) -> UsageLogResponse {
    let Ok(state) = self.inner.lock() else {
      return UsageLogResponse {
        logging_enabled: false,
        entries: Vec::new(),
      };
    };
    // Apply the limit after filtering, keeping the newest matching rows in chronological order.
    let mut entries: Vec<_> = state
      .entries
      .iter()
      .rev()
      .filter(|entry| bot_id.is_none() || entry.bot_id.as_deref() == bot_id)
      .take(limit.unwrap_or(MAX_ENTRIES))
      .cloned()
      .collect();
    entries.reverse();
    UsageLogResponse {
      logging_enabled: state.logging_enabled,
      entries,
    }
  }

  pub fn set_logging_enabled(&self, enabled: bool) {
    if let Ok(mut state) = self.inner.lock() {
      state.logging_enabled = enabled;
    }
  }

  pub fn logging_enabled(&self) -> bool {
    match self.inner.lock() {
      Ok(state) => state.logging_enabled,
      Err(_) => false,
    }
  }
}

fn utc_now_iso8601() -> String {
  let duration = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO);
  format_unix_timestamp_utc(duration.as_secs(), duration.subsec_millis())
}

fn format_unix_timestamp_utc(secs: u64, millis: u32) -> String {
  let days = secs / 86_400;
  let day_secs = secs % 86_400;
  let hours = day_secs / 3_600;
  let minutes = (day_secs % 3_600) / 60;
  let seconds = day_secs % 60;

  let Some(date) = crate::datetime::date_from_unix_days(days as i64) else {
    return "1970-01-01T00:00:00.000Z".to_string();
  };

  format!(
    "{:04}-{:02}-{:02}T{hours:02}:{minutes:02}:{seconds:02}.{millis:03}Z",
    date.year(),
    date.month(),
    date.day()
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn presence_accepts_only_known_client_names() {
    for (name, id) in [
      ("claude-code", "claudeCode"),
      ("codex-mcp-client", "codex"),
      ("Grok", "grok"),
      ("pi-coding-agent", "pi"),
      ("omp-coding-agent", "omp"),
      ("Hermes Agent", "hermes"),
      ("OpenClaw", "openClaw"),
      ("Antigravity", "antigravity"),
      ("", "unknown"),
      ("omp\nsecret", "unknown"),
      ("not-codex", "unknown"),
      ("pi-with-private-info", "unknown"),
    ] {
      assert_eq!(client_id(name), id);
    }
  }

  #[test]
  fn ring_buffer_drops_oldest_at_capacity() {
    let store = UsageAuditStore::new();
    for index in 0..MAX_ENTRIES {
      store.record(EVENT_TOOL_CALL, Some("my_tool"), true, Some(index as u64), None);
    }
    store.record("overflow", None, true, None, None);

    let entries = store.entries();
    assert_eq!(entries.len(), MAX_ENTRIES);
    assert_eq!(entries.first().expect("first").duration_ms, Some(1));
    assert_eq!(entries.last().expect("last").event_type, "overflow");
  }

  #[test]
  fn disabled_logging_skips_record() {
    let store = UsageAuditStore::new();
    store.set_logging_enabled(false);
    store.record(
      EVENT_TOOL_CALL,
      Some("eventkit_reminders_list_lists"),
      true,
      Some(12),
      None,
    );

    assert!(store.entries().is_empty());
    assert!(!store.logging_enabled());
  }

  #[test]
  fn serialized_json_has_no_sensitive_keys() {
    let store = UsageAuditStore::new();
    store.record(
      EVENT_TOOL_CALL,
      Some("eventkit_reminders_list_lists"),
      true,
      Some(42),
      None,
    );

    let entry = store.entries().into_iter().next().expect("entry");
    let json = serde_json::to_string(&entry).expect("serialize");
    let value: serde_json::Value = serde_json::from_str(&json).expect("parse");

    let object = value.as_object().expect("object");
    assert!(!object.contains_key("bearer"));
    assert!(!object.contains_key("token"));
    assert!(!object.contains_key("payload"));
    assert_eq!(object.get("event_type").and_then(|v| v.as_str()), Some(EVENT_TOOL_CALL));
    assert_eq!(
      object.get("tool_name").and_then(|v| v.as_str()),
      Some("eventkit_reminders_list_lists")
    );
  }

  #[test]
  fn logging_enabled_defaults_true() {
    let store = UsageAuditStore::new();
    assert!(store.logging_enabled());
  }

  #[test]
  fn record_tool_call_stores_fields() {
    let store = UsageAuditStore::new();
    store.record(EVENT_TOOL_CALL, Some("my_tool"), false, Some(99), None);

    let entry = store.entries().into_iter().next().expect("entry");
    assert_eq!(entry.event_type, EVENT_TOOL_CALL);
    assert_eq!(entry.tool_name.as_deref(), Some("my_tool"));
    assert!(!entry.success);
    assert_eq!(entry.duration_ms, Some(99));
    assert!(entry.timestamp_utc.ends_with('Z'));
  }

  #[test]
  fn usage_log_returns_most_recent_entries() {
    let store = UsageAuditStore::new();
    for index in 0..5 {
      store.record(EVENT_TOOL_CALL, Some("my_tool"), true, Some(index), None);
    }

    let limited = store.usage_log_response(None, Some(2)).entries;
    assert_eq!(limited.len(), 2);
    assert_eq!(limited[0].duration_ms, Some(3));
    assert_eq!(limited[1].duration_ms, Some(4));
    assert!(store.usage_log_response(None, Some(0)).entries.is_empty());
    assert_eq!(
      store.usage_log_response(None, Some(usize::MAX)).entries,
      store.entries()
    );
  }

  #[test]
  fn usage_log_response_reflects_logging_enabled_flag() {
    let store = UsageAuditStore::new();
    store.record(EVENT_SERVER_START, None, true, None, None);
    store.set_logging_enabled(false);

    let response = store.usage_log_response(None, None);
    assert!(!response.logging_enabled);
    assert_eq!(response.entries.len(), 1);
    assert_eq!(response.entries[0].event_type, EVENT_SERVER_START);
  }

  #[test]
  fn utc_timestamp_format() {
    let formatted = format_unix_timestamp_utc(1_751_097_600, 42);
    assert_eq!(formatted, "2025-06-28T08:00:00.042Z");
  }
}
