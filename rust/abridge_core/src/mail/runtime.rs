//! The mail runtime of a running server: every configured account, one supervised sync task each on the server's
//! tokio runtime, a shared cancel signal, and an orderly shutdown that awaits the tasks.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::watch;
use tokio::task::JoinHandle;

use super::account::{AccountSettings, MailAccount};
use super::config::MailAccountConfig;
use super::error::{MailError, MailResult};
use super::status::MailAccountStatus;
use super::sync::{self, SyncTuning};
use super::transport::{MailTransport, NetTransport};
use crate::error::CoreError;

/// Longest wait for the account tasks to stop before they are aborted.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

type Grants = HashMap<String, Vec<&'static str>>;

pub(crate) struct MailRuntime {
  accounts: Arc<[Arc<MailAccount>]>,
  /// Shared by this bot's tool views. Only the server owner and unscoped test runtimes have no policy.
  grants: Option<Arc<Grants>>,
  supervisor: Option<Supervisor>,
}

/// Only the server owns shutdown. A bot view shares accounts, never the cancellation signal or tasks.
struct Supervisor {
  cancel: watch::Sender<bool>,
  tasks: Mutex<Vec<JoinHandle<()>>>,
}

impl MailRuntime {
  /// Starts the accounts over the real network (or, with the `test-sync` feature, the fake routed for `data_dir`).
  pub(crate) fn start(
    configs: Vec<MailAccountConfig>,
    data_dir: &str,
    runtime: &tokio::runtime::Handle,
  ) -> Result<Arc<Self>, CoreError> {
    #[cfg(feature = "test-sync")]
    let transport = super::test_hook::transport_for(data_dir).unwrap_or_else(NetTransport::shared);
    #[cfg(not(feature = "test-sync"))]
    let transport = NetTransport::shared();
    Self::start_with(configs, data_dir, runtime, transport, SyncTuning::default())
  }

  /// Starts one sync task per account on `runtime`.
  pub(crate) fn start_with(
    configs: Vec<MailAccountConfig>,
    data_dir: &str,
    runtime: &tokio::runtime::Handle,
    transport: Arc<dyn MailTransport>,
    tuning: SyncTuning,
  ) -> Result<Arc<Self>, CoreError> {
    let (cancel, receiver) = watch::channel(false);
    let mut accounts = Vec::with_capacity(configs.len());
    for config in configs {
      let settings = AccountSettings::from_config(config, Path::new(data_dir))?;
      accounts.push(Arc::new(MailAccount::new(
        settings,
        transport.clone(),
        runtime.clone(),
        receiver.clone(),
        tuning,
      )));
    }
    let tasks = accounts
      .iter()
      .map(|account| runtime.spawn(sync::run_account(account.clone())))
      .collect();
    tracing::info!(accounts = accounts.len(), "mail runtime started");
    Ok(Arc::new(Self {
      accounts: accounts.into(),
      grants: None,
      supervisor: Some(Supervisor {
        cancel,
        tasks: Mutex::new(tasks),
      }),
    }))
  }

  /// A runtime over accounts a test already set up, with no sync tasks (the test drives syncing itself).
  #[cfg(test)]
  pub(crate) fn without_sync(accounts: Vec<Arc<MailAccount>>) -> Arc<Self> {
    Arc::new(Self {
      accounts: accounts.into(),
      grants: None,
      supervisor: None,
    })
  }

  /// Compile one immutable view per callable mail tool. Match configuration IDs only, never aliases or addresses.
  pub(crate) fn bot_views(
    &self,
    requested: &HashMap<String, Vec<String>>,
    listed: &[&'static str],
  ) -> HashMap<&'static str, Self> {
    let mut grants = Grants::new();
    for account in self.accounts() {
      let id = account.identifier();
      let Some(names) = requested.get(id) else { continue };
      let tools = listed
        .iter()
        .copied()
        .filter(|tool| tool.starts_with("mail_") && names.iter().any(|name| name == *tool))
        .collect();
      grants.insert(id.to_owned(), tools);
    }
    let grants = Arc::new(grants);
    listed
      .iter()
      .copied()
      .filter(|tool| tool.starts_with("mail_"))
      .filter_map(|tool| {
        let mut view = self.scoped(|id| grants.get(id).is_some_and(|tools| tools.contains(&tool)))?;
        view.grants = Some(Arc::clone(&grants));
        Some((tool, view))
      })
      .collect()
  }

  /// Additional operations on an account already selected from this view, e.g. reading a forwarded file.
  pub(crate) fn allows(&self, id: &str, tool: &str) -> bool {
    self
      .grants
      .as_ref()
      .is_none_or(|grants| grants.get(id).is_some_and(|names| names.contains(&tool)))
  }

  /// All selection paths (including aliases, defaults, and embedded identifiers) see the same intersection.
  pub(crate) fn scoped(&self, include: impl Fn(&str) -> bool) -> Option<Self> {
    let accounts: Arc<[_]> = if self.accounts.iter().all(|account| include(account.identifier())) {
      Arc::clone(&self.accounts)
    } else {
      self
        .accounts
        .iter()
        .filter(|account| include(account.identifier()))
        .cloned()
        .collect()
    };
    (!accounts.is_empty()).then(|| Self {
      accounts,
      grants: self.grants.clone(),
      supervisor: None,
    })
  }

  pub(crate) fn accounts(&self) -> &[Arc<MailAccount>] {
    &self.accounts
  }

  /// The account named by identifier or address.
  pub(crate) fn account(&self, reference: &str) -> MailResult<Arc<MailAccount>> {
    self
      .accounts
      .iter()
      .find(|account| account.matches(reference))
      .cloned()
      .ok_or_else(|| MailError::account_not_found(reference))
  }

  pub(crate) fn statuses(&self) -> Vec<MailAccountStatus> {
    self.accounts.iter().map(|account| account.status()).collect()
  }

  /// Signals every task to stop, awaits them (aborting stragglers after a grace period), and closes the caches.
  pub(crate) async fn shutdown(&self) {
    let Some(supervisor) = &self.supervisor else {
      return;
    };
    let _ = supervisor.cancel.send(true);
    let tasks = std::mem::take(
      &mut *supervisor
        .tasks
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
    for mut task in tasks {
      if tokio::time::timeout(SHUTDOWN_GRACE, &mut task).await.is_err() {
        tracing::warn!("mail sync task did not stop in time; aborting it");
        task.abort();
        let _ = task.await;
      }
    }
    for account in self.accounts.iter() {
      let mut session = account.ops_session.lock().await;
      if let Some(session) = session.take()
        && session.is_usable()
      {
        let _ = tokio::time::timeout(Duration::from_secs(2), session.logout()).await;
      }
    }
    let accounts = self.accounts.clone();
    let _ = tokio::task::spawn_blocking(move || accounts.iter().for_each(|account| account.cache.close())).await;
    tracing::info!("mail runtime stopped");
  }
}

impl Drop for Supervisor {
  fn drop(&mut self) {
    let _ = self.cancel.send(true);
  }
}
