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
  pub chat_ids: Option<Vec<String>>,
  pub note_folder_ids: Option<Vec<String>>,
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
      chat_ids: bot.chat_ids.clone(),
      note_folder_ids: bot.note_folder_ids.clone(),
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

/// An empty scope lists nothing. A selection lists only tools that can stay inside it, so a new Notes,
/// Contacts, or Messages tool needs access to everything until it is added here.
fn in_scope(bot: &BotAccess, tool: &ToolDefinition) -> bool {
  use tools::*;
  let (scope, selectable) = match tool.provider {
    "eventkit" if tool.capability.starts_with("eventkit.reminders.") => {
      (&bot.reminder_list_ids, tool.name != TOOL_CREATE_LIST)
    }
    "eventkit" => (&bot.calendar_ids, tool.name != TOOL_CREATE_CALENDAR),
    "messages" => (
      &bot.chat_ids,
      matches!(
        tool.name,
        TOOL_MESSAGES_LIST_CHATS
          | TOOL_MESSAGES_LIST_MESSAGES
          | TOOL_MESSAGES_SEARCH_MESSAGES
          | TOOL_MESSAGES_GET_ATTACHMENT
          | TOOL_MESSAGES_SEND_MESSAGE
      ),
    ),
    // Notes itself picks where a deleted note goes, so deletion cannot stay inside a selection.
    "notes" => (
      &bot.note_folder_ids,
      matches!(
        tool.name,
        TOOL_NOTES_LIST_FOLDERS
          | TOOL_NOTES_LIST_NOTES
          | TOOL_NOTES_GET_NOTE
          | TOOL_NOTES_GET_ATTACHMENT
          | TOOL_NOTES_SEARCH_NOTES
          | TOOL_NOTES_CREATE_NOTE
          | TOOL_NOTES_UPDATE_NOTE
          | TOOL_NOTES_MOVE_NOTE
      ),
    ),
    "contacts" => (
      &bot.contact_ids,
      matches!(
        tool.name,
        TOOL_LIST_CONTACTS | TOOL_SEARCH_CONTACTS | TOOL_GET_CONTACT | TOOL_UPDATE_CONTACT | TOOL_DELETE_CONTACT
      ),
    ),
    _ => return true,
  };
  scope.as_ref().is_none_or(|ids| !ids.is_empty() && selectable)
}

#[cfg(test)]
mod tests {
  use std::sync::{Arc, Mutex};

  use serde_json::json;

  use super::*;
  use crate::messages::{Context, call_with_store, contact_names_allowed, test_contacts_payload, test_sample_store};
  use crate::providers::{ProviderBridge, ScopedProvider};
  use crate::{ProviderConfig, ProviderRequest, ProviderResponse};

  const PROVIDERS: [&str; 3] = ["contacts", "notes", "messages"];

  type Scope = Option<Vec<String>>;

  fn ids(id: &str) -> Scope {
    Some(vec![id.into()])
  }

  /// Every tool of the three providers is granted and on, so only the scopes decide what is listed.
  fn access(chat_ids: Scope, note_folder_ids: Scope, contact_ids: Scope) -> Access {
    let tools: Vec<_> = tools::list_bot_tools()
      .into_iter()
      .filter(|tool| PROVIDERS.contains(&tool.name.split('_').next().unwrap_or_default()))
      .collect();
    let bot = BotAccess {
      bot_id: "scoped".into(),
      bearer_token: "test".into(),
      tool_names: tools.iter().map(|tool| tool.name.clone()).collect(),
      reminder_list_ids: None,
      calendar_ids: None,
      mail_account_tools: Default::default(),
      can_send_message_files: false,
      approvals: None,
      chat_ids,
      note_folder_ids,
      contact_ids,
    };
    let config = ServerConfig {
      host: "127.0.0.1".into(),
      port: 3020,
      bots: vec![],
      app_version: "test".into(),
      enabled_providers: PROVIDERS
        .map(|name| ProviderConfig {
          name: name.into(),
          enabled: true,
        })
        .into(),
      enabled_capabilities: tools.into_iter().map(|tool| tool.capability_id).collect(),
      mail_accounts: vec![],
      mail_data_dir: String::new(),
    };
    Access::new(&bot, &config, None)
  }

  fn listed(access: &Access, provider: &str) -> Vec<&'static str> {
    let mut names: Vec<_> = access
      .listed
      .iter()
      .copied()
      .filter(|name| name.split('_').next() == Some(provider))
      .collect();
    names.sort_unstable();
    names
  }

  #[test]
  fn a_selection_lists_only_tools_that_stay_inside_it() {
    let all = access(None, None, None);
    let selected = access(ids("chat"), ids("folder"), ids("card"));
    assert_eq!(
      listed(&selected, "contacts"),
      [
        "contacts_delete_contact",
        "contacts_get_contact",
        "contacts_list_contacts",
        "contacts_search_contacts",
        "contacts_update_contact",
      ]
    );
    assert_eq!(
      listed(&selected, "notes"),
      [
        "notes_create_note",
        "notes_get_attachment",
        "notes_get_note",
        "notes_list_folders",
        "notes_list_notes",
        "notes_move_note",
        "notes_search_notes",
        "notes_update_note",
      ]
    );
    assert_eq!(listed(&selected, "messages"), listed(&all, "messages"));
    for name in [
      "contacts_list_groups",
      "contacts_list_containers",
      "contacts_create_contact",
      "contacts_link_contacts",
      "notes_create_folder",
      "notes_delete_folder",
      "notes_delete_note",
    ] {
      assert!(all.listed.contains(&name), "{name}");
    }
    assert_eq!(selected.chat_ids, ids("chat"));
    assert_eq!(selected.note_folder_ids, ids("folder"));
  }

  #[test]
  fn an_empty_scope_removes_only_its_own_provider() {
    let search = tools::resolve_tool(tools::TOOL_SEARCH_ITEMS).unwrap();
    let stores = |access: &Access| access.schema(search)["properties"]["stores"]["items"]["enum"].clone();
    let none = || Some(vec![]);

    let no_notes = access(ids("chat"), none(), None);
    assert!(listed(&no_notes, "notes").is_empty());
    assert!(no_notes.listed.contains(&tools::TOOL_CREATE_GROUP));
    assert_eq!(stores(&no_notes), json!(["messages"]));

    let no_messages = access(none(), ids("folder"), none());
    assert!(listed(&no_messages, "messages").is_empty());
    assert!(listed(&no_messages, "contacts").is_empty());
    assert_eq!(stores(&no_messages), json!(["notes"]));

    assert_eq!(
      access(none(), none(), none()).listed,
      [tools::TOOL_GET_SKILL_GUIDE],
      "no store is left to search"
    );
  }

  struct Recorder(Mutex<Vec<ProviderRequest>>);

  impl ProviderBridge for Recorder {
    fn call_provider(&self, request: ProviderRequest) -> ProviderResponse {
      self.0.lock().unwrap().push(request);
      ProviderResponse {
        ok: true,
        payload_json: test_contacts_payload(),
        error_json: None,
      }
    }
  }

  #[test]
  fn message_name_lookup_carries_the_contact_scope() {
    let store = test_sample_store();
    for (contact_ids, looks_up) in [(None, true), (ids("card"), true), (Some(vec![]), false)] {
      let access = access(None, None, contact_ids.clone());
      let bridge = Arc::new(Recorder(Mutex::default()));
      let provider = ScopedProvider {
        bridge: bridge.clone(),
        reminder_list_ids: None,
        calendar_ids: None,
        contact_ids: contact_ids.clone(),
      };
      let ctx = Context {
        provider: Some(&provider),
        contacts: contact_names_allowed(&access.listed),
        vision: false,
        read_attachments: false,
        chat_ids: access.chat_ids.as_deref(),
      };
      call_with_store(&store.path, "list_chats", &json!({}), &ctx).unwrap();
      let requests = bridge.0.lock().unwrap();
      assert_eq!(!requests.is_empty(), looks_up);
      for request in requests.iter() {
        assert_eq!(request.operation, "list_contacts");
        assert_eq!(request.contact_ids, contact_ids);
      }
    }
  }

  #[test]
  fn contact_scope_replaces_the_request_and_reaches_no_other_provider() {
    let provider = ScopedProvider {
      bridge: Arc::new(Recorder(Mutex::default())),
      reminder_list_ids: None,
      calendar_ids: None,
      contact_ids: ids("card"),
    };
    let scoped = |name: &str| {
      provider
        .scoped(ProviderRequest {
          provider: name.into(),
          operation: "any".into(),
          payload_json: "{}".into(),
          reminder_list_ids: None,
          calendar_ids: None,
          contact_ids: ids("other"),
        })
        .contact_ids
    };
    assert_eq!(scoped("contacts"), ids("card"));
    assert_eq!(scoped("eventkit"), None);
    assert_eq!(scoped("vision"), None);
  }
}
