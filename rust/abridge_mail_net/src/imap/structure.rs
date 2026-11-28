//! Conversions from `imap-proto` borrowed values to owned results.

use std::borrow::Cow;

use imap_proto::{BodyContentCommon, BodyContentSinglePart, BodyStructure, ContentEncoding};

use super::types::BodyPart;

/// Converts a BODYSTRUCTURE tree, numbering parts as IMAP `BODY[<path>]` expects.
pub(crate) fn body_part(structure: &BodyStructure<'_>) -> BodyPart {
  match structure {
    BodyStructure::Multipart { .. } => convert(structure, String::new()),
    _ => convert(structure, "1".to_owned()),
  }
}

fn convert(structure: &BodyStructure<'_>, path: String) -> BodyPart {
  match structure {
    BodyStructure::Basic { common, other, .. } => single(common, other, None, path, Vec::new()),
    BodyStructure::Text {
      common, other, lines, ..
    } => single(common, other, Some(*lines), path, Vec::new()),
    BodyStructure::Message {
      common,
      other,
      body,
      lines,
      ..
    } => {
      // A multipart inside message/rfc822 numbers its children under the message part itself.
      let inner = match body.as_ref() {
        BodyStructure::Multipart { .. } => convert(body, path.clone()),
        _ => convert(body, child_path(&path, 1)),
      };
      single(common, other, Some(*lines), path, vec![inner])
    }
    BodyStructure::Multipart { common, bodies, .. } => {
      let children = bodies
        .iter()
        .zip(1u32..)
        .map(|(body, index)| convert(body, child_path(&path, index)))
        .collect();
      let (disposition, disposition_params) = disposition(common);
      BodyPart {
        part_path: path,
        mime_type: mime_type(common),
        params: params(common.ty.params.as_ref()),
        content_id: None,
        description: None,
        transfer_encoding: String::new(),
        size: 0,
        lines: None,
        disposition,
        disposition_params,
        children,
      }
    }
  }
}

fn single(
  common: &BodyContentCommon<'_>,
  other: &BodyContentSinglePart<'_>,
  lines: Option<u32>,
  path: String,
  children: Vec<BodyPart>,
) -> BodyPart {
  let (disposition, disposition_params) = disposition(common);
  BodyPart {
    part_path: path,
    mime_type: mime_type(common),
    params: params(common.ty.params.as_ref()),
    content_id: other.id.as_deref().map(str::to_owned),
    description: other.description.as_deref().map(str::to_owned),
    transfer_encoding: encoding(&other.transfer_encoding),
    size: other.octets,
    lines,
    disposition,
    disposition_params,
    children,
  }
}

fn child_path(parent: &str, index: u32) -> String {
  if parent.is_empty() {
    index.to_string()
  } else {
    format!("{parent}.{index}")
  }
}

fn mime_type(common: &BodyContentCommon<'_>) -> String {
  format!("{}/{}", common.ty.ty, common.ty.subtype).to_ascii_lowercase()
}

fn params(params: Option<&Vec<(Cow<'_, str>, Cow<'_, str>)>>) -> Vec<(String, String)> {
  params
    .map(|list| {
      list
        .iter()
        .map(|(key, value)| (key.to_ascii_lowercase(), value.to_string()))
        .collect()
    })
    .unwrap_or_default()
}

fn disposition(common: &BodyContentCommon<'_>) -> (Option<String>, Vec<(String, String)>) {
  common
    .disposition
    .as_ref()
    .map(|d| (Some(d.ty.to_ascii_lowercase()), params(d.params.as_ref())))
    .unwrap_or_default()
}

fn encoding(encoding: &ContentEncoding<'_>) -> String {
  match encoding {
    ContentEncoding::SevenBit => "7bit".to_owned(),
    ContentEncoding::EightBit => "8bit".to_owned(),
    ContentEncoding::Binary => "binary".to_owned(),
    ContentEncoding::Base64 => "base64".to_owned(),
    ContentEncoding::QuotedPrintable => "quoted-printable".to_owned(),
    ContentEncoding::Other(other) => other.to_ascii_lowercase(),
  }
}

/// Parses an INTERNALDATE (`17-Jul-1996 02:44:25 -0700`) into Unix seconds.
pub(crate) fn internal_date(text: &str) -> Option<i64> {
  let text = text.trim();
  let (date, rest) = text.split_once(' ').map(|(d, r)| (d, r.trim_start()))?;
  let mut date_parts = date.split('-');
  let day: i64 = date_parts.next()?.trim().parse().ok()?;
  let month = month_number(date_parts.next()?)?;
  let year: i64 = date_parts.next()?.parse().ok()?;
  let (time, zone) = rest.split_once(' ')?;
  let mut time_parts = time.split(':');
  let hour: i64 = time_parts.next()?.parse().ok()?;
  let minute: i64 = time_parts.next()?.parse().ok()?;
  let second: i64 = time_parts.next()?.parse().ok()?;
  let offset = zone_offset_seconds(zone.trim())?;
  if !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
    return None;
  }
  Some(days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second - offset)
}

fn month_number(name: &str) -> Option<i64> {
  const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
  ];
  let lower = name.to_ascii_lowercase();
  MONTHS
    .iter()
    .zip(1..)
    .find(|(month, _)| **month == lower)
    .map(|(_, number)| number)
}

fn zone_offset_seconds(zone: &str) -> Option<i64> {
  let (sign, digits) = match zone.as_bytes().first()? {
    b'+' => (1, zone.get(1..)?),
    b'-' => (-1, zone.get(1..)?),
    _ => return None,
  };
  if digits.len() != 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
    return None;
  }
  let hours: i64 = digits.get(..2)?.parse().ok()?;
  let minutes: i64 = digits.get(2..)?.parse().ok()?;
  Some(sign * (hours * 3_600 + minutes * 60))
}

/// Days since 1970-01-01 for a proleptic Gregorian date (Howard Hinnant's algorithm).
const fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
  let year = if month <= 2 { year - 1 } else { year };
  let era = if year >= 0 { year } else { year - 399 } / 400;
  let year_of_era = year - era * 400;
  let month_index = if month > 2 { month - 3 } else { month + 9 };
  let day_of_year = (153 * month_index + 2) / 5 + day - 1;
  let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
  era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn parses_internal_dates() {
    assert_eq!(internal_date("17-Jul-1996 02:44:25 -0700"), Some(837_596_665));
    assert_eq!(internal_date(" 1-Jan-1970 00:00:00 +0000"), Some(0));
    assert_eq!(internal_date("29-Feb-2024 12:00:00 +0100"), Some(1_709_204_400));
    assert_eq!(internal_date("garbage"), None);
  }
}
