//! Ranking mail candidates with `crate::fuzzy`, made stricter for mail only. A plain term shorter than five
//! characters must start a word (it becomes `^term`), so `png` or `ics` never matches scattered letters or the
//! inside of an unrelated word; longer terms keep subsequence and typo matching. A term with punctuation inside it
//! (a file name, an address) is matched as one exact phrase, so `InvoiceINV-US691283.pdf` finds that file. A small
//! recency preference lifts recent mail among comparably good matches.

use std::borrow::Cow;

use abridge_mail_store::SearchCandidate;
use serde_json::{Map, Value, json};

use super::ident::{self, IdKind};
use super::shape;
use crate::fuzzy::{self, Field};

/// Plain terms shorter than this must start a word.
const SHORT_TERM_CHARS: usize = 5;
/// The largest share a score gains for being recent (new mail), fading over about a month.
const RECENCY_SHARE: f64 = 0.2;
const RECENCY_DAYS: f64 = 30.0;
/// Field weights. A query word in a sender or recipient name or address counts least, well under the body, so a
/// generic word in a display name ("Informed Delivery") does not outrank mail that is about it; `from`/`to`
/// filters are unaffected.
const SUBJECT_WEIGHT: u32 = 32;
const FILE_NAME_WEIGHT: u32 = 12;
const BODY_WEIGHT: u32 = 4;
const PARTICIPANT_WEIGHT: u32 = 1;

/// One ranked candidate: its position in the candidate list, score, and match evidence.
pub(crate) struct Scored {
  pub(crate) index: usize,
  pub(crate) score: u32,
  pub(crate) matches: Vec<Value>,
}

/// The query as mail ranks it: short plain terms anchored at a word start, punctuated terms quoted.
pub(crate) fn strict_query(query: &str) -> String {
  let mut out = String::with_capacity(query.len() + 8);
  for (index, segment) in query.split('"').enumerate() {
    if index > 0 {
      out.push('"');
    }
    if index % 2 == 1 {
      out.push_str(segment);
      continue;
    }
    let words: Vec<String> = segment
      .split(' ')
      .map(|word| word.split('|').map(strict_term).collect::<Vec<_>>().join("|"))
      .collect();
    out.push_str(&words.join(" "));
  }
  out
}

fn strict_term(term: &str) -> String {
  if term.is_empty() || term.starts_with(['!', '\'', '^']) || term.ends_with('$') {
    return term.to_owned();
  }
  if term
    .chars()
    .any(|c| !c.is_alphanumeric() && !matches!(c, '-' | '\'' | '\u{2019}'))
  {
    return format!("\"{term}\"");
  }
  if term.chars().count() < SHORT_TERM_CHARS {
    return format!("^{term}");
  }
  term.to_owned()
}

/// Plain words for the full-text candidate pass: operators, exclusions, and anchors dropped.
pub(crate) fn fts_words(query: &str) -> String {
  query
    .split_whitespace()
    .filter(|word| *word != "|" && !word.starts_with('!'))
    .map(|word| word.trim_matches(|c: char| matches!(c, '"' | '\'' | '^' | '$' | '|')))
    .filter(|word| !word.is_empty())
    .collect::<Vec<_>>()
    .join(" ")
}

/// `score` raised by up to a fifth for mail from the last weeks.
pub(crate) fn with_recency(score: u32, date: i64, now: i64) -> u32 {
  let age_days = (now.saturating_sub(date)).max(0) as f64 / 86_400.0;
  let lift = RECENCY_SHARE / (1.0 + age_days / RECENCY_DAYS);
  (f64::from(score) * (1.0 + lift)).round() as u32
}

/// The label of an attachment's fields, as `matches[].field` shows it.
pub(crate) fn attachment_label(filename: Option<&str>) -> String {
  format!("attachment: {}", filename.unwrap_or("file").replace('\n', " "))
}

/// Ranks `candidates` against the (already strict) `query`; `full` also matches bodies and attachments.
pub(crate) fn rank(account: &str, candidates: &[SearchCandidate], query: &str, full: bool) -> Vec<Scored> {
  let texts: Vec<(String, String)> = candidates.iter().map(participants).collect();
  let docs: Vec<Vec<Field<'_>>> = candidates
    .iter()
    .zip(&texts)
    .map(|(candidate, (from, to))| fields(candidate, from, to, full))
    .collect();
  fuzzy::search(&docs, query, 0, candidates.len().max(1))
    .into_iter()
    .filter_map(|found| {
      let candidate = candidates.get(found.index)?;
      let matches = found
        .matches
        .iter()
        .take(3)
        .map(|matched| {
          let mut object = Map::new();
          object.insert("field".into(), json!(matched.field));
          object.insert("excerpt".into(), json!(matched.excerpt));
          if let Some(attachment) = candidate
            .attachments
            .iter()
            .find(|file| !file.inline && attachment_label(file.filename.as_deref()) == matched.field)
          {
            object.insert(
              "attachment_identifier".into(),
              json!(ident::format(IdKind::Attachment, account, attachment.id)),
            );
          }
          Value::Object(object)
        })
        .collect();
      Some(Scored {
        index: found.index,
        score: found.score,
        matches,
      })
    })
    .collect()
}

fn participants(candidate: &SearchCandidate) -> (String, String) {
  let join = |lists: &[&[abridge_mail_store::Address]]| {
    lists
      .iter()
      .flat_map(|list| list.iter())
      .map(shape::address)
      .collect::<Vec<_>>()
      .join(", ")
  };
  (
    join(&[&candidate.from]),
    join(&[&candidate.to, &candidate.cc, &candidate.bcc]),
  )
}

fn fields<'a>(candidate: &'a SearchCandidate, from: &'a str, to: &'a str, full: bool) -> Vec<Field<'a>> {
  let field = |label: &'static str, text: &'a str, weight: u32, per_line: bool| Field {
    label: Cow::Borrowed(label),
    text,
    weight,
    per_line,
  };
  let mut fields = vec![
    field("subject", &candidate.subject, SUBJECT_WEIGHT, false),
    field("from", from, PARTICIPANT_WEIGHT, false),
    field("to", to, PARTICIPANT_WEIGHT, false),
  ];
  if full {
    fields.push(field(
      "body",
      candidate.body_markdown.as_deref().unwrap_or_default(),
      BODY_WEIGHT,
      true,
    ));
    for attachment in candidate.attachments.iter().filter(|file| !file.inline) {
      let label = attachment_label(attachment.filename.as_deref());
      fields.push(Field {
        label: Cow::Owned(label.clone()),
        text: attachment.filename.as_deref().unwrap_or_default(),
        weight: FILE_NAME_WEIGHT,
        per_line: false,
      });
      fields.push(Field {
        label: Cow::Owned(label),
        text: attachment.extracted_text.as_deref().unwrap_or_default(),
        weight: BODY_WEIGHT,
        per_line: true,
      });
    }
  }
  fields
}

#[cfg(test)]
mod tests {
  use super::{fts_words, strict_query, with_recency};

  #[test]
  fn short_terms_start_words_and_punctuated_terms_are_phrases() {
    assert_eq!(strict_query("png | img invoices"), "^png | ^img invoices");
    assert_eq!(
      strict_query("jpg|heic 'jpg ^cat dog$ !spam"),
      "^jpg|^heic 'jpg ^cat dog$ !spam"
    );
    assert_eq!(strict_query("InvoiceINV-US691283.pdf"), "\"InvoiceINV-US691283.pdf\"");
    assert_eq!(strict_query("\"due date\" rent"), "\"due date\" ^rent");
    assert_eq!(strict_query("well-known"), "well-known");
  }

  #[test]
  fn candidate_words_drop_operators() {
    assert_eq!(
      fts_words("invoice | \"due date\" !spam ^acme$ 'ação"),
      "invoice due date acme ação"
    );
    assert_eq!(fts_words("!spam |"), "");
  }

  #[test]
  fn recent_mail_gets_a_mild_lift() {
    let now = 2_000_000_000;
    assert_eq!(with_recency(1_000, now, now), 1_200);
    assert!(with_recency(1_000, now - 365 * 86_400, now) < 1_020);
    assert!(with_recency(1_000, now - 86_400, now) > with_recency(1_000, now - 30 * 86_400, now));
  }
}
