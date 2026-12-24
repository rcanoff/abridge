//! One configured account at runtime: its settings (secrets already in zeroizing types), its cache, its live status,
//! and the on-demand IMAP session tool calls share.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use abridge_mail_net::{Credentials, ImapEndpoint, SmtpEndpoint, Timeouts};
use abridge_mail_store::DatabaseKey;
use tokio::sync::watch;

use super::config::MailAccountConfig;
use super::error::{MailError, MailResult};
use super::status::{MailAccountState, MailAccountStatus, StatusCell};
use super::store_cell::StoreCell;
use super::sync::SyncTuning;
use super::sync::fresh::Freshness;
use super::transport::{self, MailTransport, Session};
use crate::error::CoreError;

/// Database file of an account inside the mail data directory.
pub(crate) fn database_path(data_dir: &Path, identifier: &str) -> PathBuf {
  data_dir.join(format!("{identifier}.db"))
}

/// Domains an iCloud mailbox answers on with the same local part.
const ICLOUD_DOMAINS: [&str; 3] = ["icloud.com", "me.com", "mac.com"];

/// The account's own addresses for threading and every "is this me" check, lowercased: its address and aliases,
/// plus the same local part at every iCloud domain for each one on an iCloud domain. A custom domain hosted by
/// iCloud gets only its own address.
pub(crate) fn owner_addresses(address: &str, aliases: &[String]) -> Vec<String> {
  let mut owner: Vec<String> = Vec::new();
  let mut add = |address: String| {
    if !address.is_empty() && !owner.contains(&address) {
      owner.push(address);
    }
  };
  for address in std::iter::once(address).chain(aliases.iter().map(String::as_str)) {
    let address = address.trim().to_lowercase();
    if let Some((local, domain)) = address.rsplit_once('@')
      && !local.is_empty()
      && ICLOUD_DOMAINS.contains(&domain)
    {
      let local = local.to_owned();
      add(address);
      for domain in ICLOUD_DOMAINS {
        add(format!("{local}@{domain}"));
      }
    } else {
      add(address);
    }
  }
  owner
}

/// What the runtime needs to reach an account. `Debug` redacts the password and key.
#[derive(Debug)]
pub(crate) struct AccountSettings {
  pub(crate) identifier: String,
  pub(crate) address: String,
  /// The account's label; never put on outgoing mail.
  pub(crate) display_name: String,
  /// The sender name the user set; empty inherits ([`MailAccount::sender_name`]).
  pub(crate) sender_name: String,
  /// Other addresses the mailbox sends and receives as, trimmed and non-empty, as the user wrote them.
  pub(crate) aliases: Vec<String>,
  pub(crate) imap: ImapEndpoint,
  pub(crate) smtp: SmtpEndpoint,
  pub(crate) credentials: Credentials,
  pub(crate) timeouts: Timeouts,
  allow_write: AtomicBool,
  allow_send: AtomicBool,
  pub(crate) database_path: PathBuf,
  pub(crate) key: DatabaseKey,
}

impl AccountSettings {
  /// Takes the secrets out of `config` into the mail crates' zeroizing types; `config` is dropped (and wiped) here.
  pub(crate) fn from_config(config: MailAccountConfig, data_dir: &Path) -> Result<Self, CoreError> {
    let key = DatabaseKey::from_hex(config.database_key.expose()).map_err(|_| CoreError::InvalidConfig {
      message: format!(
        "mail account {}: database key must be 64 hexadecimal characters",
        config.identifier
      ),
    })?;
    let (imap, smtp) = transport::endpoints(
      &config.imap_host,
      config.imap_port,
      &config.smtp_host,
      config.smtp_port,
      config.smtp_security,
    );
    let credentials = Credentials::new(config.username.clone(), config.password.expose().to_owned());
    Ok(Self {
      database_path: database_path(data_dir, &config.identifier),
      identifier: config.identifier.clone(),
      address: config.address.trim().to_owned(),
      display_name: config.display_name.trim().to_owned(),
      sender_name: config.sender_name.trim().to_owned(),
      aliases: config
        .aliases
        .iter()
        .map(|alias| alias.trim())
        .filter(|alias| !alias.is_empty())
        .map(str::to_owned)
        .collect(),
      imap,
      smtp,
      credentials,
      timeouts: transport::default_timeouts(),
      allow_write: AtomicBool::new(config.allow_write),
      allow_send: AtomicBool::new(config.allow_send),
      key,
    })
  }
}

/// A running account, shared by its sync task and tool calls.
pub(crate) struct MailAccount {
  pub(crate) settings: AccountSettings,
  /// [`owner_addresses`] of the account, lowercased.
  owner: Vec<String>,
  pub(crate) cache: StoreCell,
  pub(crate) status: StatusCell,
  pub(crate) transport: Arc<dyn MailTransport>,
  pub(crate) runtime: tokio::runtime::Handle,
  pub(crate) cancel: watch::Receiver<bool>,
  pub(crate) tuning: SyncTuning,
  /// The session tool calls use, so on-demand fetches and writes never wait behind IDLE.
  pub(crate) ops_session: tokio::sync::Mutex<Option<Session>>,
  /// Conflicting writes must fail immediately, even while the first call is waiting on SMTP.
  active_messages: std::sync::Mutex<std::collections::HashSet<i64>>,
  /// When each mailbox was last checked against the server, and probe requests.
  pub(crate) fresh: Freshness,
  /// Whether the server is Gmail (`X-GM-EXT-1` after login), remembered in the cache across restarts.
  gmail: std::sync::atomic::AtomicBool,
}

/// Held from target resolution through cleanup. Only the set membership, not the mutex, spans I/O.
pub(crate) struct MessageGuard<'a> {
  account: &'a MailAccount,
  message_id: i64,
}

impl Drop for MessageGuard<'_> {
  fn drop(&mut self) {
    self
      .account
      .active_messages
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .remove(&self.message_id);
  }
}

/// How an account archives mail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArchiveStyle {
  /// A real archive mailbox (role `archive`) receives moved messages.
  Mailbox,
  /// Gmail: archiving removes the Inbox label; the message stays in All Mail (role `all_mail`). There is no archive
  /// mailbox.
  GmailAllMail,
}

impl ArchiveStyle {
  pub(crate) const fn as_str(self) -> &'static str {
    match self {
      Self::Mailbox => "mailbox",
      Self::GmailAllMail => "gmail_all_mail",
    }
  }
}

/// Sync-value key recording that the account's server is Gmail.
const GMAIL_KEY: &str = "server_gmail";

impl MailAccount {
  pub(crate) fn new(
    settings: AccountSettings,
    transport: Arc<dyn MailTransport>,
    runtime: tokio::runtime::Handle,
    cancel: watch::Receiver<bool>,
    tuning: SyncTuning,
  ) -> Self {
    let owner = owner_addresses(&settings.address, &settings.aliases);
    let cache = StoreCell::new(settings.database_path.clone(), settings.key.clone(), owner.clone());
    let status = StatusCell::new(&settings.identifier);
    Self {
      settings,
      owner,
      cache,
      status,
      transport,
      runtime,
      cancel,
      tuning,
      ops_session: tokio::sync::Mutex::new(None),
      active_messages: std::sync::Mutex::default(),
      fresh: Freshness::default(),
      gmail: std::sync::atomic::AtomicBool::new(false),
    }
  }

  pub(crate) fn guard_message(&self, message_id: i64) -> MailResult<MessageGuard<'_>> {
    let mut active = self
      .active_messages
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !active.insert(message_id) {
      return Err(MailError::new(
        "draft_in_progress",
        "this message is already being sent or changed. This request changed or sent nothing; check the first result",
      ));
    }
    Ok(MessageGuard {
      account: self,
      message_id,
    })
  }

  pub(crate) fn identifier(&self) -> &str {
    &self.settings.identifier
  }

  pub(crate) fn address(&self) -> &str {
    &self.settings.address
  }

  pub(crate) fn aliases(&self) -> &[String] {
    &self.settings.aliases
  }

  /// The addresses composed mail may carry in `From`: the address, then the aliases.
  pub(crate) fn sending_addresses(&self) -> impl Iterator<Item = &str> {
    std::iter::once(self.settings.address.as_str()).chain(self.settings.aliases.iter().map(String::as_str))
  }

  /// The address or alias equal to `candidate` (case-insensitive), as configured.
  pub(crate) fn sending_address(&self, candidate: &str) -> Option<&str> {
    let candidate = candidate.trim();
    self
      .sending_addresses()
      .find(|address| address.eq_ignore_ascii_case(candidate))
  }

  /// Whether `address` is one of the account's own ([`owner_addresses`]).
  pub(crate) fn is_own(&self, address: &str) -> bool {
    let address = address.trim().to_lowercase();
    self.owner.contains(&address)
  }

  /// The account's own addresses, lowercased ([`owner_addresses`]).
  pub(crate) fn own_addresses(&self) -> &[String] {
    &self.owner
  }

  pub(crate) fn display_name(&self) -> &str {
    &self.settings.display_name
  }

  /// The name recipients see on composed mail (blocking: may read the cache): the sender name set for the account,
  /// else the newest non-empty name on a message from the account's own addresses in its Sent mailbox, else none.
  pub(crate) fn sender_name(&self) -> Option<String> {
    if !self.settings.sender_name.is_empty() {
      return Some(self.settings.sender_name.clone());
    }
    match self.cache.read(|store| store.own_sender_name()) {
      Ok(name) => name,
      Err(_) => {
        tracing::debug!("could not read the sender name from Sent");
        None
      }
    }
  }

  pub(crate) fn allow_write(&self) -> bool {
    self.settings.allow_write.load(Ordering::Acquire)
  }

  pub(crate) fn allow_send(&self) -> bool {
    self.settings.allow_send.load(Ordering::Acquire)
  }

  /// Changes what a running account may do; every later guard check sees it.
  pub(crate) fn set_write_access(&self, write: bool, send: bool) {
    self.settings.allow_write.store(write, Ordering::Release);
    self.settings.allow_send.store(send, Ordering::Release);
  }

  /// The account's status with its message and cached-body counts read now from the cache
  /// ([`abridge_mail_store::Store::stats`], the one counter every tool, note, and the FFI status use); while the
  /// cache is not open, the counts of the last read.
  pub(crate) fn status(&self) -> MailAccountStatus {
    if let Ok(stats) = self.cache.read(|store| store.stats()) {
      self.status.set_counts(stats);
    }
    self.status.snapshot()
  }

  /// Whether every mailbox's message list has been loaded once since the account started.
  pub(crate) fn headers_loaded(&self) -> bool {
    self.status.headers_loaded()
  }

  /// Whether `reference` names this account (identifier, or its address or an alias case-insensitively).
  pub(crate) fn matches(&self, reference: &str) -> bool {
    let reference = reference.trim();
    reference == self.settings.identifier || self.sending_address(reference).is_some()
  }

  pub(crate) fn require_write(&self) -> MailResult<()> {
    if self.allow_write() {
      Ok(())
    } else {
      Err(MailError::write_disabled(&self.settings.address))
    }
  }

  pub(crate) fn require_send(&self) -> MailResult<()> {
    if self.allow_send() {
      Ok(())
    } else {
      Err(MailError::send_disabled(&self.settings.address))
    }
  }

  pub(crate) fn is_cancelled(&self) -> bool {
    *self.cancel.borrow()
  }

  pub(crate) fn auth_failed(&self) -> bool {
    self.status.state() == MailAccountState::AuthFailed
  }
}

impl MailAccount {
  /// Whether the server is Gmail (labels as mailboxes, `X-GM-MSGID` identity, All Mail instead of an archive).
  pub(crate) fn is_gmail(&self) -> bool {
    self.gmail.load(std::sync::atomic::Ordering::Acquire)
  }

  /// How archiving works on this account.
  pub(crate) fn archive_style(&self) -> ArchiveStyle {
    if self.is_gmail() {
      ArchiveStyle::GmailAllMail
    } else {
      ArchiveStyle::Mailbox
    }
  }

  /// Records whether a fresh session advertised Gmail's extensions; returns whether that changed (then persist it
  /// with [`Self::save_server_kind`] on a blocking thread).
  pub(crate) fn note_gmail(&self, gmail: bool) -> bool {
    self.gmail.swap(gmail, std::sync::atomic::Ordering::AcqRel) != gmail
  }

  /// Persists the server kind so a later run knows it before connecting (blocking).
  pub(crate) fn save_server_kind(&self) {
    let value = if self.is_gmail() { "1" } else { "0" };
    if self
      .cache
      .write(|store| store.set_sync_value(GMAIL_KEY, value))
      .is_err()
    {
      tracing::debug!("could not record the server kind");
    }
  }

  /// Restores the server kind recorded by an earlier run (after the cache opens).
  pub(crate) fn load_server_kind(&self) {
    if let Ok(Some(value)) = self.cache.read(|store| store.sync_value(GMAIL_KEY)) {
      self.gmail.store(value == "1", std::sync::atomic::Ordering::Release);
    }
  }
}

#[cfg(test)]
mod tests {
  use super::owner_addresses;

  #[test]
  fn icloud_addresses_own_every_icloud_domain() {
    assert_eq!(
      owner_addresses("JPark@me.com", &[]),
      ["jpark@me.com", "jpark@icloud.com", "jpark@mac.com"]
    );
    // A custom domain, even one iCloud hosts, is only itself.
    assert_eq!(owner_addresses("jpark@example.com", &[]), ["jpark@example.com"]);
    assert_eq!(owner_addresses("jpark@notme.com", &[]), ["jpark@notme.com"]);
  }

  #[test]
  fn aliases_are_own_addresses() {
    assert_eq!(
      owner_addresses(
        "jpark@example.com",
        &[" Jordan@Park.example ".into(), "jpark@EXAMPLE.com".into()]
      ),
      ["jpark@example.com", "jordan@park.example"]
    );
  }
}
