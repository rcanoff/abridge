//! The account task: supervision (connect, backoff, auth failure, cache rebuild) around the sync loop.

use std::sync::Arc;
use std::time::Duration;

use abridge_mail_net::MailNetError;

use super::pass::{Exit, sync_loop};
use super::{SyncError, blocking, cancelled};
use crate::mail::account::MailAccount;
use crate::mail::status::MailAccountState;

/// Runs until shutdown is requested or the server rejects the password.
pub(crate) async fn run_account(account: Arc<MailAccount>) {
  let mut delay = account.tuning.backoff_min;
  if !open_cache(&account, &mut delay).await {
    return;
  }
  loop {
    if account.is_cancelled() {
      break;
    }
    account.status.set_state(MailAccountState::Connecting);
    let connected = tokio::select! {
      connected = account.transport.connect(&account.settings) => connected,
      () = cancelled(account.cancel.clone()) => break,
    };
    let mut session = match connected {
      Ok(session) => session,
      Err(error) => {
        if record_failure(&account, &SyncError::Net(error)) && sleep(&account, &mut delay).await {
          continue;
        }
        break;
      }
    };
    let exit = tokio::select! {
      exit = sync_loop(&account, &mut session, &mut delay) => exit,
      () = cancelled(account.cancel.clone()) => Exit::Cancelled,
    };
    match exit {
      Exit::Cancelled => {
        if session.is_usable() {
          let _ = tokio::time::timeout(Duration::from_secs(2), session.logout()).await;
        }
        break;
      }
      Exit::Failed(SyncError::Cache(error)) if error.needs_rebuild() => {
        tracing::warn!("mail cache failed during sync; rebuilding it");
        match blocking(&account, |a| a.cache.rebuild()).await {
          Ok(Ok(())) => continue,
          Ok(Err(error)) => {
            let failure = SyncError::Cache(error);
            if !record_failure(&account, &failure) || !sleep(&account, &mut delay).await {
              break;
            }
          }
          Err(_) => break,
        }
      }
      Exit::Failed(error) => {
        if !record_failure(&account, &error) || !sleep(&account, &mut delay).await {
          break;
        }
      }
    }
  }
  if account.status.state() != MailAccountState::AuthFailed {
    account.status.set_state(MailAccountState::Offline);
  }
}

async fn open_cache(account: &Arc<MailAccount>, delay: &mut Duration) -> bool {
  loop {
    match blocking(account, |a| a.cache.open()).await {
      Ok(Ok(rebuilt)) => {
        if rebuilt {
          tracing::info!("mail cache was unreadable and has been rebuilt");
        }
        let _ = blocking(account, |a| a.load_server_kind()).await;
        return true;
      }
      Ok(Err(error)) => {
        let failure = SyncError::Cache(error);
        if !record_failure(account, &failure) || !sleep(account, delay).await {
          return false;
        }
      }
      Err(_) => return false,
    }
  }
}

/// Records a failure; returns whether to retry.
fn record_failure(account: &MailAccount, error: &SyncError) -> bool {
  match error {
    SyncError::Net(error) => {
      account.status.set_network_failure(error);
      if matches!(error, MailNetError::AuthFailed) {
        tracing::warn!("mail server rejected the password; sync stops until the account is updated");
        return false;
      }
      tracing::info!(code = error.code(), "mail sync failed; retrying");
    }
    SyncError::Cache(_) => {
      tracing::warn!("mail cache failed; retrying");
      account.status.set_failure(
        MailAccountState::Error,
        "The local mail cache is unavailable. Check free disk space on the server Mac.",
      );
    }
    SyncError::Task => account.status.set_failure(
      MailAccountState::Error,
      "A mail task stopped. Restart the MCP server if this continues.",
    ),
  }
  true
}

/// Waits out the backoff; returns false when shutdown was requested meanwhile.
async fn sleep(account: &MailAccount, delay: &mut Duration) -> bool {
  let wait = *delay;
  *delay = (*delay * 2).min(account.tuning.backoff_max);
  tokio::select! {
    () = tokio::time::sleep(wait) => !account.is_cancelled(),
    () = cancelled(account.cancel.clone()) => false,
  }
}

#[cfg(test)]
mod tests {
  use abridge_mail_store::StoreError;

  use super::*;
  use crate::mail::fake::FakeServer;
  use crate::mail::store_cell::CacheError;
  use crate::mail::tests::fixture::{Harness, tuning};

  #[test]
  fn local_failures_retry_with_safe_text() {
    let h = Harness::new(FakeServer::new(true), tuning());
    let cache = CacheError::Store(StoreError::InvalidInput("SENTINEL private text".into()));
    for (error, action) in [
      (SyncError::Cache(cache), "Check free disk space"),
      (SyncError::Task, "Restart the MCP server"),
    ] {
      assert!(record_failure(&h.account, &error), "{action}");
      let status = h.account.status();
      assert_eq!(status.state, MailAccountState::Error);
      assert!(!format!("{status:?}").contains("SENTINEL"), "{status:?}");
      let message = status.last_error.unwrap();
      assert!(message.contains(action), "{message}");
    }
  }
}
