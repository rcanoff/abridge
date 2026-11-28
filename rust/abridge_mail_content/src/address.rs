//! Email addresses: the parsed `{name, address}` shape, parsing of user-written addresses, and validation.

use std::fmt;

use crate::error::AddressError;
use crate::text::is_header_breaking;

const MAX_ADDRESS_LEN: usize = 254;
const MAX_LOCAL_LEN: usize = 64;
const MAX_NAME_CHARS: usize = 256;

/// A mailbox: optional display name plus address.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Address {
  /// Display name, without quotes.
  pub name: Option<String>,
  /// The `local@domain` address.
  pub address: String,
}

impl Address {
  /// Builds an address without validating it; empty names become `None`.
  pub fn new(name: Option<&str>, address: &str) -> Self {
    Self {
      name: name.map(str::trim).filter(|name| !name.is_empty()).map(str::to_string),
      address: address.trim().to_string(),
    }
  }

  /// Parses one address written as `Name <name@example.com>`, `"Name" <name@example.com>`, or `name@example.com`.
  pub fn parse(input: &str) -> Result<Self, AddressError> {
    if input.chars().any(is_header_breaking) {
      return Err(AddressError::ControlCharacter);
    }
    let input = input.trim();
    if input.is_empty() {
      return Err(AddressError::Empty);
    }
    let parsed = match find_angle_open(input) {
      Some(open) => {
        let rest = input.get(open + 1..).ok_or(AddressError::Malformed)?;
        let address = rest.strip_suffix('>').ok_or(AddressError::Malformed)?;
        if address.contains(['<', '>']) {
          return Err(AddressError::Malformed);
        }
        let name = parse_display_name(input.get(..open).unwrap_or_default())?;
        Self {
          name,
          address: address.trim().to_string(),
        }
      }
      None => {
        if input.contains(['<', '>', '"']) || input.contains(char::is_whitespace) {
          return Err(AddressError::Malformed);
        }
        Self {
          name: None,
          address: input.to_string(),
        }
      }
    };
    parsed.validate()?;
    Ok(parsed)
  }

  /// Parses a comma- or semicolon-separated list of addresses; empty entries are skipped.
  pub fn parse_list(input: &str) -> Result<Vec<Self>, AddressError> {
    split_list(input)?
      .into_iter()
      .filter(|item| !item.trim().is_empty())
      .map(Self::parse)
      .collect()
  }

  /// Checks the address and name: ASCII `local@domain` with a valid host name, no control characters, bounded length.
  pub fn validate(&self) -> Result<(), AddressError> {
    if let Some(name) = &self.name {
      if name.chars().any(is_header_breaking) {
        return Err(AddressError::ControlCharacter);
      }
      if name.chars().count() > MAX_NAME_CHARS {
        return Err(AddressError::TooLong);
      }
    }
    validate_addr_spec(&self.address)
  }

  /// Whether this is `address`, compared case-insensitively.
  pub fn is(&self, address: &str) -> bool {
    self.address.eq_ignore_ascii_case(address.trim())
  }
}

impl fmt::Display for Address {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match &self.name {
      Some(name) if needs_quotes(name) => {
        let escaped = name.replace('\\', "\\\\").replace('"', "\\\"");
        write!(f, "\"{escaped}\" <{}>", self.address)
      }
      Some(name) => write!(f, "{name} <{}>", self.address),
      None => f.write_str(&self.address),
    }
  }
}

fn needs_quotes(name: &str) -> bool {
  name.chars().any(|c| "()<>[]:;@\\,.\"".contains(c))
}

/// Position of the `<` that opens the address, ignoring any inside a quoted name.
fn find_angle_open(input: &str) -> Option<usize> {
  let mut in_quotes = false;
  let mut escaped = false;
  let mut found = None;
  for (index, c) in input.char_indices() {
    if escaped {
      escaped = false;
      continue;
    }
    match c {
      '\\' if in_quotes => escaped = true,
      '"' => in_quotes = !in_quotes,
      '<' if !in_quotes => {
        found = Some(index);
        break;
      }
      _ => {}
    }
  }
  found
}

fn parse_display_name(raw: &str) -> Result<Option<String>, AddressError> {
  let raw = raw.trim();
  if raw.is_empty() {
    return Ok(None);
  }
  let name = if let Some(inner) = raw.strip_prefix('"') {
    let inner = inner.strip_suffix('"').ok_or(AddressError::Malformed)?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
      match c {
        '\\' => out.push(chars.next().ok_or(AddressError::Malformed)?),
        '"' => return Err(AddressError::Malformed),
        _ => out.push(c),
      }
    }
    out
  } else {
    if raw.contains('"') {
      return Err(AddressError::Malformed);
    }
    raw.to_string()
  };
  let name = name.trim().to_string();
  Ok((!name.is_empty()).then_some(name))
}

fn split_list(input: &str) -> Result<Vec<&str>, AddressError> {
  let mut items = Vec::new();
  let mut start = 0;
  let mut in_quotes = false;
  let mut in_angle = false;
  let mut escaped = false;
  for (index, c) in input.char_indices() {
    if escaped {
      escaped = false;
      continue;
    }
    match c {
      '\\' if in_quotes => escaped = true,
      '"' if !in_angle => in_quotes = !in_quotes,
      '<' if !in_quotes => in_angle = true,
      '>' if !in_quotes => in_angle = false,
      ',' | ';' if !in_quotes && !in_angle => {
        items.push(input.get(start..index).unwrap_or_default());
        start = index + c.len_utf8();
      }
      _ => {}
    }
  }
  if in_quotes || in_angle {
    return Err(AddressError::Malformed);
  }
  items.push(input.get(start..).unwrap_or_default());
  Ok(items)
}

fn is_atext(c: char) -> bool {
  c.is_ascii_alphanumeric() || "!#$%&'*+-/=?^_`{|}~".contains(c)
}

/// Validates an ASCII `local@domain` address.
pub(crate) fn validate_addr_spec(address: &str) -> Result<(), AddressError> {
  if address.is_empty() {
    return Err(AddressError::Empty);
  }
  if address.chars().any(is_header_breaking) {
    return Err(AddressError::ControlCharacter);
  }
  if !address.is_ascii() {
    return Err(AddressError::NonAscii);
  }
  if address.len() > MAX_ADDRESS_LEN {
    return Err(AddressError::TooLong);
  }
  let (local, domain) = address.rsplit_once('@').ok_or(AddressError::MissingAt)?;
  if local.is_empty()
    || local.len() > MAX_LOCAL_LEN
    || local.starts_with('.')
    || local.ends_with('.')
    || local.contains("..")
    || !local.chars().all(|c| c == '.' || is_atext(c))
  {
    return Err(AddressError::InvalidLocalPart);
  }
  if is_host_name(domain) || is_domain_literal(domain) {
    Ok(())
  } else {
    Err(AddressError::InvalidDomain)
  }
}

/// A dotted host name with at least two labels of letters, digits and inner hyphens.
pub(crate) fn is_host_name(domain: &str) -> bool {
  if domain.is_empty() || domain.len() > 253 {
    return false;
  }
  let labels: Vec<&str> = domain.split('.').collect();
  labels.len() >= 2
    && labels.iter().all(|label| {
      !label.is_empty()
        && label.len() <= 63
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    })
}

fn is_domain_literal(domain: &str) -> bool {
  domain
    .strip_prefix('[')
    .and_then(|rest| rest.strip_suffix(']'))
    .is_some_and(|inner| {
      let inner = inner.strip_prefix("IPv6:").unwrap_or(inner);
      !inner.is_empty() && inner.chars().all(|c| c.is_ascii_hexdigit() || c == '.' || c == ':')
    })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn parses_common_forms() {
    assert_eq!(
      Address::parse("Jordan Park <jpark@example.com>").unwrap(),
      Address::new(Some("Jordan Park"), "jpark@example.com")
    );
    assert_eq!(
      Address::parse("\"Park, Jordan\" <jpark@example.com>").unwrap(),
      Address::new(Some("Park, Jordan"), "jpark@example.com")
    );
    assert_eq!(
      Address::parse(" rbrooks@example.com ").unwrap(),
      Address::new(None, "rbrooks@example.com")
    );
    assert_eq!(
      Address::parse("\"Riley \\\"RB\\\" Brooks\" <rbrooks@example.com>")
        .unwrap()
        .name
        .as_deref(),
      Some("Riley \"RB\" Brooks")
    );
  }

  #[test]
  fn parses_lists() {
    let list = Address::parse_list("\"Park, Jordan\" <jpark@example.com>, rbrooks@example.com;").unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].name.as_deref(), Some("Park, Jordan"));
    assert_eq!(list[1].address, "rbrooks@example.com");
  }

  #[test]
  fn rejects_bad_addresses() {
    assert_eq!(Address::parse(""), Err(AddressError::Empty));
    assert_eq!(Address::parse("jpark.example.com"), Err(AddressError::MissingAt));
    assert_eq!(
      Address::parse("j..park@example.com"),
      Err(AddressError::InvalidLocalPart)
    );
    assert_eq!(Address::parse("jpark@example"), Err(AddressError::InvalidDomain));
    assert_eq!(Address::parse("jpark@-example.com"), Err(AddressError::InvalidDomain));
    assert_eq!(
      Address::parse("Jordan <jpark@example.com"),
      Err(AddressError::Malformed)
    );
    assert_eq!(
      Address::parse("Jordan Park jpark@example.com"),
      Err(AddressError::Malformed)
    );
    assert_eq!(Address::parse("jpärk@example.com"), Err(AddressError::NonAscii));
    assert_eq!(
      Address::parse("Jordan\r\nBcc: x@example.com <jpark@example.com>"),
      Err(AddressError::ControlCharacter)
    );
    assert_eq!(
      Address::parse("jpark@example.com\nBcc: x@example.com"),
      Err(AddressError::ControlCharacter)
    );
    assert_eq!(
      Address::parse_list("\"open <jpark@example.com>"),
      Err(AddressError::Malformed)
    );
  }

  #[test]
  fn displays_with_quotes_when_needed() {
    assert_eq!(
      Address::new(Some("Park, Jordan"), "jpark@example.com").to_string(),
      "\"Park, Jordan\" <jpark@example.com>"
    );
    assert_eq!(
      Address::new(Some("Riley Brooks"), "rbrooks@example.com").to_string(),
      "Riley Brooks <rbrooks@example.com>"
    );
  }
}
