//! Network side of the ABridge mail provider: an async IMAP session and SMTP submission over
//! tokio and rustls. No storage and no MIME parsing live here.
//!
//! Module map:
//! - [`imap`]: [`ImapSession`], generic over its byte stream. `ImapSession::connect` opens
//!   implicit TLS (993); `ImapSession::establish` runs over any already-secured stream (tests,
//!   tunnels). Framing enforces byte and nesting bounds before `imap-proto` parses a response;
//!   QRESYNC/CONDSTORE commands are sent raw with a plain fallback; every read is `BODY.PEEK`.
//! - [`smtp`]: [`smtp::send`] and [`smtp::verify_smtp`] over `mail-send`'s client, with implicit TLS
//!   or required STARTTLS and no plaintext authentication.
//! - [`verify()`]: IMAP login + SMTP auth for account setup.
//! - [`Secret`] / [`Credentials`]: zeroizing password storage with redacting `Debug`.
//! - [`MailNetError`]: typed errors with stable snake_case codes, never carrying credentials.
//! - [`Timeouts`]: connect, per-command, transfer, IDLE refresh, and poll interval.
//!
//! Every call is async and must run on a tokio runtime with the time and I/O drivers enabled.
//! A session runs one command at a time (`&mut self`); give each account its own session for
//! sync and another for on-demand fetches if they must not wait for each other.

mod config;
mod error;
pub mod imap;
mod secret;
pub mod smtp;
mod transport;
mod verify;

#[cfg(test)]
mod tests;

pub use config::{ImapEndpoint, SmtpEndpoint, SmtpSecurity, Timeouts};
pub use error::{MailNetError, Result};
pub use imap::ImapSession;
pub use secret::{Credentials, Secret};
pub use smtp::{SendReceipt, SmtpInfo};
pub use verify::{MailService, Verified, VerifyFailure, verify};
