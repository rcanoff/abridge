//! `mail_export_messages`: many messages (by identifiers or everything a `search` matches, at most
//! [`SELECTION_CAP`], oldest first by default) written to a new folder as `.eml` files or PDFs (one combined PDF or
//! one per message), with optional attachment files, a Markdown index, and a zip. Work already done is kept when a
//! message fails or the size cap is reached: those are listed in `skipped`.

use std::sync::Arc;

use abridge_mail_store::MessageDetail;
use jiff::tz::TimeZone;
use serde_json::{Value, json};

use super::args::{self, invalid};
use super::export_dest;
use super::export_index;
use super::export_names::clean;
use super::export_run::{Run, skip};
use super::ident::{self, IdKind};
use super::selection::{SELECTION_CAP, SelectionOrder, resolve_selection};
use super::sync_note::{NoteFor, sync_note};
use crate::mail::account::MailAccount;
use crate::mail::error::{MailError, MailResult};
use crate::mail::runtime::MailRuntime;
use crate::providers::ProviderBridge;

/// Largest export, in bytes of files written (the zip comes on top).
pub(crate) const MAX_EXPORT_TOTAL: u64 = 500 * 1024 * 1024;
/// Most messages a combined PDF numbers by page (each printed on its own, then merged).
pub(crate) const PAGED_MAX: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
  Eml,
  Pdf,
}

/// The output arguments.
pub(crate) struct Options {
  pub format: Format,
  pub combine: bool,
  pub remote_images: bool,
  pub include_attachments: bool,
  pub zip: bool,
  pub destination: Option<String>,
  /// The folder name (and the combined PDF's and zip's), already clean.
  pub title: String,
  pub order: SelectionOrder,
  /// The zone every shown time uses.
  pub zone: TimeZone,
  /// A combined PDF printed one message per part, so the index and `sections` carry start pages.
  pub page_numbers: bool,
}

impl Options {
  pub(crate) fn read(arguments: &Value) -> MailResult<Self> {
    let format = match args::string(arguments, "format").unwrap_or("eml") {
      "eml" => Format::Eml,
      "pdf" => Format::Pdf,
      other => {
        return Err(invalid(format!(
          "format {other:?} is not one of eml, pdf; nothing was written"
        )));
      }
    };
    if format == Format::Eml {
      for key in ["combine", "remote_images"] {
        if arguments.get(key).is_some_and(|value| !value.is_null()) {
          return Err(invalid(format!(
            "{key} applies to format pdf only; an eml file is the message exactly as received. Nothing was written"
          )));
        }
      }
    }
    let zip = match args::string(arguments, "archive").unwrap_or("none") {
      "none" => false,
      "zip" => true,
      other => {
        return Err(invalid(format!(
          "archive {other:?} is not one of none, zip; nothing was written"
        )));
      }
    };
    let order = match args::string(arguments, "order").unwrap_or("oldest") {
      "oldest" => SelectionOrder::Oldest,
      "newest" => SelectionOrder::Newest,
      other => {
        return Err(invalid(format!(
          "order {other:?} is not one of oldest, newest; nothing was written"
        )));
      }
    };
    let zone = export_index::zone(arguments)?;
    let title = match args::string(arguments, "title") {
      Some(text) => clean(text, 60, 120).ok_or_else(|| {
        invalid("title has no usable characters for a folder name; pass another title. Nothing was written")
      })?,
      None => format!(
        "Mail export {}",
        jiff::Timestamp::now()
          .to_zoned(zone.clone())
          .strftime("%Y-%m-%d %H.%M.%S")
      ),
    };
    Ok(Self {
      format,
      combine: args::boolean(arguments, "combine").unwrap_or(true),
      remote_images: args::boolean(arguments, "remote_images").unwrap_or(false),
      include_attachments: args::boolean(arguments, "include_attachments").unwrap_or(false),
      zip,
      destination: args::string(arguments, "destination_directory").map(str::to_owned),
      title,
      order,
      zone,
      page_numbers: false,
    })
  }
}

/// One selected message with its cached detail.
pub(crate) struct Item {
  pub account: Arc<MailAccount>,
  pub detail: MessageDetail,
  pub identifier: String,
}

pub(super) fn export_messages(
  runtime: &MailRuntime,
  arguments: &Value,
  provider: &dyn ProviderBridge,
  review: Option<crate::approval::Review<'_>>,
) -> MailResult<Value> {
  let mut options = Options::read(arguments)?;
  let selection = resolve_selection(runtime, arguments, SELECTION_CAP, options.order)?;
  let mut skipped = Vec::new();
  let mut items = Vec::new();
  for (account, rows) in &selection.groups {
    for &row in rows {
      let identifier = ident::format(IdKind::Message, account.identifier(), row);
      match account.message_detail(row) {
        Ok(detail) => items.push(Item {
          account: account.clone(),
          detail,
          identifier,
        }),
        Err(error) => skipped.push(skip(&identifier, &error)),
      }
    }
  }
  items.sort_by_key(|item| (item.detail.envelope.date, item.detail.id));
  if options.order == SelectionOrder::Newest {
    items.reverse();
  }
  if items.is_empty() {
    return Err(MailError::new(
      "nothing_to_export",
      format!(
        "none of the selected messages could be found ({} skipped); list threads or search again for current \
         identifiers. Nothing was written",
        skipped.len()
      ),
    ));
  }
  let estimate: u64 = items.iter().map(|item| item.detail.size.unwrap_or(0)).sum();
  if estimate > MAX_EXPORT_TOTAL {
    return Err(MailError::new(
      "export_too_large",
      format!(
        "the {} selected messages total about {} MiB, over the {} MiB export limit; narrow the selection (after and \
         before, or fewer identifiers) and export in several calls. Nothing was written",
        items.len(),
        estimate.div_ceil(1024 * 1024),
        MAX_EXPORT_TOTAL / (1024 * 1024)
      ),
    ));
  }
  // One message per printed part, so each message's start page is known; more parts than that would be slow.
  options.page_numbers = options.format == Format::Pdf && options.combine && items.len() <= PAGED_MAX;
  let planned = if let Some(review) =
    review.filter(|r| items.iter().any(|item| r.for_account(item.account.identifier())))
  {
    let plan = export_dest::plan(options.destination.as_deref(), &options.title)?;
    let messages = items
      .iter()
      .map(|item| {
        let mut preview = crate::mail::ops::approval::message_preview(&item.account, &item.detail);
        preview["address"] = json!(item.account.address());
        preview
      })
      .collect::<Vec<_>>();
    review.present(json!({"destination":plan.path,"messages":messages,"format":match options.format {Format::Pdf=>"PDF",Format::Eml=>"EML"},
      "include_attachments":options.include_attachments,"remote_images":options.remote_images,"zip":options.zip, "combine":options.combine}))?;
    for item in &items {
      let now = item
        .account
        .readable_message(item.detail.id)
        .map_err(|_| crate::approval::Refusal::Changed)?;
      if now.envelope != item.detail.envelope
        || now.locations != item.detail.locations
        || now.locations.iter().any(|location| location.uidvalidity.is_none())
      {
        return Err(crate::approval::Refusal::Changed.into());
      }
    }
    review.commit()?;
    Some(plan)
  } else {
    None
  };
  let accounts = selection.groups.iter().map(|(account, _)| account.identifier());
  let destination = export_dest::create(
    options.destination.as_deref(),
    &options.title,
    accounts,
    options.include_attachments,
    planned,
  )?;
  let mut run = Run::new(&destination, &options, provider, items.len());
  for window in items.chunks(super::export_run::WINDOW) {
    run.window(window, &mut skipped);
  }
  let mut response = run.finish();
  response["matched"] = json!(selection.matched);
  if let Some(search) = arguments.get("search").filter(|search| search.is_object()) {
    let accounts = args::accounts(runtime, search)?;
    if let Some(note) = export_sync_note(&accounts, args::string(search, "query").is_some()) {
      response["sync_note"] = json!(note);
    }
  }
  if selection.capped {
    response["selection_capped"] = json!(true);
    response["remaining"] = json!(selection.remaining);
    let last = items.last().map_or(0, |item| item.detail.envelope.date);
    let (bound, word) = match options.order {
      SelectionOrder::Oldest => ("after", "oldest"),
      SelectionOrder::Newest => ("before", "newest"),
    };
    let instant = jiff::Timestamp::from_second(last)
      .map(|time| time.to_string())
      .unwrap_or_default();
    response["selection_hint"] = json!(format!(
      "only the {word} {SELECTION_CAP} of {} matching messages were selected; to export the rest, call again with \
       search.{bound} set to {instant} (the last message exported here), or narrow the search",
      selection.matched
    ));
  }
  if !skipped.is_empty() {
    response["skipped"] = Value::Array(skipped);
  }
  Ok(response)
}

/// The note a `search` export carries while `accounts` are still syncing: what the cache lacks may be missing from
/// the export (by body text too when the search has a `query`).
pub(crate) fn export_sync_note(accounts: &[Arc<MailAccount>], has_query: bool) -> Option<String> {
  let kind = if has_query { NoteFor::Search } else { NoteFor::Filters };
  let note = sync_note(accounts, kind)?;
  let missing = if has_query {
    "mail that would match only by body text, or mail not listed yet,"
  } else {
    "mail not listed yet"
  };
  Some(format!(
    "{note}. This export holds what matched in the cache now, so {missing} may be missing; before handing it on \
     as complete, wait until mail_list_accounts shows no sync_note and export again"
  ))
}
