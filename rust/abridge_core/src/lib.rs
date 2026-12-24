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
  BotAccess, BotApprovals, ProviderConfig, ProviderRequest, ProviderResponse, ServerConfig, validate_config,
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
