//! Resolving an agent's `mailbox` argument: the exact path (so a path that really ends in a space stays reachable),
//! then `INBOX` or a role word, then the path compared case-insensitively with surrounding whitespace ignored. Two
//! paths that differ only in case are ambiguous and listed. A miss lists the role words and the closest paths.

use abridge_mail_store::{Mailbox, MailboxRole};

use super::account::MailAccount;
use super::error::{MailError, MailResult};

/// Most paths a `mailbox_not_found` error suggests.
const MAX_SUGGESTIONS: usize = 20;

impl MailAccount {
  /// The mailbox `reference` names; `None` when this account has none.
  pub(crate) fn resolve_mailbox(&self, reference: &str) -> MailResult<Option<Mailbox>> {
    if let Some(found) = self.read(|store| store.resolve_mailbox(reference))? {
      return Ok(Some(found));
    }
    let trimmed = reference.trim();
    if trimmed.is_empty() {
      return Ok(None);
    }
    if trimmed != reference
      && let Some(found) = self.read(|store| store.resolve_mailbox(trimmed))?
    {
      return Ok(Some(found));
    }
    let wanted = trimmed.to_lowercase();
    let mut matches: Vec<Mailbox> = self
      .read(|store| store.mailboxes())?
      .into_iter()
      .filter(|mailbox| mailbox.path.trim().to_lowercase() == wanted)
      .collect();
    match matches.len() {
      0 => Ok(None),
      1 => Ok(matches.pop()),
      _ => {
        let paths = matches
          .iter()
          .map(|mailbox| format!("{:?}", mailbox.path))
          .collect::<Vec<_>>();
        Err(MailError::new(
          "mailbox_ambiguous",
          format!(
            "{reference:?} matches more than one mailbox; pass one of these exact paths: {}. Nothing was changed",
            paths.join(", ")
          ),
        ))
      }
    }
  }
}

/// `mailbox_not_found`: the role words, and the paths of `known` closest to `reference` (at most 20).
pub(crate) fn mailbox_not_found(known: &[String], reference: &str) -> MailError {
  let roles = MailboxRole::ALL.map(MailboxRole::as_str).join(", ");
  let wanted = reference.trim().to_lowercase();
  let mut paths: Vec<&String> = known.iter().collect();
  paths.sort();
  paths.dedup();
  paths.sort_by_cached_key(|path| {
    let lower = path.trim().to_lowercase();
    (
      !(lower.contains(&wanted) || wanted.contains(&lower)),
      distance(&lower, &wanted),
    )
  });
  let shown: Vec<String> = paths
    .iter()
    .take(MAX_SUGGESTIONS)
    .map(|path| format!("{path:?}"))
    .collect();
  let more = paths.len().saturating_sub(MAX_SUGGESTIONS);
  let listed = match (shown.is_empty(), more) {
    (true, _) => "none cached yet".to_owned(),
    (false, 0) => shown.join(", "),
    (false, more) => format!("{} (and {more} more in mail_list_mailboxes)", shown.join(", ")),
  };
  MailError::new(
    "mailbox_not_found",
    format!(
      "no mailbox matches {reference:?}; pass a role word ({roles}) or a path from mail_list_mailboxes. Closest \
       paths: {listed}. Nothing was changed"
    ),
  )
}

/// Levenshtein distance over characters.
fn distance(left: &str, right: &str) -> usize {
  let right: Vec<char> = right.chars().collect();
  let mut row: Vec<usize> = (0..=right.len()).collect();
  for (i, a) in left.chars().enumerate() {
    let mut previous = row[0];
    row[0] = i + 1;
    for (j, b) in right.iter().enumerate() {
      let current = row[j + 1];
      row[j + 1] = (previous + usize::from(a != *b)).min(row[j] + 1).min(current + 1);
      previous = current;
    }
  }
  row[right.len()]
}

#[cfg(test)]
mod tests {
  use super::mailbox_not_found;

  #[test]
  fn suggests_at_most_twenty_closest_paths() {
    let mut known: Vec<String> = (0..40).map(|n| format!("Projects/P{n:02}")).collect();
    known.push("Receipts".into());
    let error = mailbox_not_found(&known, "receipt");
    assert_eq!(error.code, "mailbox_not_found");
    let closest = error.message.split("Closest paths: ").nth(1).unwrap();
    assert!(closest.starts_with("\"Receipts\""), "{closest}");
    assert_eq!(closest.matches("\"Projects/").count(), 19);
    assert!(closest.contains("and 21 more"), "{closest}");
    assert!(error.message.contains("archive"));
  }
}
