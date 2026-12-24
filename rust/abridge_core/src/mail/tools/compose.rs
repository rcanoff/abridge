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
use crate::approval::{Execution, Refusal, Review};
use crate::mail::account::MailAccount;
use crate::mail::error::{MailError, MailResult};
use crate::mail::ops::{approval::Destination, draft_review};
use crate::mail::runtime::MailRuntime;

const NOTHING: &str = "Nothing was saved or sent";

/// A composed message and who it goes to.
pub(super) struct Prepared {
  pub(super) account: Arc<MailAccount>,
  /// The `From` the message carries.
  pub(super) from: Address,
  pub(super) composed: Composed,
  pub(super) to: Vec<Address>,
  pub(super) cc: Vec<Address>,
  pub(super) bcc: Vec<Address>,
  pub(super) approval: Option<(Destination, Execution)>,
}

fn authorize(
  review: Review<'_>,
  account: &MailAccount,
  composed: &Composed,
  bcc: &[Address],
  purpose: Purpose,
  sources: Vec<Value>,
) -> MailResult<(Destination, Execution)> {
  let role = match purpose {
    Purpose::Draft => abridge_mail_store::MailboxRole::Drafts,
    Purpose::Send => abridge_mail_store::MailboxRole::Sent,
  };
  let target = Destination::filing(account, role)?;
  let mut display = draft_review::preview(account, &composed.bytes, &composed.recipients, Some(bcc))?;
  // Compose preserves the file order and appends the original forward's attachments last.
  let files = display["files"].as_array_mut().ok_or(Refusal::Changed)?;
  if files.len() != sources.len() {
    return Err(Refusal::Changed.into());
  }
  for (file, source) in files.iter_mut().zip(sources) {
    file["source"] = source;
  }
  display["destination"] = target.preview();
  review.present(display)?;
  target.check(account)?;
  Ok((target, review.execution()?))
}

enum Mode {
  New,
  Reply { row: i64, all: bool },
  Forward { row: i64, attachments: bool },
}

/// Composes from the arguments of `mail_create_draft` or `mail_send_message`. Checks the account's permission for
/// `purpose` before anything is fetched.
pub(super) fn prepare(
  runtime: &MailRuntime,
  arguments: &Value,
  purpose: Purpose,
  review: Option<Review<'_>>,
) -> MailResult<Prepared> {
  let (account, mode) = account_and_mode(runtime, arguments)?;
  match purpose {
    Purpose::Draft => account.require_write()?,
    Purpose::Send => account.require_send()?,
  }
  let chosen_from = match args::string(arguments, "from") {
    Some(text) => Some(
      account
        .sending_address(text)
        .ok_or_else(|| from_not_allowed(std::slice::from_ref(&account)))?
        .to_owned(),
    ),
    None => None,
  };
  let body = arguments
    .get("body")
    .and_then(Value::as_str)
    .filter(|body| !body.trim().is_empty())
    .ok_or_else(|| invalid(format!("pass body as Markdown. {NOTHING}")))?;
  let mut to = addresses(arguments, "to")?;
  let mut cc = addresses(arguments, "cc")?;
  let bcc = addresses(arguments, "bcc")?;
  let review = review.filter(|r| r.for_account(account.identifier()));
  let mut sources = review.map(|_| Vec::new());
  let mut attachments = files::read_attachments(runtime, &args::strings(arguments, "attachment_paths"), &mut sources)?;
  attachments.extend(attached::messages(
    runtime,
    &args::strings(arguments, "attach_message_identifiers"),
    &mut sources,
  )?);
  attachments.extend(attached::attachments(
    runtime,
    &args::strings(arguments, "attach_attachment_identifiers"),
    &mut sources,
  )?);
  let limits = Limits::default();
  let mut outgoing = Outgoing {
    bcc: bcc.clone(),
    body_markdown: body.to_owned(),
    attachments,
    date: now(),
    purpose,
    ..Outgoing::default()
  };
  let mut original_from = None;
  match mode {
    Mode::New => {
      outgoing.subject = args::string(arguments, "subject").unwrap_or_default().to_owned();
    }
    Mode::Reply { row, all } => {
      let original = original(&account, row, &limits)?;
      original_from = default_from(&account, &original);
      let recipients = content::reply_recipients(&original.headers, account.own_addresses(), all);
      to = recipients.to;
      cc = recipients.cc;
      outgoing.subject = original.headers.subject.clone().unwrap_or_default();
      outgoing.reply = Some(ReplyContext::from_message(&original));
    }
    Mode::Forward { row, attachments } => {
      let original = original(&account, row, &limits)?;
      original_from = default_from(&account, &original);
      outgoing.subject = original.headers.subject.clone().unwrap_or_default();
      let forward = ForwardContext::from_message(&original, attachments);
      if let Some(sources) = &mut sources {
        for (index, _) in forward.attachments.iter().enumerate() {
          sources.push(serde_json::json!({"forwarded_message":ident::format(IdKind::Message, account.identifier(), row),"part":index+1}));
        }
      }
      outgoing.forward = Some(forward);
    }
  }
  let forwarded = outgoing.forward.iter().flat_map(|forward| forward.attachments.iter());
  attached::check_total(outgoing.attachments.iter().chain(forwarded))?;
  let from_address = chosen_from
    .or(original_from)
    .unwrap_or_else(|| account.address().to_owned());
  let from = Address::new(account.sender_name().as_deref(), &from_address);
  outgoing.message_id_domain = from_address
    .rsplit_once('@')
    .map(|(_, domain)| domain)
    .unwrap_or_default()
    .to_owned();
  outgoing.from = from.clone();
  outgoing.to.clone_from(&to);
  outgoing.cc.clone_from(&cc);
  let composed = content::compose(&outgoing, &limits).map_err(|error| MailError::compose(&error))?;
  let approval = review
    .map(|review| authorize(review, &account, &composed, &bcc, purpose, sources.unwrap_or_default()))
    .transpose()?;
  Ok(Prepared {
    approval,
    account,
    from,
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
      (Some(text), _) => ident::resolve_source(runtime, IdKind::Message, text)?,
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
    let (account, row) = ident::resolve_source(runtime, IdKind::Message, text)?;
    let attachments = args::boolean(arguments, "include_attachments").unwrap_or(true);
    if attachments && !runtime.allows(account.identifier(), crate::tools::TOOL_MAIL_GET_ATTACHMENT) {
      return Err(MailError::access_denied());
    }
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
    None => match (args::string(arguments, "account"), args::string(arguments, "from")) {
      (None, Some(from)) if runtime.accounts().len() > 1 => runtime
        .accounts()
        .iter()
        .find(|account| account.sending_address(from).is_some())
        .cloned()
        .ok_or_else(|| from_not_allowed(runtime.accounts()))?,
      _ => args::single_account(runtime, arguments)?,
    },
  };
  Ok((account, mode))
}

/// The `From` a reply or forward defaults to: the original's own From (following up on one's own message), else the
/// first of the account's addresses the original was sent to (To, then Cc); `None` falls back to the main address.
fn default_from(account: &MailAccount, original: &ParsedMessage) -> Option<String> {
  let headers = &original.headers;
  headers
    .from
    .iter()
    .chain(&headers.to)
    .chain(&headers.cc)
    .find_map(|address| account.sending_address(&address.address))
    .map(str::to_owned)
}

/// `from` is not an address any of `accounts` may send as.
fn from_not_allowed(accounts: &[Arc<MailAccount>]) -> MailError {
  let allowed = accounts
    .iter()
    .flat_map(|account| account.sending_addresses())
    .collect::<Vec<_>>()
    .join(", ");
  MailError::new(
    "from_not_allowed",
    format!("from must be the account's address or one of its aliases: {allowed}. {NOTHING}"),
  )
}

/// The message a reply to a thread answers: its newest message not written by the account owner (drafts skipped).
fn thread_reply_target(runtime: &MailRuntime, text: &str) -> MailResult<(Arc<MailAccount>, i64)> {
  let (account, thread) = ident::resolve_source(runtime, IdKind::Thread, text)?;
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
    .filter(|message| !message.envelope.from.iter().any(|from| account.is_own(&from.address)))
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
