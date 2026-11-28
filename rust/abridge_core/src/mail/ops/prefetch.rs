//! Fetching the bodies a list page needs before it answers, so its cards carry snippets: bounded in count and time,
//! over the account's one on-demand connection, one batched fetch per mailbox.

use std::sync::Arc;
use std::time::{Duration, Instant};

use abridge_mail_store::{BodyFetchTarget, BodyState};

use super::locate::primary_location;
use super::session;
use crate::mail::account::MailAccount;
use crate::mail::sync::load_bodies;

/// Most bodies one page fetches.
pub(crate) const PREFETCH_MAX: usize = 25;
/// Time a page may spend fetching bodies before it answers with what it has.
pub(crate) const PREFETCH_BUDGET: Duration = Duration::from_secs(6);

impl MailAccount {
  /// Fetches and caches the bodies of those `message_ids` not cached yet (the first [`PREFETCH_MAX`], within
  /// `budget`). Best effort per mailbox batch: a failure is logged and the next batch still runs (after one
  /// reconnect when the failure closed the session); returns how many bodies were stored.
  pub(crate) fn prefetch_bodies(self: &Arc<Self>, message_ids: &[i64], budget: Duration) -> usize {
    let targets: Vec<BodyFetchTarget> = message_ids
      .iter()
      .filter_map(|id| self.message_detail(*id).ok())
      .filter(|detail| detail.body_state == BodyState::Missing)
      .take(PREFETCH_MAX)
      .filter_map(|detail| {
        let location = primary_location(&detail).ok()?;
        Some(BodyFetchTarget {
          message_id: detail.id,
          mailbox_id: location.mailbox_id,
          mailbox_path: location.mailbox_path.clone(),
          uid: location.uid,
          uidvalidity: location.uidvalidity,
          size: detail.size,
          date: detail.envelope.date,
        })
      })
      .collect();
    if targets.is_empty() {
      return 0;
    }
    // One batch per mailbox, in the page's order of first appearance.
    let mut groups: Vec<Vec<BodyFetchTarget>> = Vec::new();
    for target in targets {
      match groups
        .iter_mut()
        .find(|group| group[0].mailbox_path == target.mailbox_path)
      {
        Some(group) => group.push(target),
        None => groups.push(vec![target]),
      }
    }
    // The deadline is checked between commands: cancelling one mid-response would leave the shared session out of
    // step, and each command has its own network timeout.
    let deadline = Instant::now() + budget;
    self
      .block_on(async {
        let mut stored = 0;
        let mut reconnected = false;
        let mut guard = match self.connected_session().await {
          Ok(guard) => guard,
          Err(error) => {
            tracing::debug!(code = error.code, "body prefetch could not connect");
            return Ok(0);
          }
        };
        let mut selection = None;
        for group in &groups {
          if Instant::now() >= deadline {
            break;
          }
          let Ok(session) = session(&mut guard) else {
            break;
          };
          match load_bodies(self, session, &mut selection, group).await {
            Ok(report) => stored += report.stored.len(),
            Err(failure) => {
              stored += failure.report.stored.len();
              tracing::debug!(error = ?failure.error, "body prefetch batch failed; continuing");
              if !session.is_usable() {
                if reconnected {
                  break;
                }
                reconnected = true;
                selection = None;
                drop(guard);
                guard = match self.connected_session().await {
                  Ok(guard) => guard,
                  Err(_) => break,
                };
              }
            }
          }
        }
        Ok(stored)
      })
      .unwrap_or(0)
  }
}
