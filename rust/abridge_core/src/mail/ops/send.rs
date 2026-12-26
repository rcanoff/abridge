//! Sending: a composed message or a saved draft goes out over SMTP, then its copy is filed in Sent unless the
//! server already did it. A failure after the server accepted the message never reports the send as failed.

use std::sync::Arc;

use abridge_mail_content::{self as content, Limits};
use abridge_mail_net::SendReceipt;
use abridge_mail_store::{DraftClaim, Envelope, MailboxRole};

use super::approval::Destination;
use super::compose::{SavedMessage, select_draft};
use super::draft_review::{DraftReview, fetch_draft};
use super::filing::Filing;
use super::locate::draft_location;
use super::session;
use crate::mail::account::MailAccount;
use crate::mail::convert;
use crate::mail::error::{MailError, MailResult};

/// Where the sent copy went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Filed {
  /// The server filed it in Sent itself.
  ByServer(SavedMessage),
  /// ABridge appended it to Sent.
  Appended(SavedMessage),
  /// The message was sent but filing the copy failed.
  Failed(MailError),
}

/// A successful submission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SendOutcome {
  /// Recipients the server accepted.
  pub(crate) accepted: Vec<String>,
  /// The server's final reply (`250 2.0.0 Ok: queued as …`).
  pub(crate) response: String,
  pub(crate) sent_copy: Filed,
  /// For a sent draft: whether it was removed from Drafts.
  pub(crate) draft_removed: Option<MailResult<()>>,
}
impl MailAccount {
  /// Submits a composed message (`Purpose::Send` bytes) to `recipients`, then files the copy in Sent.
  pub(crate) fn send_message(
    self: &Arc<Self>,
    message: &[u8],
    recipients: &[String],
    sent: Option<&Destination>,
  ) -> MailResult<SendOutcome> {
    self.require_send()?;
    let receipt = self.submit(&self.settings.address, recipients, message)?;
    Ok(self.file_submission(receipt, message, sent))
  }

  /// Sends the reviewed draft without Bcc. Gmail needs a distinct Message-ID for the Sent copy.
  pub(crate) fn send_draft(
    self: &Arc<Self>,
    message_id: i64,
    review: Option<crate::approval::Review<'_>>,
  ) -> MailResult<(SendOutcome, Envelope)> {
    self.require_send()?;
    let approval = DraftReview::request(self, message_id, true, review)?;
    let sent = approval.as_ref().and_then(|a| a.sent.as_ref());
    let _draft = self.guard_message(message_id)?;
    let detail = self.message_detail(message_id)?;
    let location = draft_location(&detail)?;
    let limits = Limits::default();
    let raw = self.block_on(async {
      let mut guard = self.connected_session().await?;
      let session = session(&mut guard)?;
      let raw = fetch_draft(session, location).await?;
      if let Some(approval) = &approval {
        approval.check(self, location, &raw)?;
        approval.check_removal(self, session).await?;
        if let Some(sent) = sent {
          sent.check_live(session).await?;
        }
      }
      Ok(raw)
    })?;
    let gmail = self.is_gmail();
    let sendable = if gmail {
      content::prepare_gmail_draft_for_sending(&raw, &limits)
    } else {
      content::prepare_draft_for_sending(&raw, &limits)
    }
    .map_err(|error| MailError::content(&error))?;
    let reviewed = &detail.envelope;
    let envelope = convert::envelope(&sendable.headers, detail.internal_date, reviewed.has_attachments);
    if envelope.from != reviewed.from
      || envelope.to != reviewed.to
      || envelope.cc != reviewed.cc
      || envelope.bcc != reviewed.bcc
      || envelope.reply_to != reviewed.reply_to
      || envelope.subject != reviewed.subject
      || detail.size.is_some_and(|size| size != raw.len() as u64)
    {
      return Err(draft_changed());
    }
    let claim = self
      .cache
      .write(|store| store.claim_draft(message_id, location, &raw))
      .map_err(|error| error.to_mail())?;
    drop(raw);
    let from = envelope
      .from
      .first()
      .map_or(self.address(), |from| from.address.as_str());
    let submitted = self.submit_reserved(claim, || {
      if let Some(approval) = &approval {
        approval.commit()?;
      }
      self.submit(from, &sendable.recipients, &sendable.bytes)
    })?;
    let mut outcome = self.file_submission(submitted, &sendable.bytes, sent);
    if gmail && matches!(outcome.sent_copy, Filed::Failed(_)) {
      outcome.draft_removed = Some(Err(MailError::new(
        "draft_retained",
        "the message was sent but its Sent copy is unconfirmed. The draft was kept; do not resend",
      )));
      return Ok((outcome, envelope));
    }
    outcome.draft_removed = Some(self.after_submission(async {
      let mut guard = self.connected_session().await?;
      let session = session(&mut guard)?;
      if let Some(approval) = &approval {
        let current = fetch_draft(session, location).await?;
        approval.check(self, location, &current)?;
      } else {
        select_draft(session, location).await?;
      }
      self
        .remove_draft(session, location.mailbox_id, location.uid, approval.as_ref())
        .await
    }));
    Ok((outcome, envelope))
  }

  /// A cancellation while reserving the draft is a known non-send, like an explicit SMTP refusal.
  pub(in crate::mail) fn submit_reserved(
    &self,
    claim: DraftClaim,
    submit: impl FnOnce() -> MailResult<SendReceipt>,
  ) -> MailResult<SendReceipt> {
    let (key, previous) = match claim {
      DraftClaim::Reserved { key, previous } => (key, previous),
      DraftClaim::Changed => return Err(draft_changed()),
      DraftClaim::Sent => {
        return Err(MailError::new(
          "draft_already_sent",
          "that draft was already sent; check Sent. This request sent nothing",
        ));
      }
      DraftClaim::Unconfirmed => return Err(unconfirmed()),
    };
    let submitted = submit();
    // A failed state update leaves the durable 'unconfirmed' reservation in place, never an invitation to retry.
    let recorded = match &submitted {
      Ok(_) => self.cache.write(|store| store.set_sync_value(&key, "sent")),
      Err(error) if error.code == "send_unconfirmed" => return Err(unconfirmed()),
      Err(_) => self.cache.write(|store| match previous {
        Some(value) => store.set_sync_value(&key, &value),
        None => store.delete_sync_value(&key),
      }),
    };
    if let Err(error) = recorded {
      tracing::warn!(code = error.to_mail().code, "could not update draft submission status");
    }
    submitted
  }

  fn submit(&self, from: &str, recipients: &[String], message: &[u8]) -> MailResult<SendReceipt> {
    let mut started = false;
    let result = self.block_on(async {
      started = true;
      self
        .transport
        .send(&self.settings, from, recipients, message)
        .await
        .map_err(|error| MailError::net_write(&error))
    });
    match result {
      Err(error) if started && error.code == "server_stopping" => Err(unconfirmed()),
      other => other,
    }
  }

  fn file_submission(&self, receipt: SendReceipt, message: &[u8], sent: Option<&Destination>) -> SendOutcome {
    let sent_copy = self
      .after_submission(async { Ok(self.file_sent(message, sent).await) })
      .unwrap_or_else(Filed::Failed);
    SendOutcome {
      accepted: receipt.accepted,
      response: receipt.response,
      sent_copy,
      draft_removed: None,
    }
  }

  fn after_submission<T>(&self, work: impl Future<Output = MailResult<T>>) -> MailResult<T> {
    self.block_on(work).map_err(|error| {
      MailError::new(
        error.code,
        "the message was sent, but cleanup could not be confirmed. Check Sent and Drafts; do not resend",
      )
    })
  }

  async fn file_sent(&self, message: &[u8], expected: Option<&Destination>) -> Filed {
    if self.is_gmail() {
      return self.gmail_sent_copy(message, expected).await;
    }
    let filed = async {
      let mut guard = self.connected_session().await?;
      let session = session(&mut guard)?;
      let sent = self.role_mailbox(session, MailboxRole::Sent, expected, None).await?;
      self
        .file_message(
          session,
          &sent,
          message,
          Filing::Sent {
            reviewed: expected.is_some(),
          },
        )
        .await
    }
    .await;
    match filed {
      Ok((saved, true)) => Filed::ByServer(saved),
      Ok((saved, false)) => Filed::Appended(saved),
      Err(error) => {
        tracing::warn!(code = error.code, "message sent but its copy was not filed in Sent");
        Filed::Failed(MailError::new(
          error.code,
          "the message was sent, but its Sent copy could not be confirmed. Check Sent; do not resend",
        ))
      }
    }
  }

  /// Gmail files its own copy. Never append a replacement, even if the lookup times out.
  async fn gmail_sent_copy(&self, message: &[u8], expected: Option<&Destination>) -> Filed {
    let limits = Limits::default();
    let message_id = content::parse_headers(message, &limits)
      .ok()
      .and_then(|(headers, _)| headers.message_id);
    let found = async {
      let mut guard = self.connected_session().await?;
      let session = session(&mut guard)?;
      let sent = self.role_mailbox(session, MailboxRole::Sent, expected, None).await?;
      let Some(message_id) = message_id else {
        return Ok(None);
      };
      let deadline = tokio::time::Instant::now() + GMAIL_SENT_WAIT;
      loop {
        let selected = session
          .select(&sent.path, None)
          .await
          .map_err(|error| MailError::net(&error))?;
        if expected.is_some() && Some(selected.uidvalidity) != sent.uidvalidity {
          return Err(crate::approval::Refusal::Changed.into());
        }
        let present = session
          .find_by_message_id(&message_id)
          .await
          .map_err(|error| MailError::net(&error))?
          .iter()
          .max();
        if let Some(uid) = present {
          return self
            .file_message(
              session,
              &sent,
              message,
              Filing::Gmail {
                uid,
                reviewed: expected.is_some(),
              },
            )
            .await
            .map(|(saved, _)| Some(saved));
        }
        if tokio::time::Instant::now() >= deadline {
          return Ok(None);
        }
        tokio::time::sleep(GMAIL_SENT_POLL).await;
      }
    }
    .await;
    match found {
      Ok(Some(saved)) if saved.uid.is_some() && saved.message_id.is_some() => Filed::ByServer(saved),
      other => Filed::Failed(MailError::new(
        other.err().map_or("sent_copy_unconfirmed", |error| error.code),
        "the message was sent, but its Gmail Sent copy could not be confirmed. Check Sent; do not resend",
      )),
    }
  }
}

fn unconfirmed() -> MailError {
  MailError::new(
    "send_unconfirmed",
    "the message may have been sent. Check Sent before doing anything else; do not resend",
  )
}

/// Longest wait after SMTP acceptance for Gmail's own Sent copy to appear.
pub(crate) const GMAIL_SENT_WAIT: std::time::Duration = std::time::Duration::from_secs(4);
/// Interval between looks for it.
const GMAIL_SENT_POLL: std::time::Duration = std::time::Duration::from_millis(500);

fn draft_changed() -> MailError {
  MailError::new(
    "draft_changed",
    "that draft changed; review it and save a new draft before sending. Nothing was sent",
  )
}
