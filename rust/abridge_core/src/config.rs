use std::collections::HashSet;

use crate::{capabilities, error::CoreError, mail::MailAccountConfig};

#[derive(Debug, Clone, uniffi::Record)]
pub struct ProviderConfig {
  pub name: String,
  pub enabled: bool,
}

/// An additional restriction, never a source of tool or account access.
#[derive(Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct BotApprovals {
  pub tool_names: Vec<String>,
  pub mail_account_tools: std::collections::HashMap<String, Vec<String>>,
}

/// One exact chat or folder the owner can grant in Settings. The title is a local label, never an identity.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AgentResourceChoice {
  pub id: String,
  pub title: String,
  /// Whether an agent limited to this selection can also send to it. False for a read-only chat and for folders.
  pub supports_selected_send: bool,
}

/// An exact grant for one credential. An absent resource scope means all and an empty one means none;
/// mail always requires an explicit grant.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct BotAccess {
  pub bot_id: String,
  pub bearer_token: String,
  pub tool_names: Vec<String>,
  pub reminder_list_ids: Option<Vec<String>>,
  pub calendar_ids: Option<Vec<String>>,
  /// Account identifier to exact MCP names. Each tool must also appear in `tool_names`.
  pub mail_account_tools: std::collections::HashMap<String, Vec<String>>,
  /// Sending text only needs Messages and Automation. File staging also needs the Attachments folder.
  #[uniffi(default = false)]
  pub can_send_message_files: bool,
  #[uniffi(default = None)]
  pub approvals: Option<BotApprovals>,
  #[uniffi(default = None)]
  pub chat_ids: Option<Vec<String>>,
  #[uniffi(default = None)]
  pub note_folder_ids: Option<Vec<String>>,
  #[uniffi(default = None)]
  pub contact_ids: Option<Vec<String>>,
}

impl std::fmt::Debug for BotAccess {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("BotAccess")
      .field("bot_id", &self.bot_id)
      .field("bearer_token", &"<redacted>")
      .field("tool_names", &self.tool_names)
      .finish_non_exhaustive()
  }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ServerConfig {
  pub host: String,
  pub port: u16,
  pub bots: Vec<BotAccess>,
  /// Host app marketing version (`CFBundleShortVersionString`), reported as MCP `serverInfo.version`.
  pub app_version: String,
  pub enabled_providers: Vec<ProviderConfig>,
  /// Coarse OS-filtered union. This is never sufficient to authorize a tool.
  pub enabled_capabilities: Vec<String>,
  /// Mail accounts; secrets arrive in zeroizing `MailSecret`s and never print through `Debug`.
  pub mail_accounts: Vec<MailAccountConfig>,
  /// Absolute directory holding one encrypted cache per mail account (`<identifier>.db`).
  pub mail_data_dir: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ProviderRequest {
  pub provider: String,
  pub operation: String,
  pub payload_json: String,
  #[uniffi(default = None)]
  pub reminder_list_ids: Option<Vec<String>>,
  #[uniffi(default = None)]
  pub calendar_ids: Option<Vec<String>>,
  /// Set by the server from the authenticated grant, never from tool arguments.
  #[uniffi(default = None)]
  pub contact_ids: Option<Vec<String>>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ProviderResponse {
  pub ok: bool,
  pub payload_json: String,
  pub error_json: Option<String>,
}

pub fn validate_config(config: &ServerConfig) -> Result<(), CoreError> {
  let host = config.host.trim();
  if host.is_empty() {
    return Err(CoreError::InvalidConfig {
      message: "host must not be blank".into(),
    });
  }

  if !is_loopback_host(host) {
    return Err(CoreError::InvalidConfig {
      message: "host must be loopback".into(),
    });
  }

  if config.port == 0 {
    return Err(CoreError::InvalidConfig {
      message: "port must not be 0".into(),
    });
  }

  let mut ids = HashSet::new();
  let mut tokens = HashSet::new();
  for bot in &config.bots {
    if bot.bot_id.trim().is_empty() || !ids.insert(&bot.bot_id) {
      return Err(CoreError::InvalidConfig {
        message: "agent identifiers must be nonempty and unique".into(),
      });
    }
    if bot.bearer_token.trim().is_empty() {
      return Err(CoreError::InvalidConfig {
        message: "bearer token must not be empty".into(),
      });
    }
    if bot.bearer_token.chars().any(char::is_whitespace) || !tokens.insert(&bot.bearer_token) {
      return Err(CoreError::InvalidConfig {
        message: "agent bearer tokens must be unique and contain no whitespace".into(),
      });
    }
  }

  if config.app_version.trim().is_empty() {
    return Err(CoreError::InvalidConfig {
      message: "app version must not be empty".into(),
    });
  }

  let mut seen_capabilities = HashSet::new();
  for capability in &config.enabled_capabilities {
    if !capabilities::is_valid_capability_id(capability) {
      return Err(CoreError::InvalidConfig {
        message: format!("invalid capability id: {capability}"),
      });
    }
    if !capabilities::is_allowed_in_v1(capability) {
      return Err(CoreError::InvalidConfig {
        message: format!("unsupported capability: {capability}"),
      });
    }
    if !seen_capabilities.insert(capability.clone()) {
      return Err(CoreError::InvalidConfig {
        message: format!("duplicate capability: {capability}"),
      });
    }
  }

  let mut seen = HashSet::new();
  for provider in &config.enabled_providers {
    let name = &provider.name;
    if name.trim().is_empty() {
      return Err(CoreError::InvalidConfig {
        message: "provider name must not be blank".into(),
      });
    }
    if !is_valid_provider_name(name) {
      return Err(CoreError::InvalidConfig {
        message: format!("invalid provider name: {name}"),
      });
    }
    if !seen.insert(name.clone()) {
      return Err(CoreError::InvalidConfig {
        message: format!("duplicate provider name: {name}"),
      });
    }
  }

  crate::mail::validate_mail_config(&config.mail_accounts, &config.mail_data_dir)
}

fn is_loopback_host(host: &str) -> bool {
  matches!(host, "127.0.0.1" | "localhost" | "::1")
}

fn is_valid_provider_name(name: &str) -> bool {
  !name.is_empty() && name == name.to_lowercase() && !name.chars().any(char::is_whitespace)
}
