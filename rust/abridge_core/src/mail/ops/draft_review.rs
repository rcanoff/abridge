//! Review the actual live draft, not the possibly stale cached subject or addressees.
use abridge_mail_content::{self as content, Address, Limits};
use abridge_mail_net::MailNetError;
use abridge_mail_store::{Location, MailboxRole};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::approval::Destination;
use super::compose::{require_live_uid, select_draft};
use super::locate::draft_location;
use super::session;
use crate::approval::{Refusal, Review};
use crate::mail::account::MailAccount;
use crate::mail::error::{MailError, MailResult};
use crate::mail::transport::Session;

pub(crate) fn preview(
  account: &MailAccount,
  raw: &[u8],
  envelope: &[String],
  bcc: Option<&[Address]>,
) -> MailResult<Value> {
  let parsed = content::parse(raw, &Limits::default()).map_err(|error| MailError::content(&error))?;
  if !parsed.warnings.is_empty() {
    return Err(Refusal::TooLarge.into());
  }
  let addresses = |list: &[Address]| list.iter().map(ToString::to_string).collect::<Vec<_>>();
  let headers = parsed.headers;
  let files = parsed
    .attachments
    .iter()
    .map(|file| {
      json!({
        "name":file.filename, "type":file.mime_type, "bytes":file.size,
      })
    })
    .collect::<Vec<_>>();
  let mut display = json!({"account":account.identifier(), "address":account.address(),
    "reply_to":addresses(&headers.reply_to),"sender":headers.sender.as_ref().map(ToString::to_string),
    "from":addresses(&headers.from),"to":addresses(&headers.to),"cc":addresses(&headers.cc),
    "bcc":addresses(bcc.unwrap_or(&headers.bcc)),"envelope":envelope,
    "subject":headers.subject,"body":parsed.body.markdown,"files":files});
  if let Some(plain) = parsed.plain_source
    && plain.trim() != parsed.body.markdown.trim()
  {
    display["plain_text_alternative"] = json!(plain);
  }
  // The renderer can prefer plain text over HTML. Never render remote markup in the prompt.
  if let Some(html) = parsed.html_source {
    display["html_source"] = json!(html);
  }
  Ok(display)
}

#[derive(PartialEq, Eq)]
pub(super) enum Removal {
  Expunge,
  Move(Destination),
  Mark,
}

impl Removal {
  pub(super) fn current(account: &MailAccount, session: &Session) -> MailResult<Self> {
    if session.capabilities().uidplus() {
      return Ok(Self::Expunge);
    }
    Ok(match account.read(|store| store.mailbox_by_role(MailboxRole::Trash))? {
      Some(trash) => Self::Move(Destination::existing(&trash)),
      None => Self::Mark,
    })
  }

  fn preview(&self) -> Value {
    match self {
      Self::Expunge => json!("Permanently remove draft"),
      Self::Move(target) => target.preview(),
      Self::Mark => json!("Mark draft deleted"),
    }
  }
}

pub(super) struct DraftReview {
  pub sent: Option<Destination>,
  location: Location,
  removal: Removal,
  digest: [u8; 32],
  execution: crate::approval::Execution,
  id: i64,
  copies: Vec<Location>,
  gmail: bool,
}

impl DraftReview {
  pub fn request(
    account: &MailAccount,
    id: i64,
    sending: bool,
    review: Option<Review<'_>>,
  ) -> MailResult<Option<Self>> {
    let Some(review) = review.filter(|r| r.for_account(account.identifier())) else {
      return Ok(None);
    };
    let detail = account.message_detail(id)?;
    let location = draft_location(&detail)?.clone();
    let (raw, removal) = account.block_on(async {
      let mut guard = account.connected_session().await?;
      let session = session(&mut guard)?;
      let raw = fetch_draft(session, &location).await?;
      let removal = Removal::current(account, session)?;
      if let Removal::Move(destination) = &removal {
        destination.check_live(session).await?;
      }
      Ok((raw, removal))
    })?;
    let sent = sending
      .then(|| Destination::filing(account, MailboxRole::Sent))
      .transpose()?;
    let recipients = if sending {
      content::prepare_draft_for_sending(&raw, &Limits::default())
        .map_err(|error| MailError::content(&error))?
        .recipients
    } else {
      Vec::new()
    };
    let mut display = preview(account, &raw, &recipients, None)?;
    display["draft"] = super::approval::message_preview(account, &detail);
    display["remove_draft"] = removal.preview();
    let gmail = account.is_gmail();
    if gmail {
      display["remove_all_draft_copies"] = json!(true);
    }
    if let Some(sent) = &sent {
      display["sent_copy"] = sent.preview();
    }
    let digest = Sha256::digest(&raw).into();
    drop(raw);
    review.present(display)?;
    Ok(Some(Self {
      sent,
      location,
      removal,
      digest,
      execution: review.execution()?,
      id,
      copies: detail.locations,
      gmail,
    }))
  }

  pub fn check(&self, account: &MailAccount, location: &Location, raw: &[u8]) -> MailResult<()> {
    let current = account.message_detail(self.id)?;
    // Non-Gmail caches merge the new Sent copy into the same row by Message-ID. Removal only
    // touches the Drafts UID there. Gmail expunges every label and must match the entire set.
    if *location != self.location
      || self.digest != <[u8; 32]>::from(Sha256::digest(raw))
      || self.gmail != account.is_gmail()
      || !current.locations.contains(&self.location)
      || (self.gmail && self.copies != current.locations)
    {
      return Err(Refusal::Changed.into());
    }
    Ok(())
  }

  pub async fn check_removal(&self, account: &MailAccount, session: &mut Session) -> MailResult<()> {
    self.verify_removal(&Removal::current(account, session)?, session).await
  }

  pub async fn verify_removal(&self, removal: &Removal, session: &mut Session) -> MailResult<()> {
    if *removal != self.removal {
      return Err(Refusal::Changed.into());
    }
    if let Removal::Move(target) = &self.removal {
      target.check_live(session).await?;
    }
    Ok(())
  }

  pub fn commit(&self) -> MailResult<()> {
    self.execution.start().map_err(Into::into)
  }
}

pub(super) async fn fetch_draft(session: &mut Session, location: &Location) -> MailResult<Vec<u8>> {
  select_draft(session, location).await?;
  let raw = session
    .fetch_full(location.uid, Limits::default().max_outgoing_bytes)
    .await
    .map_err(|error| match error {
      MailNetError::MessageNotFound { .. } => MailError::not_on_server(),
      other => MailError::net(&other),
    })?;
  require_live_uid(session, location.uid).await?;
  Ok(raw)
}
