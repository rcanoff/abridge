//! The Rust-native `mail` provider: account configuration over FFI, one encrypted cache per account
//! (`abridge_mail_store`), a sync engine per account on the server runtime (`abridge_mail_net`), and email turned into
//! Markdown (`abridge_mail_content`). The server is the source of truth: writes go to the server first and the cache
//! follows its answer.
//!
//! Module map:
//! - `config`, `validate`: [`MailAccountConfig`] (secrets in [`MailSecret`]) and its checks.
//! - `ffi`: [`verify_mail_account`], [`delete_mail_account_data`], [`MailAccountVerification`].
//! - `account`: one running account (settings, cache, status, on-demand session).
//! - `runtime`: [`MailRuntime`]: the accounts, their sync tasks, cancellation, shutdown.
//! - `store_cell`: writer/reader connections to an account's cache, rebuilt when unreadable.
//! - `transport`: how sessions are opened and mail is submitted (network or test fake).
//! - `sync`: the per-account sync loop, mailbox sync (QRESYNC or reconciliation), and body sync.
//! - `ops`: what tool calls use: on-demand body and attachment fetch, flag/move/trash writes, drafts, sending.
//! - `convert`, `extract`: conversions between the mail crates and attachment text for search.
//! - `tools`: the `mail_*` MCP tools.
//! - `fake`, `test_hook` (tests and the `test-sync` feature): an in-process IMAP/SMTP fake and the hook that routes a
//!   mail data directory's accounts to it.

mod account;
mod config;
mod convert;
mod error;
mod extract;
#[cfg(any(test, feature = "test-sync"))]
pub(crate) mod fake;
mod ffi;
mod mailbox_ref;
mod ops;
mod runtime;
mod status;
mod store_cell;
mod sync;
#[cfg(feature = "test-sync")]
pub mod test_hook;
pub(crate) mod tools;
mod transport;
mod validate;

#[cfg(test)]
mod tests;

pub(crate) use error::MailError;

pub use config::{MailAccountConfig, MailSecret, MailSmtpSecurity};
pub use ffi::{MailAccountVerification, delete_mail_account_data, verify_mail_account};
pub(crate) use runtime::MailRuntime;
pub use status::{MailAccountState, MailAccountStatus};
pub(crate) use validate::validate_mail_config;
