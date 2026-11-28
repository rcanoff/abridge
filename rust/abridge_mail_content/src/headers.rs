//! A message's full header block for phishing and delivery checks: one unfolded, decoded text, plus facts parsed
//! from it (the topmost `Authentication-Results`, DKIM signatures, the `Received` chain, sender domains) and plain
//! mismatch statements. Everything here is attacker-controlled input: nothing is a verdict, sizes are bounded, and
//! malformed lines are skipped.

use mail_parser::parsers::MessageStream;

/// Header lines kept.
const MAX_FIELDS: usize = 2_000;
/// Characters of one parsed value looked at (the text keeps the whole field).
const MAX_VALUE_CHARS: usize = 8_192;
/// `Received` hops reported.
pub const MAX_HOPS: usize = 30;

/// One authentication method's outcome.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuthResult {
  /// `pass`, `fail`, `softfail`, `neutral`, `none`, `temperror`, `permerror`, `policy`, …, lowercase.
  pub result: String,
  /// The rest of the clause (`smtp.mailfrom=example.com`, `header.d=example.com header.s=s1`), comments removed.
  pub detail: Option<String>,
}

/// The `Authentication-Results` headers the receiving system added: the topmost one, merged with the ones right
/// below it from the same registrable domain (iCloud adds one per check: `bimi.icloud.com`, `dmarc.icloud.com`,
/// `dkim-verifier.icloud.com`, `spf.icloud.com`). The run ends at the first `Received` header or at an
/// `Authentication-Results` from another domain: anything below that boundary was already in the message when it
/// arrived and may be forged by the sender.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Authentication {
  /// Registrable domain of the receiving system (`icloud.com`, `google.com`).
  pub authserv_domain: String,
  /// Every authserv-id merged, top first.
  pub authserv_ids: Vec<String>,
  pub spf: Option<AuthResult>,
  /// The first `dkim=` clause.
  pub dkim: Option<AuthResult>,
  pub dmarc: Option<AuthResult>,
  /// Domains of every `dkim=pass` clause (`header.d`, else the domain of `header.i`).
  pub dkim_pass_domains: Vec<String>,
}

/// One `DKIM-Signature`: who signed, with which key.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DkimSignature {
  pub domain: String,
  pub selector: Option<String>,
}

/// One `Received` hop.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hop {
  pub from: Option<String>,
  pub by: Option<String>,
  pub with: Option<String>,
  /// Unix seconds, when the date after `;` parses.
  pub date: Option<i64>,
}

/// The analysed header block.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeaderReport {
  /// Every field on its own line: folded lines joined, RFC 2047 encoded words decoded.
  pub text: String,
  pub authentication: Option<Authentication>,
  pub dkim_signatures: Vec<DkimSignature>,
  /// Address in `Return-Path`.
  pub return_path: Option<String>,
  /// `Message-ID` without angle brackets.
  pub message_id: Option<String>,
  /// Address in `From`.
  pub from: Option<String>,
  /// Address in `Reply-To`, when it differs from `From`.
  pub reply_to: Option<String>,
  /// Oldest hop first, at most [`MAX_HOPS`].
  pub received: Vec<Hop>,
  /// Plain facts useful for phishing checks, each present only when true.
  pub mismatches: Vec<String>,
}

/// Analyses a raw header block (`BODY[HEADER]`, or the start of a whole message up to its blank line).
pub fn analyze_headers(raw: &[u8]) -> HeaderReport {
  let fields = unfold(raw);
  let mut report = HeaderReport::default();
  let mut text = String::new();
  let mut received_newest_first = Vec::new();
  let mut auth_run = Run::NotStarted;
  for (name, value) in &fields {
    text.push_str(name);
    text.push_str(": ");
    text.push_str(value);
    text.push('\n');
    let lower = name.to_ascii_lowercase();
    let value = bounded(value);
    match lower.as_str() {
      "authentication-results" if auth_run != Run::Closed => {
        let merged = parse_authentication(value, report.authentication.as_mut());
        match merged {
          Merge::Started(auth) => {
            report.authentication = Some(*auth);
            auth_run = Run::Open;
          }
          Merge::Added => {}
          Merge::OtherDomain => auth_run = Run::Closed,
          Merge::Malformed => {}
        }
      }
      "received" if auth_run == Run::Open => {
        auth_run = Run::Closed;
        received_newest_first.push(parse_hop(value));
      }
      "dkim-signature" => report.dkim_signatures.extend(parse_dkim_signature(value)),
      "return-path" if report.return_path.is_none() => report.return_path = address_in(value),
      "message-id" if report.message_id.is_none() => {
        let id = value.trim().trim_start_matches('<').trim_end_matches('>').trim();
        report.message_id = (!id.is_empty()).then(|| id.to_owned());
      }
      "from" if report.from.is_none() => report.from = address_in(value),
      "reply-to" if report.reply_to.is_none() => report.reply_to = address_in(value),
      "received" => received_newest_first.push(parse_hop(value)),
      _ => {}
    }
  }
  report.text = text;
  received_newest_first.truncate(MAX_HOPS);
  received_newest_first.reverse();
  report.received = received_newest_first;
  if report.reply_to.is_some() && report.reply_to == report.from {
    report.reply_to = None;
  }
  report.mismatches = mismatches(&report);
  report
}

/// Header fields as `(name, value)`: continuation lines joined with one space, encoded words decoded. Stops at the
/// first blank line; lines without a colon are skipped.
fn unfold(raw: &[u8]) -> Vec<(String, String)> {
  let text = String::from_utf8_lossy(raw);
  let mut fields: Vec<(String, String)> = Vec::new();
  for line in text.split('\n') {
    let line = line.strip_suffix('\r').unwrap_or(line);
    if line.is_empty() {
      break;
    }
    if line.starts_with([' ', '\t']) {
      if let Some((_, value)) = fields.last_mut() {
        value.push(' ');
        value.push_str(line.trim());
      }
      continue;
    }
    if fields.len() >= MAX_FIELDS {
      break;
    }
    let Some((name, value)) = line.split_once(':') else {
      continue;
    };
    let name = name.trim();
    if name.is_empty() || name.chars().any(|c| c.is_whitespace() || c.is_control()) {
      continue;
    }
    fields.push((name.to_owned(), value.trim().to_owned()));
  }
  fields
    .into_iter()
    .map(|(name, value)| (name, clean(&decode_words(&value))))
    .collect()
}

/// Decodes RFC 2047 encoded words; whitespace between two adjacent encoded words is dropped.
fn decode_words(value: &str) -> String {
  let bytes = value.as_bytes();
  let mut out = String::with_capacity(value.len());
  let mut index = 0;
  let mut pending_space = String::new();
  let mut after_word = false;
  while index < bytes.len() {
    if bytes[index] == b'=' && bytes.get(index + 1) == Some(&b'?') {
      let mut stream = MessageStream::new(&bytes[index + 1..]);
      if let Some(decoded) = stream.decode_rfc2047() {
        if !after_word {
          out.push_str(&pending_space);
        }
        pending_space.clear();
        out.push_str(&decoded);
        index += 1 + stream.offset();
        after_word = true;
        continue;
      }
    }
    let Some(c) = value.get(index..).and_then(|rest| rest.chars().next()) else {
      break;
    };
    if c.is_whitespace() {
      pending_space.push(c);
    } else {
      out.push_str(&pending_space);
      pending_space.clear();
      out.push(c);
      after_word = false;
    }
    index += c.len_utf8();
  }
  out.push_str(&pending_space);
  out
}

/// Control characters (a decoded word could carry them) become spaces.
fn clean(value: &str) -> String {
  value.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

fn bounded(value: &str) -> &str {
  match value.char_indices().nth(MAX_VALUE_CHARS) {
    Some((index, _)) => &value[..index],
    None => value,
  }
}

/// Removes `(comments)`, which may nest.
fn strip_comments(value: &str) -> String {
  let mut out = String::with_capacity(value.len());
  let mut depth = 0_usize;
  let mut quoted = false;
  for c in value.chars() {
    match c {
      '"' if depth == 0 => {
        quoted = !quoted;
        out.push(c);
      }
      '(' if !quoted => depth += 1,
      ')' if !quoted && depth > 0 => depth -= 1,
      _ if depth == 0 => out.push(c),
      _ => {}
    }
  }
  out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Run {
  NotStarted,
  Open,
  Closed,
}

enum Merge {
  Started(Box<Authentication>),
  Added,
  OtherDomain,
  Malformed,
}

/// The registrable domain of a host: its last two labels, or three under a two-letter country code with a short
/// second level (`co.uk`).
fn registrable(host: &str) -> String {
  let labels: Vec<&str> = host
    .trim_end_matches('.')
    .split('.')
    .filter(|label| !label.is_empty())
    .collect();
  let keep = match labels.as_slice() {
    [.., second, last] if last.len() == 2 && second.len() <= 3 && labels.len() >= 3 => 3,
    _ => 2,
  };
  labels[labels.len().saturating_sub(keep)..].join(".")
}

/// Parses one header and merges it into `into` when it comes from the same registrable domain; each method keeps
/// its first result.
fn parse_authentication(value: &str, into: Option<&mut Authentication>) -> Merge {
  let value = strip_comments(value);
  let mut clauses = value.split(';');
  let Some(authserv_id) = clauses
    .next()
    .and_then(|first| first.split_whitespace().next())
    .map(str::to_ascii_lowercase)
  else {
    return Merge::Malformed;
  };
  let domain = registrable(&authserv_id);
  let mut fresh = Authentication::default();
  let (found, started) = match into {
    Some(existing) if existing.authserv_domain == domain => (existing, false),
    Some(_) => return Merge::OtherDomain,
    None => {
      fresh.authserv_domain = domain;
      (&mut fresh, true)
    }
  };
  if !found.authserv_ids.contains(&authserv_id) {
    found.authserv_ids.push(authserv_id);
  }
  for clause in clauses {
    let clause = clause.trim();
    let Some((method, rest)) = clause.split_once('=') else {
      continue;
    };
    let method = method.trim().to_ascii_lowercase();
    let mut words = rest.split_whitespace();
    let Some(result) = words.next() else {
      continue;
    };
    let detail = words.collect::<Vec<_>>().join(" ");
    let outcome = AuthResult {
      result: result.to_ascii_lowercase(),
      detail: (!detail.is_empty()).then_some(detail),
    };
    match method.as_str() {
      "spf" if found.spf.is_none() => found.spf = Some(outcome),
      "dmarc" if found.dmarc.is_none() => found.dmarc = Some(outcome),
      "dkim" => {
        if outcome.result == "pass"
          && let Some(domain) = dkim_domain(outcome.detail.as_deref().unwrap_or_default())
          && !found.dkim_pass_domains.contains(&domain)
        {
          found.dkim_pass_domains.push(domain);
        }
        if found.dkim.is_none() {
          found.dkim = Some(outcome);
        }
      }
      _ => {}
    }
  }
  if started {
    Merge::Started(Box::new(fresh))
  } else {
    Merge::Added
  }
}

/// `header.d=example.com`, else the domain of `header.i=@example.com`.
fn dkim_domain(detail: &str) -> Option<String> {
  let property = |key: &str| {
    detail.split_whitespace().find_map(|word| {
      let (name, value) = word.split_once('=')?;
      name
        .eq_ignore_ascii_case(key)
        .then(|| value.trim_matches('"').to_ascii_lowercase())
    })
  };
  property("header.d")
    .or_else(|| property("header.i").and_then(|i| i.rsplit_once('@').map(|(_, domain)| domain.to_owned())))
    .filter(|domain| !domain.is_empty())
}

fn parse_dkim_signature(value: &str) -> Option<DkimSignature> {
  let mut domain = None;
  let mut selector = None;
  for tag in value.split(';') {
    let Some((name, tag_value)) = tag.split_once('=') else {
      continue;
    };
    let tag_value: String = tag_value.chars().filter(|c| !c.is_whitespace()).collect();
    match name.trim() {
      "d" => domain = Some(tag_value.to_ascii_lowercase()),
      "s" => selector = Some(tag_value),
      _ => {}
    }
  }
  let domain = domain.filter(|domain| !domain.is_empty())?;
  Some(DkimSignature {
    domain,
    selector: selector.filter(|selector| !selector.is_empty()),
  })
}

/// The address in a header value: inside the last `<…>`, else the first word with `@`.
fn address_in(value: &str) -> Option<String> {
  let value = strip_comments(value);
  let address = match (value.rfind('<'), value.rfind('>')) {
    (Some(open), Some(close)) if open < close => value[open + 1..close].trim().to_owned(),
    _ => value
      .split(|c: char| c.is_whitespace() || c == ',')
      .find(|word| word.contains('@'))
      .unwrap_or_default()
      .trim_matches(['"', '\''])
      .to_owned(),
  };
  (address.contains('@') && !address.chars().any(char::is_whitespace)).then(|| address.to_ascii_lowercase())
}

fn parse_hop(value: &str) -> Hop {
  let (route, date) = match value.rsplit_once(';') {
    Some((route, date)) => (route, Some(date.trim())),
    None => (value, None),
  };
  let route = strip_comments(route);
  let words: Vec<&str> = route.split_whitespace().collect();
  let after = |key: &str| {
    words
      .iter()
      .position(|word| word.eq_ignore_ascii_case(key))
      .and_then(|at| words.get(at + 1))
      .map(|word| (*word).to_owned())
  };
  Hop {
    from: after("from"),
    by: after("by"),
    with: after("with"),
    date: date.and_then(parse_date),
  }
}

fn parse_date(text: &str) -> Option<i64> {
  mail_parser::DateTime::parse_rfc822(text).map(|date| date.to_timestamp())
}

fn domain_of(address: &str) -> Option<&str> {
  address
    .rsplit_once('@')
    .map(|(_, domain)| domain)
    .filter(|domain| !domain.is_empty())
}

/// Relaxed alignment: the same domain, or one a subdomain of the other.
fn aligned(left: &str, right: &str) -> bool {
  left == right || left.ends_with(&format!(".{right}")) || right.ends_with(&format!(".{left}"))
}

fn mismatches(report: &HeaderReport) -> Vec<String> {
  let mut facts = Vec::new();
  let from = report.from.as_deref().and_then(domain_of);
  if let (Some(from), Some(path)) = (from, report.return_path.as_deref().and_then(domain_of))
    && !aligned(from, path)
  {
    facts.push(format!(
      "the From domain {from} differs from the Return-Path domain {path}"
    ));
  }
  if let Some(from) = from {
    let auth = report.authentication.as_ref();
    let passed = auth.map(|auth| auth.dkim_pass_domains.clone()).unwrap_or_default();
    if auth.is_some_and(|auth| auth.dkim.is_some()) || !report.dkim_signatures.is_empty() {
      let domains: Vec<String> = if auth.is_some_and(|auth| auth.dkim.is_some()) {
        passed
      } else {
        report
          .dkim_signatures
          .iter()
          .map(|signature| signature.domain.clone())
          .collect()
      };
      if !domains.iter().any(|domain| aligned(from, domain)) {
        let listed = if domains.is_empty() {
          "no DKIM signature passed".to_owned()
        } else {
          format!("DKIM domains: {}", domains.join(", "))
        };
        facts.push(format!(
          "the From domain {from} matches no DKIM domain that signed it ({listed})"
        ));
      }
    } else {
      facts.push(format!(
        "the message carries no DKIM signature for the From domain {from}"
      ));
    }
  }
  if let (Some(from), Some(reply)) = (from, report.reply_to.as_deref().and_then(domain_of))
    && !aligned(from, reply)
  {
    facts.push(format!(
      "the Reply-To domain {reply} differs from the From domain {from}"
    ));
  }
  match &report.authentication {
    Some(auth) => {
      for (name, outcome) in [("SPF", &auth.spf), ("DMARC", &auth.dmarc)] {
        match outcome {
          Some(outcome) if outcome.result != "pass" => facts.push(format!(
            "{name} is {} according to {}",
            outcome.result, auth.authserv_domain
          )),
          None => facts.push(format!(
            "{} ({}) reported no {name} result",
            auth.authserv_domain,
            auth.authserv_ids.join(", ")
          )),
          Some(_) => {}
        }
      }
    }
    None => facts
      .push("no Authentication-Results header: the receiving server reported no SPF, DKIM, or DMARC result".to_owned()),
  }
  facts
}
