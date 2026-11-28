//! `text/calendar` (iCalendar) invitations summarized as Markdown: what, when, where, who.

use crate::address::Address;
use crate::datetime::{civil_from_days, days_from_civil};
use crate::text::{clean_header_text, truncate_chars};

const MAX_ATTENDEES_SHOWN: usize = 20;
const MAX_FIELD_CHARS: usize = 500;

/// One attendee and their answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attendee {
  /// The attendee.
  pub address: Address,
  /// Their answer, lowercase words: `accepted`, `declined`, `tentative`, `needs action`, `delegated`.
  pub status: Option<String>,
}

/// The first event of a calendar part, summarized.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CalendarInvite {
  /// iTIP method: `REQUEST`, `CANCEL`, `REPLY`, `PUBLISH`, `COUNTER`, ...
  pub method: Option<String>,
  /// Event `UID`, for matching replies and updates.
  pub uid: Option<String>,
  /// Event title.
  pub summary: Option<String>,
  /// Human-readable time range, such as `2026-12-03 15:00–16:00 UTC` or `2026-12-03 (all day)`.
  pub when: Option<String>,
  /// Raw `RRULE` when the event repeats.
  pub recurrence: Option<String>,
  /// Event location.
  pub location: Option<String>,
  /// Video call or event link (`URL`, Google Meet or Teams properties).
  pub link: Option<String>,
  /// Organizer.
  pub organizer: Option<Address>,
  /// Attendees in the order listed.
  pub attendees: Vec<Attendee>,
  /// Event `STATUS`: `CONFIRMED`, `TENTATIVE`, `CANCELLED`.
  pub status: Option<String>,
  /// Number of events in the part.
  pub event_count: usize,
  /// The summary as Markdown, as placed at the top of the message body.
  pub markdown: String,
}

struct Property {
  name: String,
  params: Vec<(String, String)>,
  value: String,
}

impl Property {
  fn param(&self, name: &str) -> Option<&str> {
    self
      .params
      .iter()
      .find(|(key, _)| key.eq_ignore_ascii_case(name))
      .map(|(_, value)| value.as_str())
  }
}

fn unfold(text: &str) -> Vec<String> {
  let mut lines: Vec<String> = Vec::new();
  for raw in text.split('\n') {
    let raw = raw.strip_suffix('\r').unwrap_or(raw);
    if let Some(continuation) = raw.strip_prefix([' ', '\t'])
      && let Some(last) = lines.last_mut()
    {
      last.push_str(continuation);
      continue;
    }
    lines.push(raw.to_string());
  }
  lines
}

fn parse_property(line: &str) -> Option<Property> {
  let mut in_quotes = false;
  let mut value_start = None;
  for (index, c) in line.char_indices() {
    match c {
      '"' => in_quotes = !in_quotes,
      ':' if !in_quotes => {
        value_start = Some(index);
        break;
      }
      _ => {}
    }
  }
  let colon = value_start?;
  let head = line.get(..colon)?;
  let value = line.get(colon + 1..)?.to_string();
  let mut segments = split_params(head).into_iter();
  let name = segments.next()?.to_ascii_uppercase();
  let params = segments
    .filter_map(|segment| {
      let (key, value) = segment.split_once('=')?;
      Some((key.to_ascii_uppercase(), value.trim_matches('"').to_string()))
    })
    .collect();
  Some(Property { name, params, value })
}

fn split_params(head: &str) -> Vec<&str> {
  let mut parts = Vec::new();
  let mut in_quotes = false;
  let mut start = 0;
  for (index, c) in head.char_indices() {
    match c {
      '"' => in_quotes = !in_quotes,
      ';' if !in_quotes => {
        parts.push(head.get(start..index).unwrap_or_default());
        start = index + 1;
      }
      _ => {}
    }
  }
  parts.push(head.get(start..).unwrap_or_default());
  parts
}

fn unescape(value: &str) -> String {
  let mut out = String::with_capacity(value.len());
  let mut chars = value.chars();
  while let Some(c) = chars.next() {
    if c == '\\' {
      match chars.next() {
        Some('n' | 'N') => out.push('\n'),
        Some(other) => out.push(other),
        None => {}
      }
    } else {
      out.push(c);
    }
  }
  out
}

fn text_value(property: &Property) -> Option<String> {
  let value = clean_header_text(&unescape(&property.value), MAX_FIELD_CHARS);
  (!value.is_empty()).then_some(value)
}

fn mailbox(property: &Property) -> Address {
  let value = property.value.trim();
  let address = value
    .get(..7)
    .filter(|scheme| scheme.eq_ignore_ascii_case("mailto:"))
    .and(value.get(7..))
    .unwrap_or(value);
  let name = property
    .param("CN")
    .map(|name| clean_header_text(name, MAX_FIELD_CHARS));
  Address::new(name.as_deref(), &clean_header_text(address, MAX_FIELD_CHARS))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Zone {
  Utc,
  Named(String),
  Floating,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Moment {
  days: i64,
  minutes: Option<i64>,
  zone: Zone,
}

fn digits(text: &str, range: std::ops::Range<usize>) -> Option<i64> {
  text
    .get(range)
    .filter(|part| part.chars().all(|c| c.is_ascii_digit()))
    .and_then(|part| part.parse().ok())
}

fn parse_moment(property: &Property) -> Option<Moment> {
  let value = property.value.trim();
  let year = digits(value, 0..4)?;
  let month = u32::try_from(digits(value, 4..6)?)
    .ok()
    .filter(|month| (1..=12).contains(month))?;
  let day = u32::try_from(digits(value, 6..8)?)
    .ok()
    .filter(|day| (1..=31).contains(day))?;
  let days = days_from_civil(year, month, day);
  let date_only = property
    .param("VALUE")
    .is_some_and(|kind| kind.eq_ignore_ascii_case("DATE"))
    || value.len() == 8;
  if date_only {
    return Some(Moment {
      days,
      minutes: None,
      zone: Zone::Floating,
    });
  }
  let hour = digits(value, 9..11)?;
  let minute = digits(value, 11..13)?;
  let zone = if value.ends_with(['Z', 'z']) {
    Zone::Utc
  } else if let Some(tzid) = property.param("TZID") {
    Zone::Named(clean_header_text(tzid, 100))
  } else {
    Zone::Floating
  };
  Some(Moment {
    days,
    minutes: Some(hour * 60 + minute),
    zone,
  })
}

/// Minutes in an ISO 8601 duration such as `PT1H30M` or `P1D`.
fn parse_duration_minutes(value: &str) -> Option<i64> {
  let value = value.trim();
  let (negative, value) = match value.strip_prefix('-') {
    Some(rest) => (true, rest),
    None => (false, value.strip_prefix('+').unwrap_or(value)),
  };
  let value = value.strip_prefix('P')?;
  let mut minutes = 0i64;
  let mut number = String::new();
  let mut in_time = false;
  for c in value.chars() {
    match c {
      '0'..='9' => number.push(c),
      'T' => in_time = true,
      'W' | 'D' | 'H' | 'M' | 'S' => {
        let n: i64 = number.parse().ok()?;
        number.clear();
        minutes += match (c, in_time) {
          ('W', _) => n * 7 * 24 * 60,
          ('D', _) => n * 24 * 60,
          ('H', true) => n * 60,
          ('M', true) => n,
          ('S', true) => n / 60,
          _ => return None,
        };
      }
      _ => return None,
    }
  }
  Some(if negative { -minutes } else { minutes })
}

fn add_minutes(moment: &Moment, minutes: i64) -> Moment {
  match moment.minutes {
    Some(start) => {
      let total = moment.days * 1440 + start + minutes;
      Moment {
        days: total.div_euclid(1440),
        minutes: Some(total.rem_euclid(1440)),
        zone: moment.zone.clone(),
      }
    }
    None => Moment {
      days: moment.days + minutes.div_euclid(1440),
      minutes: None,
      zone: moment.zone.clone(),
    },
  }
}

fn format_date(days: i64) -> String {
  let (year, month, day) = civil_from_days(days);
  format!("{year:04}-{month:02}-{day:02}")
}

fn format_time(minutes: i64) -> String {
  format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

fn zone_suffix(zone: &Zone) -> String {
  match zone {
    Zone::Utc => " UTC".to_string(),
    Zone::Named(name) => format!(" ({name})"),
    Zone::Floating => String::new(),
  }
}

fn format_moment(moment: &Moment) -> String {
  match moment.minutes {
    Some(minutes) => format!(
      "{} {}{}",
      format_date(moment.days),
      format_time(minutes),
      zone_suffix(&moment.zone)
    ),
    None => format_date(moment.days),
  }
}

fn format_when(start: &Moment, end: Option<&Moment>) -> String {
  match (start.minutes, end) {
    (None, end) => {
      let last = end.map(|end| end.days - 1).filter(|last| *last > start.days);
      match last {
        Some(last) => format!("{} – {} (all day)", format_date(start.days), format_date(last)),
        None => format!("{} (all day)", format_date(start.days)),
      }
    }
    (Some(start_minutes), Some(end)) => match end.minutes {
      Some(end_minutes) if end.days == start.days && end.zone == start.zone => format!(
        "{} {}–{}{}",
        format_date(start.days),
        format_time(start_minutes),
        format_time(end_minutes),
        zone_suffix(&start.zone)
      ),
      _ => format!("{} – {}", format_moment(start), format_moment(end)),
    },
    (Some(_), None) => format_moment(start),
  }
}

fn status_word(partstat: &str) -> String {
  partstat.to_ascii_lowercase().replace('-', " ")
}

/// Summarizes the first event of an iCalendar part; `None` when it has no event.
pub(crate) fn summarize(text: &str) -> Option<CalendarInvite> {
  let mut invite = CalendarInvite::default();
  let mut depth_in_event = false;
  let mut nested = 0usize;
  let mut start = None;
  let mut end = None;
  let mut duration = None;
  let mut seen_event = false;
  for line in unfold(text) {
    let Some(property) = parse_property(&line) else {
      continue;
    };
    match (
      property.name.as_str(),
      property.value.trim().to_ascii_uppercase().as_str(),
    ) {
      ("BEGIN", "VEVENT") => {
        invite.event_count += 1;
        depth_in_event = !seen_event;
        seen_event = true;
        continue;
      }
      ("END", "VEVENT") => {
        depth_in_event = false;
        continue;
      }
      ("BEGIN", _) if depth_in_event => {
        nested += 1;
        continue;
      }
      ("END", _) if depth_in_event && nested > 0 => {
        nested -= 1;
        continue;
      }
      _ => {}
    }
    if property.name == "METHOD" && !depth_in_event {
      invite.method = text_value(&property).map(|method| method.to_ascii_uppercase());
      continue;
    }
    if !depth_in_event || nested > 0 {
      continue;
    }
    match property.name.as_str() {
      "UID" => invite.uid = text_value(&property),
      "SUMMARY" => invite.summary = text_value(&property),
      "LOCATION" => invite.location = text_value(&property),
      "STATUS" => invite.status = text_value(&property).map(|status| status.to_ascii_uppercase()),
      "RRULE" => invite.recurrence = text_value(&property),
      "DTSTART" => start = parse_moment(&property),
      "DTEND" => end = parse_moment(&property),
      "DURATION" => duration = parse_duration_minutes(&property.value),
      "ORGANIZER" => invite.organizer = Some(mailbox(&property)),
      "ATTENDEE" => invite.attendees.push(Attendee {
        address: mailbox(&property),
        status: property.param("PARTSTAT").map(status_word),
      }),
      "URL" | "X-GOOGLE-CONFERENCE" | "X-MICROSOFT-SKYPETEAMSMEETINGURL" if invite.link.is_none() => {
        invite.link = text_value(&property).filter(|link| link.starts_with("https://") || link.starts_with("http://"));
      }
      _ => {}
    }
  }
  if invite.event_count == 0 {
    return None;
  }
  let end = end.or_else(|| duration.and_then(|minutes| start.as_ref().map(|start| add_minutes(start, minutes))));
  invite.when = start.as_ref().map(|start| format_when(start, end.as_ref()));
  invite.markdown = render(&invite);
  Some(invite)
}

fn render(invite: &CalendarInvite) -> String {
  let cancelled = invite.status.as_deref() == Some("CANCELLED");
  let heading = match invite.method.as_deref() {
    Some("CANCEL") => "Cancelled event",
    _ if cancelled => "Cancelled event",
    Some("REQUEST") => "Invitation",
    Some("REPLY") => "Invitation reply",
    Some("COUNTER") => "Proposed new time",
    _ => "Event",
  };
  let mut lines = vec![format!(
    "**{heading}:** {}",
    invite.summary.as_deref().unwrap_or("(no title)")
  )];
  if let Some(when) = &invite.when {
    lines.push(format!("- **When:** {when}"));
  }
  if let Some(rule) = &invite.recurrence {
    lines.push(format!("- **Repeats:** {rule}"));
  }
  if let Some(location) = &invite.location {
    lines.push(format!("- **Where:** {location}"));
  }
  if let Some(link) = &invite.link {
    lines.push(format!("- **Link:** <{link}>"));
  }
  if let Some(organizer) = &invite.organizer {
    lines.push(format!("- **Organizer:** {organizer}"));
  }
  if invite.method.as_deref() == Some("REPLY") {
    for attendee in &invite.attendees {
      let status = attendee.status.as_deref().unwrap_or("replied");
      lines.push(format!("- **Reply:** {} {status}", attendee_name(&attendee.address)));
    }
  } else if !invite.attendees.is_empty() {
    let mut shown: Vec<String> = invite
      .attendees
      .iter()
      .take(MAX_ATTENDEES_SHOWN)
      .map(|attendee| match attendee.status.as_deref() {
        Some(status) if status != "needs action" => format!("{} ({status})", attendee.address),
        _ => attendee.address.to_string(),
      })
      .collect();
    if invite.attendees.len() > MAX_ATTENDEES_SHOWN {
      shown.push(format!("and {} more", invite.attendees.len() - MAX_ATTENDEES_SHOWN));
    }
    lines.push(format!("- **Attendees:** {}", shown.join(", ")));
  }
  if invite.event_count > 1 {
    lines.push(format!("- **Events in invite:** {}", invite.event_count));
  }
  truncate_chars(&lines.join("\n"), 8 * MAX_FIELD_CHARS + MAX_ATTENDEES_SHOWN * 120)
}

fn attendee_name(address: &Address) -> String {
  address.name.clone().unwrap_or_else(|| address.address.clone())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn parses_durations() {
    assert_eq!(parse_duration_minutes("PT1H30M"), Some(90));
    assert_eq!(parse_duration_minutes("P1D"), Some(1440));
    assert_eq!(parse_duration_minutes("P1W"), Some(10_080));
    assert_eq!(parse_duration_minutes("1H"), None);
  }

  #[test]
  fn summarizes_all_day_with_duration() {
    let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nSUMMARY:Offsite\r\nDTSTART;VALUE=DATE:20261203\r\nDURATION:P2D\r\n\
               END:VEVENT\r\nEND:VCALENDAR\r\n";
    let invite = summarize(ics).unwrap();
    assert_eq!(invite.when.as_deref(), Some("2026-12-03 – 2026-12-04 (all day)"));
    assert_eq!(
      invite.markdown,
      "**Event:** Offsite\n- **When:** 2026-12-03 – 2026-12-04 (all day)"
    );
  }

  #[test]
  fn summarizes_reply() {
    let ics = "BEGIN:VCALENDAR\nMETHOD:REPLY\nBEGIN:VEVENT\nSUMMARY:Sync\nDTSTART;TZID=America/New_York:20261203T100000\n\
               DTEND;TZID=America/New_York:20261203T103000\nATTENDEE;CN=Riley Brooks;PARTSTAT=ACCEPTED:mailto:rbrooks@example.com\n\
               END:VEVENT\nEND:VCALENDAR\n";
    let invite = summarize(ics).unwrap();
    assert_eq!(
      invite.markdown,
      "**Invitation reply:** Sync\n- **When:** 2026-12-03 10:00–10:30 (America/New_York)\n- **Reply:** Riley Brooks accepted"
    );
  }
}
