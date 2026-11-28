//! The FTS5 index (`message_fts`, contentless with delete support, `unicode61 remove_diacritics 2`, prefix
//! indexes for 2 and 3 characters). Row id = message row id. Kept in sync by the write transactions.

use rusqlite::{Connection, OptionalExtension, params};

use crate::error::StoreResult;
use crate::rows::load_addresses;

/// Most text terms a query keeps.
pub const MAX_QUERY_TERMS: usize = 32;

/// Rebuilds one message's index row; removes it when the message is gone.
pub(crate) fn reindex(conn: &Connection, message_id: i64) -> StoreResult<()> {
  conn
    .prepare_cached("DELETE FROM message_fts WHERE rowid = ?1")?
    .execute(params![message_id])?;
  let Some((subject, body, snippet)) = conn
    .prepare_cached("SELECT subject, body_markdown, snippet FROM messages WHERE id = ?1")?
    .query_row(params![message_id], |row| {
      Ok((
        row.get::<_, String>(0)?,
        row.get::<_, Option<String>>(1)?,
        row.get::<_, Option<String>>(2)?,
      ))
    })
    .optional()?
  else {
    return Ok(());
  };
  let lists = load_addresses(conn, message_id)?;
  let join = |addresses: &[&crate::model::Address]| {
    addresses
      .iter()
      .map(|address| match &address.name {
        Some(name) => format!("{name} {}", address.address),
        None => address.address.clone(),
      })
      .collect::<Vec<_>>()
      .join("\n")
  };
  let sender = join(&lists.from.iter().collect::<Vec<_>>());
  let recipients = join(&lists.to.iter().chain(&lists.cc).chain(&lists.bcc).collect::<Vec<_>>());
  let mut attachments = String::new();
  {
    let mut statement =
      conn.prepare_cached("SELECT filename, extracted_text FROM attachments WHERE message_id = ?1 ORDER BY id")?;
    let mut rows = statement.query(params![message_id])?;
    while let Some(row) = rows.next()? {
      let filename: Option<String> = row.get(0)?;
      let text: Option<String> = row.get(1)?;
      for part in filename.iter().chain(&text) {
        attachments.push_str(part);
        attachments.push('\n');
      }
    }
  }
  let body = body.or(snippet).unwrap_or_default();
  conn
    .prepare_cached(
      "INSERT INTO message_fts (rowid, subject, sender, recipients, body, attachments) \
       VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?
    .execute(params![message_id, subject, sender, recipients, body, attachments])?;
  Ok(())
}

/// Splits free text into FTS5 phrases: double-quoted segments stay one exact phrase, other words become prefix
/// terms. Words without letters or digits are dropped (the tokenizer would ignore them).
pub(crate) fn query_terms(text: &str) -> Vec<String> {
  let mut terms = Vec::new();
  for (index, segment) in text.split('"').enumerate() {
    let quoted = index % 2 == 1;
    if quoted {
      push_term(&mut terms, segment.trim(), false);
    } else {
      for word in segment.split_whitespace() {
        push_term(&mut terms, word, true);
      }
    }
  }
  terms.truncate(MAX_QUERY_TERMS);
  terms
}

fn push_term(terms: &mut Vec<String>, text: &str, prefix: bool) {
  if !text.chars().any(char::is_alphanumeric) {
    return;
  }
  let star = if prefix { "*" } else { "" };
  terms.push(format!("\"{}\"{star}", text.replace('"', "\"\"")));
}

/// How a `from`/`to` filter value matches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Party {
  /// `name@example.com`: that address exactly (case-insensitive).
  Address(String),
  /// `@example.com` or `example.com`: any address at that domain or a subdomain of it.
  Domain(String),
  /// Several words: those words next to each other in the display name or address (`Apple Support` does not match
  /// `Apple Card Support`).
  Phrase(String),
  /// One word: a word of the name or address starting with it.
  Word(String),
}

impl Party {
  pub(crate) fn parse(value: &str) -> Option<Self> {
    let value = value.trim().trim_matches('"').trim();
    if value.is_empty() {
      return None;
    }
    let lower = value.to_lowercase();
    if let Some(domain) = lower.strip_prefix('@') {
      return (!domain.is_empty()).then(|| Self::Domain(domain.to_owned()));
    }
    if lower.contains('@') {
      return Some(Self::Address(lower));
    }
    if value.split_whitespace().count() > 1 {
      return Some(Self::Phrase(value.split_whitespace().collect::<Vec<_>>().join(" ")));
    }
    let looks_like_domain = lower.contains('.')
      && !lower.starts_with('.')
      && !lower.ends_with('.')
      && lower.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '-'));
    if looks_like_domain {
      return Some(Self::Domain(lower));
    }
    Some(Self::Word(value.to_owned()))
  }

  /// The FTS part of this filter; `None` for address and domain filters, which match `message_addresses`.
  fn fts_terms(&self) -> Option<String> {
    match self {
      Self::Phrase(phrase) => {
        let mut terms = Vec::new();
        push_term(&mut terms, phrase, false);
        terms.pop()
      }
      Self::Word(word) => {
        let terms = query_terms(word);
        (!terms.is_empty()).then(|| terms.join(" AND "))
      }
      Self::Address(_) | Self::Domain(_) => None,
    }
  }
}

/// Builds the MATCH expression; `None` when no part has terms.
pub(crate) fn match_expression(
  text: &str,
  any: bool,
  from: Option<&Party>,
  to: Option<&Party>,
  subject: Option<&str>,
) -> Option<String> {
  let mut parts = Vec::new();
  let terms = query_terms(text);
  if !terms.is_empty() {
    parts.push(format!("({})", terms.join(if any { " OR " } else { " AND " })));
  }
  for (column, party) in [("sender", from), ("recipients", to)] {
    if let Some(terms) = party.and_then(Party::fts_terms) {
      parts.push(format!("{column} : ({terms})"));
    }
  }
  let subject = subject.map(query_terms).unwrap_or_default();
  if !subject.is_empty() {
    parts.push(format!("subject : ({})", subject.join(" AND ")));
  }
  (!parts.is_empty()).then(|| parts.join(" AND "))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn builds_terms() {
    assert_eq!(
      query_terms(r#"acao "buy milk" -- x@y.example"#),
      [r#""acao"*"#, r#""buy milk""#, r#""x@y.example"*"#]
    );
    assert!(query_terms("  ").is_empty());
  }

  #[test]
  fn builds_expression() {
    let riley = Party::parse("Riley Brooks");
    assert_eq!(
      match_expression("plan", false, riley.as_ref(), None, None).unwrap(),
      r#"("plan"*) AND sender : ("Riley Brooks")"#
    );
    let word = Party::parse("riley");
    assert_eq!(
      match_expression("", false, word.as_ref(), None, Some("lunch plan")).unwrap(),
      r#"sender : ("riley"*) AND subject : ("lunch"* AND "plan"*)"#
    );
    assert_eq!(
      match_expression("a b", true, None, None, None).unwrap(),
      r#"("a"* OR "b"*)"#
    );
    assert_eq!(match_expression("", false, None, None, None), None);
    let address = Party::parse("JPark@Example.com");
    assert_eq!(match_expression("", false, address.as_ref(), None, None), None);
  }

  #[test]
  fn parses_parties() {
    assert_eq!(Party::parse("@verizon.com"), Some(Party::Domain("verizon.com".into())));
    assert_eq!(Party::parse("amazon.com"), Some(Party::Domain("amazon.com".into())));
    assert_eq!(Party::parse("a@b.example"), Some(Party::Address("a@b.example".into())));
    assert_eq!(
      Party::parse(" Apple  Support "),
      Some(Party::Phrase("Apple Support".into()))
    );
    assert_eq!(Party::parse("verizon"), Some(Party::Word("verizon".into())));
    assert_eq!(Party::parse("  "), None);
  }
}
