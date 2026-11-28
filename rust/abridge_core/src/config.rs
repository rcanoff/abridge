use std::collections::HashSet;

use crate::{capabilities, error::CoreError, mail::MailAccountConfig};

#[derive(Debug, Clone, uniffi::Record)]
pub struct ProviderConfig {
  pub name: String,
  pub enabled: bool,
}

#[derive(Clone, uniffi::Record)]
pub struct ServerConfig {
  pub host: String,
  pub port: u16,
  pub bearer_token: String,
  /// Host app marketing version (`CFBundleShortVersionString`), reported as MCP `serverInfo.version`.
  pub app_version: String,
  pub enabled_providers: Vec<ProviderConfig>,
  pub enabled_capabilities: Vec<String>,
  /// Mail accounts; secrets arrive in zeroizing `MailSecret`s and never print through `Debug`.
  pub mail_accounts: Vec<MailAccountConfig>,
  /// Absolute directory holding one encrypted cache per mail account (`<identifier>.db`).
  pub mail_data_dir: String,
}

/// Prints every field except the bearer token, which shows as `<redacted>`; mail secrets redact themselves.
impl std::fmt::Debug for ServerConfig {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("ServerConfig")
      .field("host", &self.host)
      .field("port", &self.port)
      .field("bearer_token", &"<redacted>")
      .field("app_version", &self.app_version)
      .field("enabled_providers", &self.enabled_providers)
      .field("enabled_capabilities", &self.enabled_capabilities)
      .field("mail_accounts", &self.mail_accounts)
      .field("mail_data_dir", &self.mail_data_dir)
      .finish()
  }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ProviderRequest {
  pub provider: String,
  pub operation: String,
  pub payload_json: String,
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

  if config.bearer_token.trim().is_empty() {
    return Err(CoreError::InvalidConfig {
      message: "bearer token must not be empty".into(),
    });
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
