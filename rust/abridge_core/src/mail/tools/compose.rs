//! Composing a draft or a message to send from tool arguments: a new message, a reply (recipients from the
//! original), or a forward (the original's text and, by default, its attachments), with files from the server Mac.
//! Nothing is saved or sent here; every error says so.

mod attached;
mod files;

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use abridge_mail_content::{
  self as content, Address, AddressError, ComposeError, Composed, ForwardContext, Limits, Outgoing, ParsedMessage,
  Purpose, ReplyContext,
};
use serde_json::Value;

use super::args::{self, invalid};
use super::ident::{self, IdKind};
use crate::mail::account::MailAccount;
use crate::mail::error::{MailError, MailResult};
use crate::mail::runtime::MailRuntime;

const NOTHING: &str = "Nothing was saved or sent";

/// A composed message and who it goes to.
pub(super) struct Prepared {
  pub(super) account: Arc<MailAccount>,
  pub(super) composed: Composed,
  pub(super) to: Vec<Address>,
  pub(super) cc: Vec<Address>,
  pub(super) bcc: Vec<Address>,
}

enum Mode {
  New,
  Reply { row: i64, all: bool },
  Forward { row: i64, attachments: bool },
}

/// Composes from the arguments of `mail_create_draft` or `mail_send_message`. Checks the account's permission for
/// `purpose` before anything is fetched.
pub(super) fn prepare(runtime: &MailRuntime, arguments: &Value, purpose: Purpose) -> MailResult<Prepared> {
  let (account, mode) = account_and_mode(runtime, arguments)?;
  match purpose {
    Purpose::Draft => account.require_write()?,
    Purpose::Send => account.require_send()?,
  }
  let body = arguments
    .get("body")
    .and_then(Value::as_str)
    .filter(|body| !body.trim().is_empty())
    .ok_or_else(|| invalid(format!("pass body as Markdown. {NOTHING}")))?;
  let mut to = addresses(arguments, "to")?;
  let mut cc = addresses(arguments, "cc")?;
  let bcc = addresses(arguments, "bcc")?;
  let mut attachments = files::read_attachments(&args::strings(arguments, "attachment_paths"))?;
  attachments.extend(attached::messages(
    runtime,
    &args::strings(arguments, "attach_message_identifiers"),
  )?);
  attachments.extend(attached::attachments(
    runtime,
    &args::strings(arguments, "attach_attachment_identifiers"),
  )?);
  let limits = Limits::default();
  let mut outgoing = Outgoing {
    from: Address::new(account.sender_name().as_deref(), account.address()),
    bcc: bcc.clone(),
    body_markdown: body.to_owned(),
    attachments,
    date: now(),
    message_id_domain: account
      .address()
      .rsplit_once('@')
      .map(|(_, domain)| domain)
      .unwrap_or_default()
      .to_owned(),
    purpose,
    ..Outgoing::default()
  };
  match mode {
    Mode::New => {
      outgoing.subject = args::string(arguments, "subject").unwrap_or_default().to_owned();
    }
    Mode::Reply { row, all } => {
      let original = original(&account, row, &limits)?;
      let recipients = content::reply_recipients(&original.headers, &[account.address().to_owned()], all);
      to = recipients.to;
      cc = recipients.cc;
      outgoing.subject = original.headers.subject.clone().unwrap_or_default();
      outgoing.reply = Some(ReplyContext::from_message(&original));
    }
    Mode::Forward { row, attachments } => {
      let original = original(&account, row, &limits)?;
      outgoing.subject = original.headers.subject.clone().unwrap_or_default();
      outgoing.forward = Some(ForwardContext::from_message(&original, attachments));
    }
  }
  let forwarded = outgoing.forward.iter().flat_map(|forward| forward.attachments.iter());
  attached::check_total(outgoing.attachments.iter().chain(forwarded))?;
  outgoing.to.clone_from(&to);
  outgoing.cc.clone_from(&cc);
  let composed = content::compose(&outgoing, &limits).map_err(|error| MailError::compose(&error))?;
  Ok(Prepared {
    account,
    composed,
    to,
    cc,
    bcc,
  })
}

/// Applies the argument rules and picks the account: the original's for a reply or forward, else `account` or the
/// only account.
fn account_and_mode(runtime: &MailRuntime, arguments: &Value) -> MailResult<(Arc<MailAccount>, Mode)> {
  let reply = args::string(arguments, "reply_to_message_identifier");
  let reply_thread = args::string(arguments, "reply_to_thread_identifier");
  let forward = args::string(arguments, "forward_message_identifier");
  let given = |key: &str| arguments.get(key).is_some_and(|value| !value.is_null());
  let has_list = |key: &str| !args::strings(arguments, key).is_empty();
  if [reply.is_some(), reply_thread.is_some(), forward.is_some()]
    .iter()
    .filter(|set| **set)
    .count()
    > 1
  {
    return Err(invalid(format!(
      "pass one of reply_to_message_identifier, reply_to_thread_identifier, or forward_message_identifier. \
       {NOTHING}"
    )));
  }
  let replying = reply.is_some() || reply_thread.is_some();
  if !replying && args::boolean(arguments, "reply_all") == Some(true) {
    return Err(invalid(format!(
      "reply_all applies only with reply_to_message_identifier or reply_to_thread_identifier. {NOTHING}"
    )));
  }
  if forward.is_none() && given("include_attachments") {
    return Err(invalid(format!(
      "include_attachments applies only with forward_message_identifier. {NOTHING}"
    )));
  }
  let subject = args::string(arguments, "subject").is_some();
  let (original, mode) = if replying {
    if has_list("to") || has_list("cc") || subject {
      return Err(invalid(format!(
        "a reply takes its recipients and subject from the original; leave out to, cc and subject (bcc is allowed, reply_all adds the other recipients). {NOTHING}"
      )));
    }
    let (account, row) = match (reply, reply_thread) {
      (Some(text), _) => ident::resolve(runtime, IdKind::Message, text)?,
      (None, Some(text)) => thread_reply_target(runtime, text)?,
      (None, None) => return Err(invalid(format!("pass the message to reply to. {NOTHING}"))),
    };
    let all = args::boolean(arguments, "reply_all").unwrap_or(false);
    (Some(account), Mode::Reply { row, all })
  } else if let Some(text) = forward {
    if !has_list("to") {
      return Err(invalid(format!("a forward needs to: pass who receives it. {NOTHING}")));
    }
    if subject {
      return Err(invalid(format!(
        "a forward keeps the original subject with Fwd:; leave out subject. {NOTHING}"
      )));
    }
    let (account, row) = ident::resolve(runtime, IdKind::Message, text)?;
    let attachments = args::boolean(arguments, "include_attachments").unwrap_or(true);
    (Some(account), Mode::Forward { row, attachments })
  } else {
    if !has_list("to") && !has_list("cc") && !has_list("bcc") {
      return Err(invalid(format!(
        "pass at least one recipient in to, cc or bcc. {NOTHING}"
      )));
    }
    if !subject {
      return Err(invalid(format!("pass subject. {NOTHING}")));
    }
    (None, Mode::New)
  };
  let account = match original {
    Some(account) => {
      if let Some(reference) = args::string(arguments, "account")
        && !account.matches(reference)
      {
        return Err(invalid(format!(
          "the original message belongs to {}; leave out account or pass that one. {NOTHING}",
          account.address()
        )));
      }
      account
    }
    None => args::single_account(runtime, arguments)?,
  };
  Ok((account, mode))
}

/// The message a reply to a thread answers: its newest message not written by the account owner (drafts skipped).
fn thread_reply_target(runtime: &MailRuntime, text: &str) -> MailResult<(Arc<MailAccount>, i64)> {
  let (account, thread) = ident::resolve(runtime, IdKind::Thread, text)?;
  let detail = account.read(|store| store.thread(thread))?.ok_or_else(|| {
    MailError::new(
      "thread_not_found",
      format!("no cached thread {text:?}; list threads or search again for current identifiers. {NOTHING}"),
    )
  })?;
  let own = account.address();
  detail
    .messages
    .iter()
    .filter(|message| !message.flags.draft)
    .filter(|message| {
      !message
        .envelope
        .from
        .iter()
        .any(|from| from.address.eq_ignore_ascii_case(own))
    })
    .max_by_key(|message| (message.envelope.date, message.id))
    .map(|message| (account.clone(), message.id))
    .ok_or_else(|| {
      invalid(format!(
        "every message in {text} is from {own}; pass reply_to_message_identifier to answer one of them. {NOTHING}"
      ))
    })
}

/// The original message, parsed from its source on the server.
fn original(account: &Arc<MailAccount>, row: i64, limits: &Limits) -> MailResult<ParsedMessage> {
  let raw = account.fetch_raw(row, limits.max_message_bytes)?;
  content::parse(&raw, limits).map_err(|error| MailError::content(&error))
}

/// Addresses of a list argument; an entry may hold several, separated by commas.
fn addresses(arguments: &Value, field: &'static str) -> MailResult<Vec<Address>> {
  let mut list = Vec::new();
  for text in args::strings(arguments, field) {
    let parsed = Address::parse_list(&text).map_err(|reason| address_error(field, &text, reason))?;
    list.extend(parsed);
  }
  Ok(list)
}

fn address_error(field: &'static str, value: &str, reason: AddressError) -> MailError {
  let error = if matches!(reason, AddressError::ControlCharacter) {
    ComposeError::HeaderInjection { field }
  } else {
    ComposeError::InvalidAddress {
      field,
      value: value.escape_debug().take(100).collect(),
      reason,
    }
  };
  MailError::compose(&error)
}

fn now() -> i64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map_or(0, |elapsed| i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX))
}
