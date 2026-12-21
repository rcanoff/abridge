//! Concrete UID sets with compact wire form and chunking for long command lines.

use std::fmt;
use std::ops::RangeInclusive;

/// Longest UID set put on one command line; longer sets are split into several commands.
pub(crate) const MAX_SET_CHARS: usize = 4_000;

/// A set of UIDs as sorted, merged, non-overlapping ranges. Use `UidSet::range(n, u32::MAX)` for
/// "every UID from `n` on": unlike `n:*`, it never matches the last message when `n` is past it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UidSet {
  ranges: Vec<RangeInclusive<u32>>,
}

impl UidSet {
  /// This many arbitrary UIDs always fit in one command, even at ten digits plus a separator each.
  /// Bound writes at this size so each confirmed command can be recorded before sending the next.
  pub const SINGLE_COMMAND_LIMIT: usize = MAX_SET_CHARS / 11;

  /// The empty set.
  #[must_use]
  pub const fn new() -> Self {
    Self { ranges: Vec::new() }
  }

  /// Every UID in `start..=end` (empty when `start > end` or `start == 0`).
  #[must_use]
  pub fn range(start: u32, end: u32) -> Self {
    let start = start.max(1);
    if start > end {
      Self::new()
    } else {
      Self {
        ranges: std::iter::once(start..=end).collect(),
      }
    }
  }

  /// One UID.
  #[must_use]
  pub fn single(uid: u32) -> Self {
    Self::range(uid, uid)
  }

  /// Builds from any UIDs (unsorted, duplicates allowed; 0 is ignored).
  #[must_use]
  pub fn from_uids(uids: impl IntoIterator<Item = u32>) -> Self {
    let mut sorted: Vec<u32> = uids.into_iter().filter(|uid| *uid > 0).collect();
    sorted.sort_unstable();
    sorted.dedup();
    let mut ranges: Vec<RangeInclusive<u32>> = Vec::new();
    for uid in sorted {
      match ranges.last_mut() {
        Some(last) if last.end().checked_add(1) == Some(uid) => *last = *last.start()..=uid,
        _ => ranges.push(uid..=uid),
      }
    }
    Self { ranges }
  }

  /// Builds from ranges as a server reports them (any order, overlaps allowed).
  #[must_use]
  pub fn from_ranges(ranges: impl IntoIterator<Item = RangeInclusive<u32>>) -> Self {
    let mut sorted: Vec<RangeInclusive<u32>> = ranges
      .into_iter()
      .map(|r| (*r.start()).min(*r.end()).max(1)..=(*r.start()).max(*r.end()))
      .collect();
    sorted.sort_unstable_by_key(|r| *r.start());
    let mut merged: Vec<RangeInclusive<u32>> = Vec::with_capacity(sorted.len());
    for range in sorted {
      if *range.end() == 0 {
        continue;
      }
      match merged.last_mut() {
        Some(last) if u64::from(*range.start()) <= u64::from(*last.end()) + 1 => {
          if range.end() > last.end() {
            *last = *last.start()..=*range.end();
          }
        }
        _ => merged.push(range),
      }
    }
    Self { ranges: merged }
  }

  /// The ranges, sorted and merged.
  #[must_use]
  pub fn ranges(&self) -> &[RangeInclusive<u32>] {
    &self.ranges
  }

  /// Whether the set holds no UID.
  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.ranges.is_empty()
  }

  /// Number of UIDs.
  #[must_use]
  pub fn len(&self) -> u64 {
    self
      .ranges
      .iter()
      .map(|r| u64::from(*r.end()) - u64::from(*r.start()) + 1)
      .sum()
  }

  /// Whether `uid` is in the set.
  #[must_use]
  pub fn contains(&self, uid: u32) -> bool {
    self
      .ranges
      .binary_search_by(|r| {
        if *r.end() < uid {
          std::cmp::Ordering::Less
        } else if *r.start() > uid {
          std::cmp::Ordering::Greater
        } else {
          std::cmp::Ordering::Equal
        }
      })
      .is_ok()
  }

  /// Every UID, ascending. Mind `len()` for open-ended ranges.
  pub fn iter(&self) -> impl Iterator<Item = u32> + '_ {
    self.ranges.iter().flat_map(Clone::clone)
  }

  /// Wire chunks no longer than `max_chars` each (a single range is never split).
  pub(crate) fn chunks(&self, max_chars: usize) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut current = String::new();
    for range in &self.ranges {
      let item = range_text(range);
      if !current.is_empty() && current.len() + 1 + item.len() > max_chars {
        chunks.push(std::mem::take(&mut current));
      }
      if !current.is_empty() {
        current.push(',');
      }
      current.push_str(&item);
    }
    if !current.is_empty() {
      chunks.push(current);
    }
    chunks
  }
}

fn range_text(range: &RangeInclusive<u32>) -> String {
  if range.start() == range.end() {
    range.start().to_string()
  } else {
    format!("{}:{}", range.start(), range.end())
  }
}

impl fmt::Display for UidSet {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    for (index, range) in self.ranges.iter().enumerate() {
      if index > 0 {
        f.write_str(",")?;
      }
      f.write_str(&range_text(range))?;
    }
    Ok(())
  }
}

impl FromIterator<u32> for UidSet {
  fn from_iter<T: IntoIterator<Item = u32>>(iter: T) -> Self {
    Self::from_uids(iter)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn compresses_and_formats() {
    let set = UidSet::from_uids([5, 1, 2, 3, 9, 3, 10, 0]);
    assert_eq!(set.to_string(), "1:3,5,9:10");
    assert_eq!(set.len(), 6);
    assert!(set.contains(10));
    assert!(!set.contains(4));
    assert_eq!(set.iter().collect::<Vec<_>>(), vec![1, 2, 3, 5, 9, 10]);
  }

  #[test]
  fn merges_server_ranges() {
    let set = UidSet::from_ranges([7..=9, 1..=3, 4..=4, 8..=12]);
    assert_eq!(set.to_string(), "1:4,7:12");
  }

  #[test]
  fn chunks_long_sets() {
    let set = UidSet::from_uids((1..=4_000).map(|n| n * 2));
    let chunks = set.chunks(100);
    assert!(chunks.len() > 1);
    assert!(chunks.iter().all(|chunk| chunk.len() <= 100));
    let rejoined: u64 = chunks.iter().map(|c| c.split(',').count() as u64).sum();
    assert_eq!(rejoined, 4_000);
  }

  #[test]
  fn open_range_and_empty() {
    assert_eq!(UidSet::range(5, u32::MAX).to_string(), "5:4294967295");
    assert!(UidSet::range(5, 4).is_empty());
  }
}
