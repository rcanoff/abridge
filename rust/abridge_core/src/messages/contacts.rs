//! Names for message handles from the Contacts provider. Messages stores only handles (a phone number in E.164 form,
//! or an email address); when the caller may read contacts, one `list_contacts` call through `ProviderBridge` maps
//! them to the contact's name. A failed or disabled lookup leaves every handle without a name, and the response
//! says so in `names_note`.

use rusqlite::Connection;
use serde_json::Value;
use std::collections::HashMap;

use super::error::MessagesError;
use crate::config::ProviderRequest;
use crate::providers::ProviderBridge;

/// Fewest digits a phone number needs before its trailing digits are compared.
const SHORT_NUMBER: usize = 7;
/// Only an unprefixed local number can abbreviate a longer handle.
const LONG_NUMBER: usize = 10;

/// Why this call has no contact names.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Unavailable {
  #[default]
  No,
  Disabled,
  Failed,
}

/// Contacts missing an identifier remain distinct, even if they have the same display name.
struct Person {
  id: String,
  name: String,
}

#[derive(Default)]
pub(crate) struct Names {
  people: Vec<Person>,
  full: HashMap<String, Owners>,
  local: HashMap<String, Owners>,
  emails: HashMap<String, Owners>,
  /// Local number to its unique full number in Contacts and Messages; `None` means more than one.
  aliases: HashMap<String, Option<String>>,
  unavailable: Unavailable,
}

impl Names {
  /// Names from the contacts provider; none when it is not given (Contacts read is off) or its call fails.
  pub(crate) fn load(contacts: Option<&dyn ProviderBridge>) -> Self {
    let Some(provider) = contacts else {
      return Self::unavailable(Unavailable::Disabled);
    };
    let response = provider.call_provider(ProviderRequest {
      provider: "contacts".into(),
      operation: "list_contacts".into(),
      payload_json: "{}".into(),
      reminder_list_ids: None,
      calendar_ids: None,
      contact_ids: None,
    });
    if !response.ok {
      tracing::debug!("contacts lookup for messages failed");
      return Self::unavailable(Unavailable::Failed);
    }
    match serde_json::from_str::<Value>(&response.payload_json) {
      Ok(value) if value.is_array() => Self::from_contacts(&value),
      _ => Self::unavailable(Unavailable::Failed),
    }
  }

  fn unavailable(reason: Unavailable) -> Self {
    Self {
      unavailable: reason,
      ..Self::default()
    }
  }

  /// The top-level `names_note` when this call has no contact names.
  pub(crate) fn note(&self) -> Option<&'static str> {
    match self.unavailable {
      Unavailable::No => None,
      Unavailable::Disabled => Some(
        "Contact names are not available: this agent cannot list contacts. People appear as handles \
         only; query, from, and chat_name match handles (phone numbers and addresses) and group names, not \
         contact names.",
      ),
      Unavailable::Failed => Some(
        "Contact names are not available: the contacts lookup failed. People appear as handles only; query, from, \
         and chat_name match handles (phone numbers and addresses) and group names, not contact names.",
      ),
    }
  }

  /// A shared handle is not evidence that two contacts are one person.
  pub(crate) fn from_contacts(value: &Value) -> Self {
    let mut names = Self::default();
    for contact in value.as_array().into_iter().flatten() {
      let person = display_name(contact).map(|name| {
        let person = names.people.len();
        let id = contact
          .get("identifier")
          .and_then(Value::as_str)
          .filter(|id| !id.is_empty())
          .map_or_else(|| format!("row:{person}"), |id| format!("id:{id}"));
        names.people.push(Person { id, name });
        person
      });
      for phone in labeled_strings(contact.get("phone_numbers"), "string_value") {
        names.add_phone(&phone, person);
      }
      for email in labeled_strings(contact.get("email_addresses"), "") {
        if let Some(email) = normalize_email(&email) {
          record(&mut names.emails, email, person);
        }
      }
    }
    names
  }

  fn add_phone(&mut self, phone: &str, person: Option<usize>) {
    let Some(digits) = phone_digits(phone) else {
      return;
    };
    let index = if is_local(phone, &digits) {
      &mut self.local
    } else {
      &mut self.full
    };
    record(index, digits, person);
  }

  /// Bind only local numbers relevant to this call. Repeated services for one full number are not a collision.
  pub(super) fn bind_handles(&mut self, conn: &Connection, arguments: &Value) -> Result<(), MessagesError> {
    let requested = arguments
      .get("to")
      .and_then(Value::as_str)
      .or_else(|| arguments.get("chat_name")?.as_str())
      .and_then(|text| phone_digits(text).filter(|digits| is_local(text, digits)));
    if self.local.is_empty() && self.full.is_empty() && requested.is_none() {
      return Ok(());
    }
    let mut observe = |digits: &str, from_contacts: bool, local: bool| {
      for suffix in local_suffixes(digits) {
        // A short handle is the query, not a second expansion of itself.
        if (local && suffix == digits)
          || (!from_contacts
            && requested.as_deref() != Some(suffix)
            && !self.local.contains_key(suffix)
            && !self.aliases.contains_key(suffix))
        {
          continue;
        }
        match self.aliases.get_mut(suffix) {
          Some(value) if value.as_deref() != Some(digits) => *value = None,
          Some(_) => {}
          None => {
            self.aliases.insert(suffix.to_owned(), Some(digits.to_owned()));
          }
        }
      }
    };
    for digits in self.full.keys() {
      observe(digits, true, false);
    }
    for digits in self.local.keys() {
      observe(digits, true, true);
    }
    let mut stmt = conn.prepare("SELECT id FROM handle WHERE id IS NOT NULL")?;
    let mut handles = stmt.query([])?;
    while let Some(row) = handles.next()? {
      let handle: String = row.get(0)?;
      if let Some(digits) = phone_digits(&handle) {
        observe(&digits, false, is_local(&handle, &digits));
      }
    }
    Ok(())
  }

  pub(super) fn ambiguous_local(&self, digits: &str) -> bool {
    self.aliases.get(digits).is_some_and(Option::is_none)
  }

  /// A raw send may acquire a country code in Messages, but never a different known number.
  pub(super) fn matches_recipient(&self, handle: &str, requested: &str) -> bool {
    if requested.contains('@') {
      return normalize_email(handle).as_deref() == Some(requested);
    }
    let Some(digits) = phone_digits(handle) else {
      return false;
    };
    digits == requested.strip_prefix('+').unwrap_or(requested)
      || self.aliases.get(requested).and_then(Option::as_ref) == Some(&digits)
  }

  /// A shared or ambiguous handle still competes with namesakes, but never supplies a display label.
  pub(super) fn contact(&self, handle: &str, wanted: Option<&str>) -> Option<(&str, Option<&str>)> {
    let lookup = |owners: &Owners, ambiguous: bool| {
      let person = owners
        .indices()
        .filter_map(|index| self.people.get(index))
        .find(|person| wanted.is_none_or(|name| person.name.trim().to_lowercase() == name))?;
      let unique = !ambiguous && matches!(owners, Owners::One(_));
      Some((person.name.as_str(), unique.then_some(person.id.as_str())))
    };
    if let Some(email) = normalize_email(handle) {
      return lookup(self.emails.get(&email)?, false);
    }
    let digits = phone_digits(handle)?;
    if let Some(owners) = self.full.get(&digits) {
      return lookup(owners, false);
    }
    if is_local(handle, &digits) && !self.local.contains_key(&digits) {
      let mut candidates = self
        .full
        .iter()
        .chain(&self.local)
        .filter(|(number, _)| number.ends_with(&digits));
      let (_, first) = candidates.next()?;
      let second = candidates.next();
      let ambiguous = second.is_some() || self.ambiguous_local(&digits);
      return lookup(first, ambiguous).or_else(|| {
        second
          .into_iter()
          .chain(candidates)
          .find_map(|(_, owners)| lookup(owners, true))
      });
    }
    let suffix = local_suffixes(&digits).find(|suffix| self.local.contains_key(*suffix))?;
    let ambiguous = self
      .aliases
      .get(suffix)
      .is_some_and(|number| number.as_ref() != Some(&digits));
    lookup(self.local.get(suffix)?, ambiguous)
  }

  /// Withhold ambiguous labels even on a direct read by chat identifier.
  pub(crate) fn name(&self, handle: &str) -> Option<&str> {
    self.contact(handle, None).and_then(|(name, id)| id.map(|_| name))
  }
}

/// Most handles have one owner. Retain the other names only when the address is shared.
enum Owners {
  One(Option<usize>),
  Shared(Vec<usize>),
}

impl Owners {
  fn indices(&self) -> impl Iterator<Item = usize> + '_ {
    match self {
      Self::One(index) => index.as_slice(),
      Self::Shared(indices) => indices.as_slice(),
    }
    .iter()
    .copied()
  }
}

fn record(index: &mut HashMap<String, Owners>, key: String, person: Option<usize>) {
  index
    .entry(key)
    .and_modify(|owners| match owners {
      Owners::One(first) if *first != person => {
        *owners = Owners::Shared(first.iter().copied().chain(person).collect());
      }
      Owners::Shared(indices) => indices.extend(person),
      Owners::One(_) => {}
    })
    .or_insert(Owners::One(person));
}

fn local_suffixes(digits: &str) -> impl Iterator<Item = &str> {
  (SHORT_NUMBER..=LONG_NUMBER.min(digits.len()))
    .rev()
    .map(move |width| &digits[digits.len() - width..])
}

pub(super) fn is_local(text: &str, digits: &str) -> bool {
  !text.trim_start().starts_with('+') && digits.len() <= LONG_NUMBER
}

/// The digits of a phone number, or `None` for text that is not one (an email, a business handle, too few digits).
pub(crate) fn phone_digits(text: &str) -> Option<String> {
  let trimmed = text.trim();
  if trimmed.contains('@') || trimmed.chars().any(char::is_alphabetic) {
    return None;
  }
  let digits: String = trimmed.chars().filter(char::is_ascii_digit).collect();
  (digits.len() >= SHORT_NUMBER).then_some(digits)
}

pub(crate) fn normalize_email(text: &str) -> Option<String> {
  let trimmed = text.trim();
  let trimmed = trimmed.strip_prefix("mailto:").unwrap_or(trimmed);
  (trimmed.contains('@') && !trimmed.contains(char::is_whitespace)).then(|| trimmed.to_lowercase())
}

/// Only the lookup may abbreviate a number. An explicit international lookup requires all its digits.
pub(crate) fn same_handle(left: &str, right: &str) -> bool {
  if let (Some(left), Some(right)) = (normalize_email(left), normalize_email(right)) {
    return left == right;
  }
  match (phone_digits(left), phone_digits(right)) {
    (Some(candidate), Some(wanted)) => {
      candidate == wanted || (is_local(right, &wanted) && candidate.ends_with(&wanted))
    }
    _ => false,
  }
}

/// Whether `from` names this sender handle: the same phone number or address, part of the handle, or a contact name
/// matching `from` with the shared fuzzy syntax.
pub(crate) fn sender_matches(handle: &str, from: &str, names: &Names) -> bool {
  if same_handle(handle, from) || handle.to_lowercase().contains(&from.trim().to_lowercase()) {
    return true;
  }
  names.name(handle).is_some_and(|name| {
    let field = [vec![crate::fuzzy::Field {
      label: std::borrow::Cow::Borrowed("name"),
      text: name,
      weight: 1,
      per_line: false,
    }]];
    !crate::fuzzy::search(&field, from, 0, 1).is_empty()
  })
}

fn display_name(contact: &Value) -> Option<String> {
  let text = |key: &str| {
    contact
      .get(key)
      .and_then(Value::as_str)
      .map(str::trim)
      .filter(|value| !value.is_empty())
  };
  let parts: Vec<&str> = ["name_prefix", "given_name", "middle_name", "family_name", "name_suffix"]
    .into_iter()
    .filter_map(text)
    .collect();
  if parts.is_empty() {
    text("organization_name")
      .or_else(|| text("nickname"))
      .map(str::to_owned)
  } else {
    Some(parts.join(" "))
  }
}

fn labeled_strings(value: Option<&Value>, nested: &str) -> Vec<String> {
  value
    .and_then(Value::as_array)
    .into_iter()
    .flatten()
    .filter_map(|entry| match entry.get("value")? {
      Value::String(text) => Some(text.clone()),
      Value::Object(object) if !nested.is_empty() => object.get(nested)?.as_str().map(str::to_owned),
      _ => None,
    })
    .filter(|text| !text.trim().is_empty())
    .collect()
}

#[cfg(test)]
mod tests {
  use super::{Names, same_handle};
  use serde_json::json;

  fn names() -> Names {
    Names::from_contacts(&json!([
      {
        "given_name": "Jordan", "family_name": "Park",
        "phone_numbers": [{ "label": "mobile", "value": { "string_value": "(555) 555-0101" } }],
        "email_addresses": [{ "label": "home", "value": "JPark@Example.com" }]
      },
      {
        "given_name": "Riley", "family_name": "Brooks",
        "phone_numbers": [{ "value": { "string_value": "+44 20 7946 0102" } }, { "value": { "string_value": "555-0103" } }]
      },
      { "organization_name": "Example Pizza", "phone_numbers": [{ "value": { "string_value": "+1 555 555 0104" } }] },
      { "phone_numbers": [{ "value": { "string_value": "+1 555 555 0105" } }] }
    ]))
  }

  #[test]
  fn resolves_numbers_across_formats_and_emails_by_case() {
    let names = names();
    assert_eq!(names.name("+15555550101"), Some("Jordan Park"));
    assert_eq!(names.name("jpark@example.com"), Some("Jordan Park"));
    assert_eq!(names.name("+442079460102"), Some("Riley Brooks"));
    assert_eq!(names.name("+15555550103"), Some("Riley Brooks"));
    assert_eq!(names.name("+15555550104"), Some("Example Pizza"));
    assert_eq!(names.name("+15555550105"), None);
    assert_eq!(names.name("urn:biz:1234"), None);
    assert_eq!(names.name("rbrooks@example.com"), None);
  }

  #[test]
  fn compares_handles() {
    assert!(same_handle("+15555550101", "(555) 555-0101"));
    assert!(same_handle("JPARK@example.com", "jpark@example.com"));
    assert!(!same_handle("+12075550142", "+442075550142"));
    assert!(!same_handle("+2075550142", "+442075550142"));
    assert!(!same_handle("+12075550142", "442075550142"));
    assert!(!same_handle("+15555550101", "+15555550102"));
    assert!(!same_handle("jpark@example.com", "+15555550101"));
  }

  #[test]
  fn shared_suffixes_never_attach_the_first_contact() {
    let names = Names::from_contacts(&json!([
      {"given_name": "Alex Martin", "phone_numbers": [{"value": "+1 207 555 0142"}]},
      {"given_name": "Alex Taylor", "phone_numbers": [{"value": "+44 20 7555 0142"}]}
    ]));
    assert_eq!(names.name("+12075550142"), Some("Alex Martin"));
    assert_eq!(names.name("+442075550142"), Some("Alex Taylor"));
    assert_eq!(names.name("207 555 0142"), None);
    assert_eq!(names.name("+332075550142"), None);
  }
}
