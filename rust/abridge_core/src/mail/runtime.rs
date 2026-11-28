//! The mail runtime of a running server: every configured account, one supervised sync task each on the server's
//! tokio runtime, a shared cancel signal, and an orderly shutdown that awaits the tasks.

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

pub(crate) struct MailRuntime {
  accounts: Vec<Arc<MailAccount>>,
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
      accounts,
      cancel,
      tasks: Mutex::new(tasks),
    }))
  }

  /// A runtime over accounts a test already set up, with no sync tasks (the test drives syncing itself).
  #[cfg(test)]
  pub(crate) fn without_sync(accounts: Vec<Arc<MailAccount>>) -> Arc<Self> {
    let (cancel, _) = watch::channel(false);
    Arc::new(Self {
      accounts,
      cancel,
      tasks: Mutex::new(Vec::new()),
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
    let _ = self.cancel.send(true);
    let tasks = std::mem::take(&mut *self.tasks.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
    for mut task in tasks {
      if tokio::time::timeout(SHUTDOWN_GRACE, &mut task).await.is_err() {
        tracing::warn!("mail sync task did not stop in time; aborting it");
        task.abort();
        let _ = task.await;
      }
    }
    for account in &self.accounts {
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

impl Drop for MailRuntime {
  fn drop(&mut self) {
    let _ = self.cancel.send(true);
  }
}
