//! Mail configuration: validation, secret redaction, FFI helpers, and statuses while stopped.

use super::fixture::{KEY_HEX, account_config};
use crate::config::{ProviderConfig, ServerConfig, validate_config};
use crate::error::CoreError;
use crate::mail::status::MailAccountState;
use crate::mail::{delete_mail_account_data, verify_mail_account};

const SECRET_PASSWORD: &str = "zq-app-pass-7781";

type Change = Box<dyn Fn(&mut crate::mail::MailAccountConfig)>;

fn server_config(accounts: Vec<crate::mail::MailAccountConfig>, dir: &str) -> ServerConfig {
  ServerConfig {
    host: "127.0.0.1".into(),
    port: 3020,
    bots: vec![crate::BotAccess {
      bot_id: "mail-test".into(),
      bearer_token: "test-token".into(),
      tool_names: vec!["mail_list_accounts".into()],
      reminder_list_ids: None,
      calendar_ids: None,
      mail_account_tools: accounts
        .iter()
        .map(|account| (account.identifier.clone(), vec!["mail_list_accounts".into()]))
        .collect(),
      can_send_message_files: false,
      approvals: None,
      chat_ids: None,
      note_folder_ids: None,
      contact_ids: None,
    }],
    app_version: "test".into(),
    enabled_providers: vec![ProviderConfig {
      name: "mail".into(),
      enabled: true,
    }],
    enabled_capabilities: vec!["mail.read".into()],
    mail_accounts: accounts,
    mail_data_dir: dir.into(),
  }
}

fn invalid(config: &ServerConfig) -> String {
  match validate_config(config) {
    Err(CoreError::InvalidConfig { message }) => message,
    other => panic!("expected invalid config, got {other:?}"),
  }
}

#[test]
fn accepts_valid_accounts() {
  let mut second = account_config("acct0002", SECRET_PASSWORD, KEY_HEX);
  second.address = "rbrooks@example.com".into();
  let config = server_config(
    vec![account_config("acct0001", SECRET_PASSWORD, KEY_HEX), second],
    "/tmp/abridge-mail",
  );
  assert!(validate_config(&config).is_ok());
  assert!(validate_config(&server_config(vec![], "")).is_ok());
}

#[test]
fn rejects_bad_accounts() {
  let base = || account_config("acct0001", SECRET_PASSWORD, KEY_HEX);
  let cases: Vec<(Change, &str)> = vec![
    (Box::new(|a| a.identifier = "ACCT0001".into()), "identifier"),
    (Box::new(|a| a.identifier = "acct001".into()), "identifier"),
    (Box::new(|a| a.address = "jpark-at-example.com".into()), "address"),
    (Box::new(|a| a.address = "jpark@localhost".into()), "address"),
    (Box::new(|a| a.imap_host = " ".into()), "IMAP host"),
    (Box::new(|a| a.smtp_host = String::new()), "SMTP host"),
    (Box::new(|a| a.imap_port = 0), "ports"),
    (Box::new(|a| a.smtp_port = 0), "ports"),
    (
      Box::new(|a| a.database_key = crate::mail::MailSecret::new("abc".into())),
      "database key",
    ),
    (
      Box::new(|a| a.database_key = crate::mail::MailSecret::new("g".repeat(64))),
      "database key",
    ),
  ];
  for (change, expected) in cases {
    let mut account = base();
    change(&mut account);
    let message = invalid(&server_config(vec![account], "/tmp/abridge-mail"));
    assert!(message.contains(expected), "{message}");
    assert!(!message.contains(SECRET_PASSWORD));
  }
}

#[test]
fn rejects_duplicates_and_relative_dir() {
  let a = account_config("acct0001", SECRET_PASSWORD, KEY_HEX);
  let mut same_id = account_config("acct0001", SECRET_PASSWORD, KEY_HEX);
  same_id.address = "rbrooks@example.com".into();
  assert!(invalid(&server_config(vec![a.clone(), same_id], "/tmp/m")).contains("duplicate mail account identifier"));
  let mut same_address = account_config("acct0002", SECRET_PASSWORD, KEY_HEX);
  same_address.address = "JPARK@example.com".into();
  assert!(invalid(&server_config(vec![a.clone(), same_address], "/tmp/m")).contains("duplicate mail account address"));
  assert!(invalid(&server_config(vec![a], "relative/dir")).contains("absolute"));
}

#[test]
fn rejects_bad_and_duplicate_aliases() {
  let mut a = account_config("acct0001", SECRET_PASSWORD, KEY_HEX);
  a.aliases = vec!["jordan@park.example".into()];
  let mut b = account_config("acct0002", SECRET_PASSWORD, KEY_HEX);
  b.address = "rbrooks@example.com".into();
  assert!(validate_config(&server_config(vec![a.clone(), b.clone()], "/tmp/m")).is_ok());
  let cases: Vec<(Vec<crate::mail::MailAccountConfig>, &str)> = {
    let mut not_address = a.clone();
    not_address.aliases = vec!["jordan-at-park".into()];
    let mut own_address = a.clone();
    own_address.aliases = vec!["JPark@example.com".into()];
    let mut twice = a.clone();
    twice.aliases = vec!["jordan@park.example".into(), "Jordan@Park.example".into()];
    let mut others_address = a.clone();
    others_address.aliases = vec!["RBrooks@example.com".into()];
    let mut others_alias = b.clone();
    others_alias.aliases = vec!["JORDAN@park.example".into()];
    vec![
      (vec![not_address], "not a valid email address"),
      (vec![own_address], "already the address or an alias"),
      (vec![twice], "already the address or an alias"),
      (vec![others_address, b.clone()], "already the address or an alias"),
      (vec![a.clone(), others_alias], "already the address or an alias"),
    ]
  };
  for (accounts, expected) in cases {
    let message = invalid(&server_config(accounts, "/tmp/m"));
    assert!(message.contains(expected), "{message}");
  }
}

#[test]
fn debug_never_prints_secrets() {
  let config = server_config(
    vec![account_config("acct0001", SECRET_PASSWORD, KEY_HEX)],
    "/tmp/abridge-mail",
  );
  let shown = format!("{config:?}");
  assert!(shown.contains("jpark@example.com"));
  assert!(shown.contains("<redacted>"));
  assert!(!shown.contains(SECRET_PASSWORD));
  assert!(!shown.contains(KEY_HEX));
  assert!(!shown.contains("test-token"));
  let settings = crate::mail::account::AccountSettings::from_config(
    account_config("acct0001", SECRET_PASSWORD, KEY_HEX),
    std::path::Path::new("/tmp/abridge-mail"),
  )
  .unwrap();
  let shown = format!("{settings:?}");
  assert!(!shown.contains(SECRET_PASSWORD));
  assert!(!shown.contains(KEY_HEX));
  assert!(shown.contains("/tmp/abridge-mail/acct0001.db"));
}

#[test]
fn verify_rejects_invalid_config_offline() {
  let mut account = account_config("acct0001", SECRET_PASSWORD, KEY_HEX);
  account.imap_port = 0;
  let verification = verify_mail_account(account);
  assert!(!verification.ok);
  assert_eq!(verification.code.as_deref(), Some("invalid_config"));
  assert!(!verification.message.unwrap_or_default().contains(SECRET_PASSWORD));
}

#[test]
fn deletes_account_files() {
  let dir = tempfile::tempdir().unwrap();
  let path = crate::mail::account::database_path(dir.path(), "acct0001");
  let key = abridge_mail_store::DatabaseKey::from_hex(KEY_HEX).unwrap();
  drop(abridge_mail_store::Store::open(&path, &key).unwrap());
  assert!(path.exists());
  let dir_text = dir.path().to_str().unwrap().to_owned();
  delete_mail_account_data(dir_text.clone(), "acct0001".into()).unwrap();
  assert!(!path.exists());
  delete_mail_account_data(dir_text, "acct0001".into()).unwrap();
  assert!(matches!(
    delete_mail_account_data("relative".into(), "acct0001".into()),
    Err(CoreError::InvalidConfig { .. })
  ));
  assert!(matches!(
    delete_mail_account_data("/tmp".into(), "../etc00".into()),
    Err(CoreError::InvalidConfig { .. })
  ));
}

#[test]
fn stopped_server_reports_offline_accounts() {
  let config = server_config(
    vec![account_config("acct0001", SECRET_PASSWORD, KEY_HEX)],
    "/tmp/abridge-mail",
  );
  let handle = crate::server::create_server(config, Box::new(Stub), None).unwrap();
  let statuses = handle.mail_account_statuses();
  assert_eq!(statuses.len(), 1);
  assert_eq!(statuses[0].identifier, "acct0001");
  assert_eq!(statuses[0].state, MailAccountState::Offline);
}

struct Stub;

impl crate::providers::ProviderBridge for Stub {
  fn call_provider(&self, _request: crate::config::ProviderRequest) -> crate::config::ProviderResponse {
    crate::config::ProviderResponse {
      ok: true,
      payload_json: "{}".into(),
      error_json: None,
    }
  }
}
