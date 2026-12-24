//! Compile the OS-filtered union and one bot's exact grant into a single callable surface at startup.

use std::collections::HashMap;

use serde_json::Value;

use crate::capabilities as caps;
use crate::mail::MailRuntime;
use crate::tools::{self, ToolDefinition};
use crate::{BotAccess, ServerConfig};

pub(super) struct Access {
  pub listed: Vec<&'static str>,
  pub disabled_provider: Vec<&'static str>,
  pub mail_unavailable: Vec<&'static str>,
  pub mail: HashMap<&'static str, MailRuntime>,
  inline: Vec<&'static str>,
  can_send_message_files: bool,
  pub approvals: Option<crate::BotApprovals>,
}

impl Access {
  pub fn new(bot: &BotAccess, config: &ServerConfig, runtime: Option<&MailRuntime>) -> Self {
    let granted = |name: &str| bot.tool_names.iter().any(|grant| grant == name);
    let mut listed = Vec::new();
    let mut disabled_provider = Vec::new();
    let mut mail_unavailable = Vec::new();
    for tool in tools::tools_for_capabilities(&config.enabled_capabilities) {
      if tool.provider == "abridge" || !granted(tool.name) || !in_scope(bot, tool) {
        continue;
      }
      if !config
        .enabled_providers
        .iter()
        .any(|p| p.enabled && p.name == tool.provider)
      {
        disabled_provider.push(tool.name);
      } else if tool.provider == "mail" && runtime.is_none() {
        mail_unavailable.push(tool.name);
      } else {
        listed.push(tool.name);
      }
    }
    let mail = runtime
      .map(|runtime| runtime.bot_views(&bot.mail_account_tools, &listed))
      .unwrap_or_default();
    listed.retain(|name| !name.starts_with("mail_") || mail.contains_key(name));
    if super::cross_search::STORES
      .iter()
      .any(|(name, _)| listed.contains(name))
    {
      listed.push(tools::TOOL_SEARCH_ITEMS);
    }
    listed.push(tools::TOOL_GET_SKILL_GUIDE);
    let inline = tools::INLINE_GRANTS
      .into_iter()
      .filter(|id| granted(id) && config.enabled_capabilities.iter().any(|cap| cap == id))
      .collect();
    Self {
      listed,
      disabled_provider,
      mail_unavailable,
      mail,
      inline,
      can_send_message_files: bot.can_send_message_files,
      approvals: bot.approvals.clone(),
    }
  }

  /// Check presence, including null and empty arrays: either can clear existing data.
  pub fn allows_arguments(&self, tool: &ToolDefinition, arguments: &Value) -> bool {
    if matches!(
      tool.name,
      tools::TOOL_OPEN_NAVIGATION | tools::TOOL_CALCULATE_ROUTE | tools::TOOL_ESTIMATE_TRAVEL_TIME
    ) && !self.listed.contains(&tools::TOOL_GET_PLACE)
    {
      let mut stops = ["source", "destination"]
        .into_iter()
        .filter_map(|key| arguments.get(key))
        .chain(
          arguments
            .get("waypoints")
            .and_then(Value::as_array)
            .into_iter()
            .flatten(),
        );
      if stops.any(|stop| !stop["coordinate"].is_object()) {
        return false;
      }
    }
    arguments.as_object().is_none_or(|fields| {
      fields
        .iter()
        .all(|(key, value)| self.allows_field(tool.name, key, Some(value)))
    })
  }

  pub fn schema(&self, tool: &ToolDefinition) -> Value {
    let mut schema = tools::input_schema(tool);
    if let Some(fields) = schema.get_mut("properties").and_then(Value::as_object_mut) {
      fields.retain(|key, _| self.allows_field(tool.name, key, None));
    }
    if tool.name == tools::TOOL_SEARCH_ITEMS {
      schema["properties"]["stores"]["items"]["enum"] = Value::Array(
        super::cross_search::STORES
          .iter()
          .filter(|(name, _)| self.listed.contains(name))
          .map(|(_, store)| Value::from(*store))
          .collect(),
      );
    }
    schema
  }

  pub fn review_policy(&self, tool: &ToolDefinition, arguments: &Value) -> Option<&crate::BotApprovals> {
    let policy = self.approvals.as_ref()?;
    if tool.provider == "mail" {
      // Narrow to the actual accounts after resolving identifiers, defaults and bulk selections.
      return policy
        .mail_account_tools
        .values()
        .any(|names| names.iter().any(|id| id == tool.name))
        .then_some(policy);
    }
    let asks = |name: &str| policy.tool_names.iter().any(|id| id == name);
    (asks(tool.name)
      || arguments.as_object().is_some_and(|fields| {
        fields
          .iter()
          .any(|(key, value)| action_for_field(tool.name, key, Some(value)).is_some_and(asks))
      }))
    .then_some(policy)
  }

  fn allows_field(&self, tool: &str, key: &str, value: Option<&Value>) -> bool {
    use tools::*;
    if let Some(action) = action_for_field(tool, key, value) {
      return self.inline.contains(&action)
        || self.listed.contains(&action)
        || (value.is_none() && action == TOOL_COMPLETE_REMINDER && self.listed.contains(&TOOL_UNCOMPLETE_REMINDER));
    }
    let required = match (tool, key) {
      (TOOL_MESSAGES_SEND_MESSAGE, "file_paths") => return self.can_send_message_files,
      (TOOL_MESSAGES_LIST_MESSAGES | TOOL_MESSAGES_SEARCH_MESSAGES, "file_available")
        if value != Some(&Value::Bool(false)) =>
      {
        TOOL_MESSAGES_GET_ATTACHMENT
      }
      (
        TOOL_MAIL_EXPORT_MESSAGES | TOOL_MAIL_UPDATE_MESSAGES | TOOL_MAIL_MOVE_MESSAGES | TOOL_MAIL_DELETE_MESSAGES,
        "search",
      ) => TOOL_MAIL_SEARCH_MESSAGES,
      (TOOL_MAIL_EXPORT_MESSAGES, "include_attachments") if value != Some(&Value::Bool(false)) => {
        TOOL_MAIL_GET_ATTACHMENT
      }
      (TOOL_MAIL_CREATE_DRAFT | TOOL_MAIL_SEND_MESSAGE, "reply_to_thread_identifier") => TOOL_MAIL_GET_THREAD,
      (
        TOOL_MAIL_CREATE_DRAFT | TOOL_MAIL_SEND_MESSAGE,
        "reply_to_message_identifier"
        | "forward_message_identifier"
        | "include_attachments"
        | "attach_message_identifiers",
      ) => TOOL_MAIL_GET_MESSAGE,
      (TOOL_MAIL_CREATE_DRAFT | TOOL_MAIL_SEND_MESSAGE, "attach_attachment_identifiers") => TOOL_MAIL_GET_ATTACHMENT,
      _ => return true,
    };
    if let Some(view) = self.mail.get(tool) {
      return view
        .accounts()
        .iter()
        .any(|account| view.allows(account.identifier(), required));
    }
    self.listed.contains(&required)
  }
}

/// An edit can invoke an independent action. Deny and Ask must use the same dependency, even for clears.
fn action_for_field(tool: &str, key: &str, value: Option<&Value>) -> Option<&'static str> {
  use tools::*;
  Some(match (tool, key) {
    (TOOL_CREATE_REMINDER | TOOL_UPDATE_REMINDER, "alarms") => caps::EVENTKIT_REMINDERS_ALARMS,
    (TOOL_CREATE_REMINDER | TOOL_UPDATE_REMINDER, "recurrence_rules") => caps::EVENTKIT_REMINDERS_RECURRENCE,
    (TOOL_CREATE_EVENT | TOOL_UPDATE_EVENT, "alarms") => caps::EVENTKIT_EVENTS_ALARMS,
    (TOOL_CREATE_EVENT | TOOL_UPDATE_EVENT, "recurrence_rules") => caps::EVENTKIT_EVENTS_RECURRENCE,
    (TOOL_UPDATE_REMINDER, "calendar_identifier") => TOOL_MOVE_REMINDER,
    (TOOL_UPDATE_EVENT, "calendar_identifier") => TOOL_MOVE_EVENT,
    (TOOL_CREATE_REMINDER | TOOL_UPDATE_REMINDER, "is_completed" | "completion_date") => match value {
      Some(Value::Bool(false) | Value::Null) => TOOL_UNCOMPLETE_REMINDER,
      _ => TOOL_COMPLETE_REMINDER,
    },
    _ => return None,
  })
}

fn in_scope(bot: &BotAccess, tool: &ToolDefinition) -> bool {
  let (scope, create) = if tool.capability.starts_with("eventkit.reminders.") {
    (&bot.reminder_list_ids, tools::TOOL_CREATE_LIST)
  } else if tool.provider == "eventkit" {
    (&bot.calendar_ids, tools::TOOL_CREATE_CALENDAR)
  } else {
    return true;
  };
  scope.as_ref().is_none_or(|ids| !ids.is_empty() && tool.name != create)
}
