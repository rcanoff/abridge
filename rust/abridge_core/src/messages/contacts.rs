//! Names for message handles from the Contacts provider. Messages stores only handles (a phone number in E.164 form,
//! or an email address); when the caller may read contacts, one `list_contacts` call through `ProviderBridge` maps
//! them to the contact's name. A failed or disabled lookup leaves every handle without a name, and the response
//! says so in `names_note`.

use serde_json::Value;
use std::collections::HashMap;

use crate::config::ProviderRequest;
use crate::providers::ProviderBridge;

/// Fewest digits a phone number needs before its trailing digits are compared.
const SHORT_NUMBER: usize = 7;
/// National significant number length compared across country codes (North American numbers).
const LONG_NUMBER: usize = 10;

/// Why this call has no contact names.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Unavailable {
  #[default]
  No,
  Disabled,
  Failed,
}

/// One contact: its identifier from the contacts lookup (the display name when it has none) and display name.
struct Person {
  id: String,
  name: String,
}

#[derive(Default)]
pub(crate) struct Names {
  people: Vec<Person>,
  full: HashMap<String, usize>,
  last_ten: HashMap<String, usize>,
  short: HashMap<String, usize>,
  emails: HashMap<String, usize>,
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
        "Contact names are not available: Contacts read is off in ABridge's Settings. People appear as handles \
         only; query, from, and chat_name match handles (phone numbers and addresses) and group names, not \
         contact names.",
      ),
      Unavailable::Failed => Some(
        "Contact names are not available: the contacts lookup failed. People appear as handles only; query, from, \
         and chat_name match handles (phone numbers and addresses) and group names, not contact names.",
      ),
    }
  }

  /// Names from a `list_contacts` payload: an array of serialized contacts. The first contact wins a shared number.
  pub(crate) fn from_contacts(value: &Value) -> Self {
    let mut names = Self::default();
    for contact in value.as_array().into_iter().flatten() {
      let Some(name) = display_name(contact) else {
        continue;
      };
      let id = contact
        .get("identifier")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map_or_else(|| name.clone(), str::to_owned);
      let person = names.people.len();
      names.people.push(Person { id, name });
      for phone in labeled_strings(contact.get("phone_numbers"), "string_value") {
        names.add_phone(&phone, person);
      }
      for email in labeled_strings(contact.get("email_addresses"), "") {
        if let Some(email) = normalize_email(&email) {
          names.emails.entry(email).or_insert(person);
        }
      }
    }
    names
  }

  fn add_phone(&mut self, phone: &str, person: usize) {
    let Some(digits) = phone_digits(phone) else {
      return;
    };
    if digits.len() >= LONG_NUMBER {
      self
        .last_ten
        .entry(digits[digits.len() - LONG_NUMBER..].to_owned())
        .or_insert(person);
    } else {
      self.short.entry(digits.clone()).or_insert(person);
    }
    self.full.entry(digits).or_insert(person);
  }

  fn person(&self, handle: &str) -> Option<&Person> {
    let index = if let Some(email) = normalize_email(handle) {
      self.emails.get(&email).copied()
    } else {
      let digits = phone_digits(handle)?;
      self
        .full
        .get(&digits)
        .or_else(|| {
          (digits.len() >= LONG_NUMBER)
            .then(|| self.last_ten.get(&digits[digits.len() - LONG_NUMBER..]))
            .flatten()
        })
        .or_else(|| {
          (SHORT_NUMBER..LONG_NUMBER)
            .rev()
            .filter(|width| digits.len() >= *width)
            .find_map(|width| self.short.get(&digits[digits.len() - width..]))
        })
        .copied()
    }?;
    self.people.get(index)
  }

  /// The contact name of a handle, when one matches.
  pub(crate) fn name(&self, handle: &str) -> Option<&str> {
    self.person(handle).map(|person| person.name.as_str())
  }

  /// The identifier of the contact a handle belongs to: two handles of one contact share it, two contacts with the
  /// same name do not.
  pub(crate) fn contact_id(&self, handle: &str) -> Option<&str> {
    self.person(handle).map(|person| person.id.as_str())
  }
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

/// Whether two handles name the same phone number or address.
pub(crate) fn same_handle(left: &str, right: &str) -> bool {
  if let (Some(left), Some(right)) = (normalize_email(left), normalize_email(right)) {
    return left == right;
  }
  match (phone_digits(left), phone_digits(right)) {
    (Some(left), Some(right)) => {
      let width = left.len().min(right.len()).min(LONG_NUMBER);
      left == right || left[left.len() - width..] == right[right.len() - width..]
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
    assert!(!same_handle("+15555550101", "+15555550102"));
    assert!(!same_handle("jpark@example.com", "+15555550101"));
  }
}
