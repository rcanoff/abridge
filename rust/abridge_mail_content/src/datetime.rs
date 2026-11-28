//! Minimal UTC calendar arithmetic for formatting timestamps (no time zone database).

/// Days since 1970-01-01 for a proleptic Gregorian date.
pub(crate) fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
  let year = if month <= 2 { year - 1 } else { year };
  let era = year.div_euclid(400);
  let year_of_era = year - era * 400;
  let month = i64::from(month);
  let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + i64::from(day) - 1;
  let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
  era * 146_097 + day_of_era - 719_468
}

/// `(year, month, day)` for days since 1970-01-01.
pub(crate) fn civil_from_days(days: i64) -> (i64, u32, u32) {
  let z = days + 719_468;
  let era = z.div_euclid(146_097);
  let day_of_era = z - era * 146_097;
  let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
  let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
  let mp = (5 * day_of_year + 2) / 153;
  let day = u32::try_from(day_of_year - (153 * mp + 2) / 5 + 1).unwrap_or(1);
  let month = u32::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).unwrap_or(1);
  let year = year_of_era + era * 400 + i64::from(month <= 2);
  (year, month, day)
}

struct Parts {
  year: i64,
  month: u32,
  day: u32,
  hour: i64,
  minute: i64,
  second: i64,
}

fn parts(timestamp: i64) -> Parts {
  let days = timestamp.div_euclid(86_400);
  let seconds = timestamp.rem_euclid(86_400);
  let (year, month, day) = civil_from_days(days);
  Parts {
    year,
    month,
    day,
    hour: seconds / 3600,
    minute: seconds % 3600 / 60,
    second: seconds % 60,
  }
}

/// `2026-11-20T15:04:05Z`.
pub(crate) fn format_rfc3339(timestamp: i64) -> String {
  let p = parts(timestamp);
  format!(
    "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
    p.year, p.month, p.day, p.hour, p.minute, p.second
  )
}

/// `2026-11-20 15:04 UTC`, for attribution lines and exported headers.
pub(crate) fn format_human(timestamp: i64) -> String {
  let p = parts(timestamp);
  format!(
    "{:04}-{:02}-{:02} {:02}:{:02} UTC",
    p.year, p.month, p.day, p.hour, p.minute
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn round_trips_days() {
    for days in [-800_000, -1, 0, 1, 18_000, 20_419, 2_000_000] {
      let (year, month, day) = civil_from_days(days);
      assert_eq!(days_from_civil(year, month, day), days);
    }
    assert_eq!(civil_from_days(20_419), (2025, 11, 27));
  }

  #[test]
  fn formats_timestamps() {
    assert_eq!(format_rfc3339(1_795_705_200), "2026-11-26T15:00:00Z");
    assert_eq!(format_human(0), "1970-01-01 00:00 UTC");
  }
}
