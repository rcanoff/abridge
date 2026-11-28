//! Fetches and caches message bodies in batches: one `UID FETCH` for every small message of a batch (the whole
//! message, attachments included), streamed into a blocking task that parses each message as it arrives and stores
//! the whole batch in one transaction. Larger messages get their BODYSTRUCTUREs in one command and their text parts
//! in one command per distinct part list, with attachments listed for on-demand fetch. Used by the background body
//! pass, the page prefetch, and tool calls that need one body not cached yet.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::mpsc;

use abridge_mail_content::{self as content, Limits};
use abridge_mail_net::MailNetError;
use abridge_mail_net::imap::{FetchedMessage, SectionData, UidSet};
use abridge_mail_store::{BodyFetchTarget, BodyWrite};

use super::{SyncError, blocking};
use crate::mail::account::MailAccount;
use crate::mail::convert;
use crate::mail::transport::Session;

/// The mailbox a session has selected and its UIDVALIDITY.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Selection {
  pub(crate) path: String,
  pub(crate) uidvalidity: u32,
}

impl Selection {
  /// Selects `path` unless the session already has it selected (as recorded in `current`).
  pub(crate) async fn ensure(
    current: &mut Option<Self>,
    session: &mut Session,
    path: &str,
  ) -> Result<u32, MailNetError> {
    if let Some(selection) = current
      && selection.path == path
      && session.selected_mailbox() == Some(path)
    {
      return Ok(selection.uidvalidity);
    }
    *current = None;
    let selected = session.select(path, None).await?;
    *current = Some(Self {
      path: path.to_owned(),
      uidvalidity: selected.uidvalidity,
    });
    Ok(selected.uidvalidity)
  }
}

/// What happened to one body fetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BodyLoad {
  /// The body is cached now.
  Stored,
  /// The message could not be parsed; it is marked failed so the pass moves on.
  Failed,
  /// The message is no longer at that UID (expunged, or the mailbox was reset); sync will catch up.
  Gone,
}

/// What a batch did, by message row id.
#[derive(Debug, Default)]
pub(crate) struct BatchReport {
  pub(crate) stored: Vec<i64>,
  pub(crate) failed: Vec<i64>,
  pub(crate) gone: Vec<i64>,
}

impl BatchReport {
  fn absorb(&mut self, other: Self) {
    self.stored.extend(other.stored);
    self.failed.extend(other.failed);
    self.gone.extend(other.gone);
  }

  fn outcome(&self, message_id: i64) -> BodyLoad {
    if self.stored.contains(&message_id) {
      BodyLoad::Stored
    } else if self.failed.contains(&message_id) {
      BodyLoad::Failed
    } else {
      BodyLoad::Gone
    }
  }
}

/// A batch fetch that failed part way: what was stored before the failure, and the failure.
#[derive(Debug)]
pub(crate) struct BatchFailure {
  pub(crate) report: BatchReport,
  pub(crate) error: Box<SyncError>,
}

impl BatchFailure {
  fn new(report: BatchReport, error: SyncError) -> Self {
    Self {
      report,
      error: Box::new(error),
    }
  }
}

impl From<SyncError> for BatchFailure {
  fn from(error: SyncError) -> Self {
    Self::new(BatchReport::default(), error)
  }
}

/// Fetches and stores one message's body.
pub(crate) async fn load_body(
  account: &Arc<MailAccount>,
  session: &mut Session,
  selection: &mut Option<Selection>,
  target: &BodyFetchTarget,
) -> Result<BodyLoad, SyncError> {
  let report = load_bodies(account, session, selection, std::slice::from_ref(target))
    .await
    .map_err(|failure| *failure.error)?;
  Ok(report.outcome(target.message_id))
}

/// Fetches and stores the bodies of `targets`, which must all be in one mailbox. On failure the bodies already
/// received are stored and reported with the error.
pub(crate) async fn load_bodies(
  account: &Arc<MailAccount>,
  session: &mut Session,
  selection: &mut Option<Selection>,
  targets: &[BodyFetchTarget],
) -> Result<BatchReport, BatchFailure> {
  let Some(first) = targets.first() else {
    return Ok(BatchReport::default());
  };
  let uidvalidity = Selection::ensure(selection, session, &first.mailbox_path)
    .await
    .map_err(SyncError::from)?;
  let mut report = BatchReport::default();
  let (current, stale): (Vec<_>, Vec<_>) = targets
    .iter()
    .partition(|t| t.mailbox_path == first.mailbox_path && t.uidvalidity.is_none_or(|v| v == uidvalidity));
  report.gone.extend(stale.iter().map(|t| t.message_id));
  let full_max = account.tuning.full_body_max;
  let (small, mut large): (Vec<&BodyFetchTarget>, Vec<&BodyFetchTarget>) = current
    .into_iter()
    .partition(|t| t.size.is_none_or(|size| size <= full_max as u64));
  match fetch_full_batch(account, session, &small).await {
    Ok((stored, oversized)) => {
      report.absorb(stored);
      large.extend(oversized);
    }
    Err(mut failure) => {
      report.absorb(std::mem::take(&mut failure.report));
      return Err(BatchFailure {
        report,
        error: failure.error,
      });
    }
  }
  match fetch_text_batch(account, session, &large).await {
    Ok(stored) => report.absorb(stored),
    Err(error) => return Err(BatchFailure::new(report, error)),
  }
  Ok(report)
}

/// Whole-message fetch of `targets`, parsed and stored as they arrive. Returns the report and the targets that
/// turned out larger than the cap (their sizes were unknown or wrong).
async fn fetch_full_batch<'t>(
  account: &Arc<MailAccount>,
  session: &mut Session,
  targets: &[&'t BodyFetchTarget],
) -> Result<(BatchReport, Vec<&'t BodyFetchTarget>), BatchFailure> {
  if targets.is_empty() {
    return Ok((BatchReport::default(), Vec::new()));
  }
  let full_max = account.tuning.full_body_max;
  let by_uid: HashMap<u32, &BodyFetchTarget> = targets.iter().map(|t| (t.uid, *t)).collect();
  let uids = UidSet::from_uids(by_uid.keys().copied());
  // The server may send each message up to the cap; more than twice the sizes it reported is a broken server.
  let expected: u64 = targets
    .iter()
    .map(|t| t.size.unwrap_or(full_max as u64).min(full_max as u64))
    .sum();
  let total_max = expected.saturating_mul(2).saturating_add(full_max as u64);

  let (sender, receiver) = mpsc::channel::<(i64, Vec<u8>)>();
  let consumer = {
    let account = account.clone();
    tokio::task::spawn_blocking(move || store_parsed(&account, receiver))
  };
  let mut oversized = Vec::new();
  let fetched = session
    .fetch_bodies(&uids, full_max, total_max, |mut message: FetchedMessage| {
      let Some(target) = by_uid.get(&message.uid) else {
        return;
      };
      match message.take("") {
        Some(SectionData::Bytes(raw)) => {
          let _ = sender.send((target.message_id, raw));
        }
        Some(SectionData::TooLarge) => oversized.push(*target),
        // NIL for the whole message: nothing to parse; leave it for the text-part path.
        Some(SectionData::Absent) | None => oversized.push(*target),
      }
    })
    .await;
  drop(sender);
  let stored = consumer.await.map_err(|_| SyncError::Task)?;
  let mut report = match stored {
    Ok(report) => report,
    Err(error) => return Err(SyncError::Cache(error).into()),
  };
  match fetched {
    Ok(outcome) => {
      report.gone.extend(
        outcome
          .missing
          .iter()
          .filter_map(|uid| by_uid.get(&uid).map(|t| t.message_id)),
      );
      Ok((report, oversized))
    }
    Err(error) => Err(BatchFailure::new(report, error.into())),
  }
}

/// Parses each raw message as it arrives and stores the batch in one transaction once the sender is dropped.
fn store_parsed(
  account: &MailAccount,
  receiver: mpsc::Receiver<(i64, Vec<u8>)>,
) -> Result<BatchReport, crate::mail::store_cell::CacheError> {
  let limits = Limits::default();
  let mut writes: Vec<(i64, BodyWrite)> = Vec::new();
  for (message_id, raw) in receiver {
    let write = match content::parse(&raw, &limits) {
      Ok(parsed) => BodyWrite::Stored(convert::full_body(parsed)),
      Err(error) => {
        tracing::debug!(code = error.code(), "message could not be parsed; body marked failed");
        BodyWrite::Failed
      }
    };
    writes.push((message_id, write));
  }
  commit(account, writes)
}

fn commit(
  account: &MailAccount,
  writes: Vec<(i64, BodyWrite)>,
) -> Result<BatchReport, crate::mail::store_cell::CacheError> {
  let mut report = BatchReport::default();
  if writes.is_empty() {
    return Ok(report);
  }
  let written = account.cache.write(|s| s.set_bodies(&writes))?;
  for (message_id, write) in &writes {
    if !written.contains(message_id) {
      report.gone.push(*message_id);
    } else if matches!(write, BodyWrite::Stored(_)) {
      report.stored.push(*message_id);
    } else {
      report.failed.push(*message_id);
    }
  }
  Ok(report)
}

/// Text parts of large messages: one metadata command for their structures, one fetch per distinct part list,
/// one transaction for all of them.
async fn fetch_text_batch(
  account: &Arc<MailAccount>,
  session: &mut Session,
  targets: &[&BodyFetchTarget],
) -> Result<BatchReport, SyncError> {
  let mut report = BatchReport::default();
  if targets.is_empty() {
    return Ok(report);
  }
  let by_uid: HashMap<u32, &BodyFetchTarget> = targets.iter().map(|t| (t.uid, *t)).collect();
  let metadata = session
    .fetch_metadata(&UidSet::from_uids(by_uid.keys().copied()), None)
    .await?;
  let limits = Limits::default();
  let mut plans: HashMap<u32, (content::PartPlan, Vec<u8>)> = HashMap::new();
  let mut writes: Vec<(i64, BodyWrite)> = Vec::new();
  for meta in metadata {
    let Some(target) = by_uid.get(&meta.uid) else {
      continue;
    };
    match meta.structure.as_ref() {
      Some(structure) => {
        let plan = content::plan_parts(&convert::part_node(structure), &limits);
        plans.insert(meta.uid, (plan, meta.header_bytes));
      }
      None => writes.push((target.message_id, BodyWrite::Failed)),
    }
  }
  report.gone.extend(
    by_uid
      .iter()
      .filter(|(uid, target)| !plans.contains_key(uid) && !writes.iter().any(|(id, _)| *id == target.message_id))
      .map(|(_, target)| target.message_id),
  );
  // Messages that need the same part paths share one command.
  let mut groups: BTreeMap<Vec<String>, Vec<u32>> = BTreeMap::new();
  for (uid, (plan, _)) in &plans {
    let paths: Vec<String> = plan
      .text_parts()
      .into_iter()
      .map(|part| part.part_path.clone())
      .collect();
    groups.entry(paths).or_default().push(*uid);
  }
  let mut fetched: HashMap<u32, FetchedMessage> = HashMap::new();
  for (paths, uids) in groups {
    if paths.is_empty() {
      continue;
    }
    let max = account.tuning.text_part_max;
    let total = (max as u64).saturating_mul((paths.len() * uids.len()) as u64);
    session
      .fetch_sections(&UidSet::from_uids(uids), &paths, max, total, |message| {
        fetched.insert(message.uid, message);
      })
      .await?;
  }
  let ids: HashMap<u32, i64> = by_uid.iter().map(|(uid, target)| (*uid, target.message_id)).collect();
  let built = blocking(account, move |a| {
    for (uid, (plan, header_bytes)) in plans {
      let Some(message_id) = ids.get(&uid) else {
        continue;
      };
      let message = fetched.remove(&uid);
      writes.push((*message_id, BodyWrite::Stored(text_body(&plan, message, &header_bytes))));
    }
    commit(a, writes)
  })
  .await??;
  report.absorb(built);
  Ok(report)
}

fn text_body(
  plan: &content::PartPlan,
  message: Option<FetchedMessage>,
  header_bytes: &[u8],
) -> abridge_mail_store::BodyInput {
  let limits = Limits::default();
  let subject = content::parse_headers(header_bytes, &limits)
    .ok()
    .and_then(|(headers, _)| headers.subject);
  let mut texts = HashMap::new();
  let mut message = message;
  for part in plan.text_parts() {
    let Some(SectionData::Bytes(bytes)) = message.as_mut().and_then(|m| m.take(&part.part_path)) else {
      tracing::debug!(part = %part.part_path, "text part skipped");
      continue;
    };
    let mime = match part.kind {
      content::TextKind::Html => "text/html",
      content::TextKind::Plain => "text/plain",
      content::TextKind::DeliveryStatus => "message/delivery-status",
    };
    let decoded = content::decode_part(
      &bytes,
      part.transfer_encoding.as_deref(),
      part.charset.as_deref(),
      mime,
      &limits,
    );
    if let Ok(text) = decoded.map(|decoded| decoded.text.unwrap_or_default()) {
      texts.insert(part.part_path.clone(), text);
    }
  }
  let outcome = content::build_body(plan, &texts, subject.as_deref(), &limits);
  convert::text_body(outcome, plan)
}
