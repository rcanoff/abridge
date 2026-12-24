use std::sync::Arc;

mod agent_shape;
mod approval;
mod arg_validation;
mod attachment;
mod auth;
mod capabilities;
mod config;
mod datetime;
mod diagnostics;
mod error;
pub(crate) mod fuzzy;
mod http;
mod logging;
mod mail;
mod mcp;
mod messages;
mod notes;
mod osascript;
mod private_dir;
mod providers;
mod remote;
mod rendition;
mod server;
mod tool_output;
mod tools;
mod tunnel;
mod typed_args;
mod usage_audit;

pub use approval::ActionApproval;
pub use config::{
  AgentResourceChoice, BotAccess, BotApprovals, ProviderConfig, ProviderRequest, ProviderResponse, ServerConfig,
  validate_config,
};
pub use diagnostics::{ProviderStatus, ServerStatus};
pub use error::CoreError;
pub use mail::{
  MailAccountConfig, MailAccountState, MailAccountStatus, MailAccountVerification, MailSecret, MailSmtpSecurity,
  delete_mail_account_data, verify_mail_account,
};
pub use providers::{ApprovalBridge, ProviderBridge};
pub use remote::{RemoteHost, RemotePairing, RemotePairingStatus, RemotePeer, RemoteSecret, RemoteStatus};
pub use server::{LiveAccess, ServerHandle};
pub use tools::{BotToolDefinition, list_bot_tools};
pub use tunnel::TunnelSession;
pub use usage_audit::{ClientHandshake, UsageAuditEntry};

#[uniffi::export]
pub fn init_logging() {
  logging::init_logging();
}

#[uniffi::export]
pub fn create_server(config: ServerConfig, provider: Box<dyn ProviderBridge>) -> Result<Arc<ServerHandle>, CoreError> {
  server::create_server(config, provider, None)
}

#[uniffi::export]
pub fn create_server_with_approvals(
  config: ServerConfig,
  provider: Box<dyn ProviderBridge>,
  owner: Box<dyn ApprovalBridge>,
) -> Result<Arc<ServerHandle>, CoreError> {
  server::create_server(config, provider, Some(Arc::from(owner)))
}

#[uniffi::export]
pub fn start_server(handle: Arc<ServerHandle>) -> Result<(), CoreError> {
  handle.start()
}

#[uniffi::export]
pub fn stop_server(handle: Arc<ServerHandle>) -> Result<(), CoreError> {
  handle.stop()
}

#[uniffi::export]
pub fn server_status(handle: Arc<ServerHandle>) -> ServerStatus {
  handle.status()
}

/// For Settings on the server Mac only. No MCP tool returns this unscoped list.
#[uniffi::export]
pub fn list_message_chats_for_settings() -> Result<Vec<AgentResourceChoice>, CoreError> {
  messages::settings_chats(&messages::default_store_path())
    .map_err(|error| settings_error("Messages chats", error.code))
}

/// Shared by the local card picker and exact lookup inside selected cards. Dialing
/// prefixes, extensions, pauses and waits are significant; decorative spacing is not.
#[uniffi::export]
pub fn contact_handle_key(handle: String) -> String {
  let mut key = handle.to_lowercase();
  if !key.contains('@') {
    key.retain(|c| !c.is_whitespace() && !matches!(c, '(' | ')' | '-' | '.'));
  }
  key
}

/// For Settings on the server Mac only. No MCP tool returns this unscoped list.
#[uniffi::export]
pub fn list_note_folders_for_settings() -> Result<Vec<AgentResourceChoice>, CoreError> {
  notes::settings_folders(&notes::default_store_path()).map_err(|error| settings_error("Notes folders", error.code))
}

/// The provider's own message can carry store details, so only its stable code is logged.
fn settings_error(what: &str, code: &'static str) -> CoreError {
  tracing::warn!(code, "listing {what} for Settings failed");
  CoreError::ResourceListFailed {
    message: format!("ABridge could not read your {what}. Check folder access in macOS Access, then try again."),
  }
}

#[cfg(any(test, feature = "test-sync"))]
pub mod test_sync {
  pub use crate::server::start_test_sync::*;

  /// The in-process IMAP/SMTP fake integration tests route a mail data directory to.
  #[cfg(feature = "test-sync")]
  pub mod mail {
    pub use crate::mail::test_hook::*;
  }
}

uniffi::setup_scaffolding!();
