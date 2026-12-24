//! Raw sources of many messages for `mail_export_messages`: one batched `UID FETCH (BODY.PEEK[])` per mailbox and
//! size batch over the account's on-demand session. A failed batch fails only its own messages; the next batch runs
//! (after one reconnect when the failure closed the session).

use std::collections::HashMap;
use std::sync::Arc;

use abridge_mail_net::imap::{BODY_BATCH_BYTES, BODY_BATCH_MESSAGES, SectionData, UidSet, size_batches};
use abridge_mail_store::Location;

use crate::mail::account::MailAccount;
use crate::mail::error::{MailError, MailResult};
use crate::mail::ops::locate::primary_location;
use crate::mail::ops::{select_location, session};

/// One message to fetch: its row, server location, and RFC822.SIZE.
struct Target {
  id: i64,
  location: Location,
  size: u64,
}

fn too_large(max_bytes: usize) -> MailError {
  MailError::new(
    "message_too_large",
    format!(
      "the message is larger than the {} MiB export limit; it was left out",
      max_bytes / (1024 * 1024)
    ),
  )
}

impl MailAccount {
  /// The raw source of each of `ids` (at most `max_bytes` each), in the order given; a message that could not be
  /// fetched carries its error.
  pub(crate) fn fetch_raw_many(
    self: &Arc<Self>,
    ids: &[i64],
    max_bytes: usize,
    selected: Option<&[super::export_messages::Item]>,
  ) -> Vec<(i64, MailResult<Vec<u8>>)> {
    let mut results: HashMap<i64, MailResult<Vec<u8>>> = HashMap::new();
    let mut groups: Vec<Vec<Target>> = Vec::new();
    for (index, &id) in ids.iter().enumerate() {
      let target = (|| {
        let cached;
        let detail = match selected {
          Some(items) => &items[index].detail,
          None => {
            cached = self.message_detail(id)?;
            &cached
          }
        };
        let location = primary_location(detail)?.clone();
        Ok(Target {
          id,
          location,
          size: detail.size.unwrap_or(0),
        })
      })();
      match target {
        Err(error) => {
          results.insert(id, Err(error));
        }
        Ok(target) if usize::try_from(target.size).unwrap_or(usize::MAX) > max_bytes => {
          results.insert(id, Err(too_large(max_bytes)));
        }
        Ok(target) => match groups.iter_mut().find(|group| {
          group[0].location.mailbox_id == target.location.mailbox_id
            && group[0].location.uidvalidity == target.location.uidvalidity
        }) {
          Some(group) => group.push(target),
          None => groups.push(vec![target]),
        },
      }
    }
    let batches: Vec<Vec<Target>> = groups
      .into_iter()
      .flat_map(|group| size_batches(group, |target| target.size, BODY_BATCH_MESSAGES, BODY_BATCH_BYTES))
      .collect();
    let outcome = self.block_on(async {
      let mut reconnected = false;
      let mut guard = self.connected_session().await?;
      for batch in &batches {
        let fetched = match session(&mut guard) {
          Ok(session) => fetch_batch(session, batch, max_bytes).await,
          Err(error) => Err(error),
        };
        match fetched {
          Ok(found) => results.extend(found),
          Err(error) => {
            for target in batch {
              results.insert(target.id, Err(error.clone()));
            }
            let usable = guard.as_ref().is_some_and(|session| session.is_usable());
            if !usable {
              if reconnected {
                break;
              }
              reconnected = true;
              drop(guard);
              guard = self.connected_session().await?;
            }
          }
        }
      }
      Ok(())
    });
    ids
      .iter()
      .map(|&id| {
        let result = results.remove(&id).unwrap_or_else(|| match &outcome {
          Err(error) => Err(error.clone()),
          Ok(()) => Err(MailError::not_on_server()),
        });
        (id, result)
      })
      .collect()
  }
}

/// One batch, all in the same mailbox.
async fn fetch_batch(
  session: &mut crate::mail::transport::Session,
  batch: &[Target],
  max_bytes: usize,
) -> MailResult<Vec<(i64, MailResult<Vec<u8>>)>> {
  let Some(first) = batch.first() else {
    return Ok(Vec::new());
  };
  select_location(session, &first.location).await?;
  let by_uid: HashMap<u32, i64> = batch.iter().map(|target| (target.location.uid, target.id)).collect();
  let mut found = Vec::new();
  let total = u64::try_from(max_bytes)
    .unwrap_or(u64::MAX)
    .saturating_mul(batch.len() as u64);
  session
    .fetch_bodies(
      &UidSet::from_uids(by_uid.keys().copied()),
      max_bytes,
      total.max(BODY_BATCH_BYTES),
      |mut message| {
        if let Some(&id) = by_uid.get(&message.uid) {
          let result = match message.take("") {
            Some(SectionData::Bytes(bytes)) => Ok(bytes),
            Some(SectionData::TooLarge) => Err(too_large(max_bytes)),
            Some(SectionData::Absent) | None => Err(MailError::not_on_server()),
          };
          found.push((id, result));
        }
      },
    )
    .await
    .map_err(|error| MailError::net(&error))?;
  Ok(found)
}
