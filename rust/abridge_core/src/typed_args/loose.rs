//! Loose arguments: some clients send every argument as a string. For tools that accept that, values are coerced
//! to the type the tool's schema declares before validation: an integer, number, or boolean given as a string
//! becomes that type, and a list of strings given as one string becomes a list (a JSON array literal, or items
//! separated by commas or semicolons outside quotes and angle brackets). Values that do not parse are left as they
//! are, so validation reports them.

use serde_json::{Map, Value};

/// Coerces the top-level properties of `arguments` to the types `schema` declares.
pub(super) fn coerce(schema: &Value, mut arguments: Value) -> Value {
  let (Some(properties), Some(object)) = (
    schema.get("properties").and_then(Value::as_object),
    arguments.as_object_mut(),
  ) else {
    return arguments;
  };
  coerce_object(properties, object);
  arguments
}

fn coerce_object(properties: &Map<String, Value>, object: &mut Map<String, Value>) {
  for (key, value) in object.iter_mut() {
    let Some(property) = properties.get(key) else {
      continue;
    };
    if let Some(coerced) = coerce_value(property, value) {
      *value = coerced;
    }
  }
}

fn coerce_value(property: &Value, value: &Value) -> Option<Value> {
  let text = value.as_str()?.trim();
  match property.get("type").and_then(Value::as_str)? {
    "integer" => text.parse::<i64>().ok().map(Value::from),
    "number" => text
      .parse::<f64>()
      .ok()
      .filter(|number| number.is_finite())
      .map(Value::from),
    "boolean" => match text.to_ascii_lowercase().as_str() {
      "true" | "1" | "yes" => Some(Value::Bool(true)),
      "false" | "0" | "no" => Some(Value::Bool(false)),
      _ => None,
    },
    "array" if property.pointer("/items/type").and_then(Value::as_str) == Some("string") => Some(list(text)),
    _ => None,
  }
}

fn list(text: &str) -> Value {
  if text.starts_with('[')
    && let Ok(items @ Value::Array(_)) = serde_json::from_str::<Value>(text)
  {
    return items;
  }
  Value::Array(split(text).into_iter().map(Value::String).collect())
}

/// Splits on `,` and `;` outside double quotes and `<…>`, trimming items and dropping empty ones.
fn split(text: &str) -> Vec<String> {
  let mut items = Vec::new();
  let mut current = String::new();
  let (mut quoted, mut angle) = (false, false);
  for character in text.chars() {
    match character {
      '"' if !angle => quoted = !quoted,
      '<' if !quoted => angle = true,
      '>' if !quoted => angle = false,
      ',' | ';' if !quoted && !angle => {
        items.push(std::mem::take(&mut current));
        continue;
      }
      _ => {}
    }
    current.push(character);
  }
  items.push(current);
  items
    .into_iter()
    .map(|item| item.trim().to_owned())
    .filter(|item| !item.is_empty())
    .collect()
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  use super::coerce;

  fn schema() -> serde_json::Value {
    json!({ "type": "object", "properties": {
      "limit": { "type": "integer" },
      "unread": { "type": "boolean" },
      "to": { "type": "array", "items": { "type": "string" } },
      "query": { "type": "string" }
    }})
  }

  #[test]
  fn coerces_scalars_and_lists() {
    let out = coerce(
      &schema(),
      json!({ "limit": " 5 ", "unread": "True", "to": "\"Park, Jordan\" <jpark@example.com>; rbrooks@example.com,", "query": "7" }),
    );
    assert_eq!(
      out,
      json!({ "limit": 5, "unread": true, "to": ["\"Park, Jordan\" <jpark@example.com>", "rbrooks@example.com"], "query": "7" })
    );
  }

  #[test]
  fn reads_a_json_array_literal_and_leaves_bad_values() {
    let out = coerce(
      &schema(),
      json!({ "to": "[\"a@example.com\"]", "limit": "many", "unread": "maybe" }),
    );
    assert_eq!(
      out,
      json!({ "to": ["a@example.com"], "limit": "many", "unread": "maybe" })
    );
  }
}
