//! The time convention of an export and its Markdown index. Every time an export shows (the PDF header block, the
//! index, file names) is the same instant in one zone: the `time_zone` argument, else the `search`'s `time_zone`,
//! else the server Mac's zone, always with its numeric offset (`2026-11-27 14:50 -05:00`).

use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde_json::Value;

use super::args::{self, invalid};
use crate::mail::error::MailResult;

/// The export's zone: `time_zone`, else `search.time_zone`, else the server Mac's.
pub(crate) fn zone(arguments: &Value) -> MailResult<TimeZone> {
  let named = args::string(arguments, "time_zone").or_else(|| {
    arguments
      .get("search")
      .and_then(|search| args::string(search, "time_zone"))
  });
  match named {
    Some(name) => TimeZone::get(name).map_err(|_| {
      invalid(format!(
        "time_zone {name:?} is not a known IANA time zone (such as America/New_York); nothing was written"
      ))
    }),
    None => Ok(TimeZone::system()),
  }
}

/// How the zone is named in the index: its IANA name, else its offset now.
pub(crate) fn zone_label(zone: &TimeZone) -> String {
  zone
    .iana_name()
    .map(str::to_owned)
    .unwrap_or_else(|| format_time(Timestamp::now().as_second(), zone, "UTC%:z"))
}

/// `YYYY-MM-DD` of a Unix time in `zone`.
pub(crate) fn day(seconds: i64, zone: &TimeZone) -> String {
  format_time(seconds, zone, "%Y-%m-%d")
}

/// `YYYY-MM-DD HH:MM ±HH:MM` of a Unix time in `zone`.
pub(crate) fn stamp(seconds: i64, zone: &TimeZone) -> String {
  format_time(seconds, zone, "%Y-%m-%d %H:%M %:z")
}

fn format_time(seconds: i64, zone: &TimeZone, pattern: &str) -> String {
  Timestamp::from_second(seconds)
    .map(|time| time.to_zoned(zone.clone()).strftime(pattern).to_string())
    .unwrap_or_default()
}

/// One row of the index.
pub(crate) struct IndexRow {
  pub number: usize,
  pub date: i64,
  pub from: String,
  pub subject: String,
  pub message_identifier: String,
  pub file: String,
  /// In a combined PDF: (start page, page count).
  pub pages: Option<(u64, u64)>,
  /// Attachment files saved for the message, relative to the export folder.
  pub attachments: Vec<String>,
}

/// The Markdown index: a heading, the zone, then one table row per message, with a Pages column when page
/// numbers are known and an Attachments column when attachment files were saved.
pub(crate) fn index_markdown(title: &str, rows: &[IndexRow], zone: &TimeZone) -> String {
  let pages = rows.iter().any(|row| row.pages.is_some());
  let attachments = rows.iter().any(|row| !row.attachments.is_empty());
  let count = match rows.len() {
    1 => "1 message".to_owned(),
    n => format!("{n} messages"),
  };
  let mut text = format!(
    "# {}\n\n{count}. Times are in {} with their UTC offset.\n\n| # | Date | From | Subject | Message identifier | \
     File |",
    cell(title),
    zone_label(zone)
  );
  let mut rule = String::from("\n|---|---|---|---|---|---|");
  for (shown, name) in [(pages, "Pages"), (attachments, "Attachments")] {
    if shown {
      text.push_str(&format!(" {name} |"));
      rule.push_str("---|");
    }
  }
  text.push_str(&rule);
  text.push('\n');
  for row in rows {
    text.push_str(&format!(
      "| {} | {} | {} | {} | {} | {} |",
      row.number,
      stamp(row.date, zone),
      cell(&row.from),
      cell(&row.subject),
      row.message_identifier,
      cell(&row.file)
    ));
    if pages {
      let span = match row.pages {
        Some((start, 1)) => start.to_string(),
        Some((start, count)) => format!("{start}–{}", start + count.saturating_sub(1)),
        None => String::new(),
      };
      text.push_str(&format!(" {span} |"));
    }
    if attachments {
      let list: Vec<String> = row.attachments.iter().map(|path| cell(path)).collect();
      text.push_str(&format!(" {} |", list.join("<br>")));
    }
    text.push('\n');
  }
  text
}

/// Text safe in one Markdown table cell: control characters become spaces, whitespace collapses, `|` is escaped.
fn cell(text: &str) -> String {
  text
    .chars()
    .map(|c| if c.is_control() { ' ' } else { c })
    .collect::<String>()
    .split_whitespace()
    .collect::<Vec<_>>()
    .join(" ")
    .replace('|', "\\|")
    .replace('<', "&lt;")
}
