//! Replace the local and remote authorization snapshot without rebinding HTTP or restarting mail.
use std::sync::Arc;

use super::{BotSession, McpState, ServerHandle, ServerInner, ServerPhase, revoke_sessions};
use crate::{
  BotAccess, CoreError, RemoteHost, RemotePeer, config::validate_config, mail::MailRuntime, remote::RemoteAccess,
};

#[derive(uniffi::Record)]
pub struct LiveAccess {
  pub bots: Vec<BotAccess>,
  pub enabled_capabilities: Vec<String>,
  pub writable_mail: Vec<String>,
  pub sendable_mail: Vec<String>,
  pub remote_enabled: bool,
  pub host: Option<RemoteHost>,
  pub peers: Vec<RemotePeer>,
}

#[uniffi::export]
impl ServerHandle {
  /// Only the embedding host can submit this snapshot. Listener and mail account changes require a restart.
  pub fn update_access(&self, update: LiveAccess) -> Result<(), CoreError> {
    let mut inner = self.inner.lock().map_err(|_| CoreError::StateUnavailable)?;
    if inner.phase != ServerPhase::Running || inner.sessions.is_none() {
      return Err(CoreError::StateUnavailable);
    }
    if let Err(error) = inner.replace_access(update) {
      // A rejected replacement must not leave the previous approvals or credentials usable
      // while the host stops the failed handle. Do not retain invalid grants for a restart.
      revoke_sessions(&mut inner);
      inner.stop_remote();
      inner.config.bots.clear();
      inner.config.enabled_capabilities.clear();
      return Err(error);
    }
    Ok(())
  }
}

impl ServerInner {
  pub(super) fn new_session(
    &self,
    bot: &BotAccess,
    mail: Option<&Arc<MailRuntime>>,
    previous: Option<&BotSession>,
  ) -> Arc<BotSession> {
    Arc::new(BotSession {
      token: zeroize::Zeroizing::new(bot.bearer_token.clone()),
      tunnel: previous.map(|session| session.tunnel.clone()).unwrap_or_default(),
      state: Arc::new(McpState::new(
        bot,
        &self.config,
        self.provider.clone(),
        self.owner.clone(),
        self.audit_store.clone(),
        mail,
      )),
    })
  }

  fn replace_access(&mut self, update: LiveAccess) -> Result<(), CoreError> {
    let old_bots = std::mem::replace(&mut self.config.bots, update.bots);
    let old_caps = std::mem::replace(&mut self.config.enabled_capabilities, update.enabled_capabilities);
    validate_config(&self.config)?;
    let table = self.sessions.as_ref().ok_or(CoreError::StateUnavailable)?.clone();
    let mut current = table.write().map_err(|_| CoreError::StateUnavailable)?;
    let mut next = Vec::with_capacity(self.config.bots.len());
    for bot in &self.config.bots {
      // Both tables are published in config order. Display names and the position in the
      // replacement config are deliberately not identity.
      let previous = old_bots
        .iter()
        .zip(current.iter())
        .find(|(old, _)| old.bot_id == bot.bot_id && old.bearer_token == bot.bearer_token);
      if let Some((old, session)) = previous
        && old == bot
        && same_capabilities(bot, &old_caps, &self.config.enabled_capabilities)
      {
        next.push(session.clone());
      } else {
        let session = self.new_session(bot, self.mail.as_ref(), previous.map(|(_, session)| session.as_ref()));
        session.state.approvals.activate();
        next.push(session);
      }
    }
    for old in current.iter() {
      if !next.iter().any(|session| Arc::ptr_eq(old, session)) {
        old.state.approvals.retire();
      }
      if !update.remote_enabled || !next.iter().any(|session| Arc::ptr_eq(&old.tunnel, &session.tunnel)) {
        old.tunnel.cancel();
      }
    }

    for account in &mut self.config.mail_accounts {
      account.allow_write = update.writable_mail.contains(&account.identifier);
      account.allow_send = update.sendable_mail.contains(&account.identifier);
      if let Some(runtime) = &self.mail
        && let Some(live) = runtime
          .accounts()
          .iter()
          .find(|item| item.identifier() == account.identifier)
      {
        live.set_write_access(account.allow_write, account.allow_send);
      }
    }

    if !update.remote_enabled {
      self.stop_remote();
    } else if let Some(remote) = &mut self.remote {
      remote.update(update.host, update.peers, &next)?;
    } else {
      let runtime = self.runtime.as_ref().ok_or(CoreError::StateUnavailable)?;
      let remote = RemoteAccess::start(
        runtime.handle(),
        update.host,
        update.peers,
        &next,
        self.remote_shutdown.as_ref(),
      )?;
      self.remote = Some(remote);
      self.remote_shutdown = None;
    }
    *current = next;
    Ok(())
  }

  /// Grants and pairing are retired before this returns; the retained task owns network shutdown.
  pub(super) fn stop_remote(&mut self) {
    if let Some(remote) = self.remote.take() {
      self.remote_shutdown = Some(remote.stop());
    }
  }
}

/// The host sends a union across all agents. Only a capability used by this agent affects
/// its compiled access; do not interrupt it when another agent adds an unrelated provider.
fn same_capabilities(bot: &BotAccess, old: &[String], new: &[String]) -> bool {
  old == new
    || bot.tool_names.iter().all(|name| {
      let cap = crate::tools::resolve_tool(name).map_or(name.as_str(), |tool| tool.capability);
      old.iter().any(|id| id == cap) == new.iter().any(|id| id == cap)
    })
}
