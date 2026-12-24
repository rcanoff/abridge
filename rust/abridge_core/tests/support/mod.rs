// Each integration test crate compiles this module and uses only part of it.
#![allow(dead_code)]

pub mod mock_provider;
pub mod port;

/// Existing single-client tests vary the server's coarse gates. Grant the fixture every public tool.
pub fn bots(token: &str) -> Vec<abridge_core::BotAccess> {
  vec![abridge_core::BotAccess {
    bot_id: "fixture".into(),
    bearer_token: token.into(),
    tool_names: abridge_core::list_bot_tools()
      .into_iter()
      .map(|tool| tool.name)
      .collect(),
    reminder_list_ids: None,
    calendar_ids: None,
    mail_account_tools: Default::default(),
    can_send_message_files: true,
    approvals: None,
    chat_ids: None,
    note_folder_ids: None,
    contact_ids: None,
  }]
}

pub fn mail_bots(token: &str, accounts: &[abridge_core::MailAccountConfig]) -> Vec<abridge_core::BotAccess> {
  let mut bots = bots(token);
  let bot = &mut bots[0];
  for account in accounts {
    let names = bot.tool_names.iter().filter(|name| name.starts_with("mail_"));
    bot
      .mail_account_tools
      .insert(account.identifier.clone(), names.cloned().collect());
  }
  bots
}
