use std::io::Write;
use std::net::TcpStream;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use super::*;
use abridge_core::{ActionApproval, BotApprovals, ProviderBridge, ProviderRequest, ProviderResponse, ServerHandle};
use support::port::http_get_body;

const EDIT: &str = "eventkit_reminders_update_reminder";
const MOVE: &str = "eventkit_reminders_move_reminder";
const COMPLETE: &str = "eventkit_reminders_complete_reminder";
const UNCOMPLETE: &str = "eventkit_reminders_uncomplete_reminder";
const EDIT_CONTACT: &str = "contacts_update_contact";

type Prompt = (Arc<ActionApproval>, ProviderRequest);

#[derive(Clone)]
struct Owner {
  prompts: mpsc::Sender<Prompt>,
  effects: Arc<Mutex<Vec<String>>>,
}

impl ProviderBridge for Owner {
  fn call_provider(&self, request: ProviderRequest) -> ProviderResponse {
    self.effects.lock().unwrap().push(request.payload_json);
    ProviderResponse {
      ok: true,
      payload_json: "{}".into(),
      error_json: None,
    }
  }
}

impl abridge_core::ApprovalBridge for Owner {
  fn request_approval(&self, _: Arc<ActionApproval>, _: String) {
    panic!("expected a scoped Apple request")
  }

  fn call_with_approval(&self, request: ProviderRequest, ticket: Arc<ActionApproval>) -> ProviderResponse {
    self.prompts.send((ticket.clone(), request.clone())).unwrap();
    if !ticket.wait_for_decision() || !ticket.begin_execution() {
      return ticket.failure();
    }
    self.call_provider(request)
  }
}

// Every HTTP fixture owns a real server sharing the process-wide Mac limit. Keep the scenarios
// independent while still dispatching simultaneous calls within each one.
static HOST: Mutex<()> = Mutex::new(());

struct Fixture {
  handle: Arc<ServerHandle>,
  port: u16,
  prompts: mpsc::Receiver<Prompt>,
  effects: Arc<Mutex<Vec<String>>>,
  _host: std::sync::MutexGuard<'static, ()>,
}

impl Fixture {
  fn start(asking: &[&str]) -> Self {
    let mut red = bot(
      "red",
      RED,
      &[
        EDIT,
        MOVE,
        COMPLETE,
        UNCOMPLETE,
        "eventkit.reminders.alarms",
        "eventkit.reminders.recurrence",
      ],
    );
    red.reminder_list_ids = Some(vec!["home".into(), "work".into()]);
    red.approvals = Some(BotApprovals {
      tool_names: asking.iter().map(|name| (*name).into()).collect(),
      ..Default::default()
    });
    let mut blue = bot("blue", BLUE, &[EDIT]);
    blue.approvals = red.approvals.clone();
    Self::with_config(config(vec![red, blue]))
  }

  fn with_config(cfg: ServerConfig) -> Self {
    let host = HOST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let port = cfg.port;
    let (tx, prompts) = mpsc::channel();
    let effects = Arc::default();
    let owner = Owner {
      prompts: tx,
      effects: Arc::clone(&effects),
    };
    let handle = abridge_core::create_server_with_approvals(cfg, Box::new(owner.clone()), Box::new(owner)).unwrap();
    handle.start().unwrap();
    Self {
      handle,
      port,
      prompts,
      effects,
      _host: host,
    }
  }

  fn submit(&self, key: &str, args: Value, expect_error: bool) -> (Prompt, thread::JoinHandle<Value>) {
    self.submit_tool(key, EDIT, args, expect_error)
  }

  fn submit_tool(
    &self,
    key: &str,
    tool: &'static str,
    args: Value,
    expect_error: bool,
  ) -> (Prompt, thread::JoinHandle<Value>) {
    let port = self.port;
    let key = key.to_owned();
    let result = thread::spawn(move || call(port, &key, tool, args, expect_error));
    (self.prompt(), result)
  }

  fn prompt(&self) -> Prompt {
    self
      .prompts
      .recv_timeout(Duration::from_secs(5))
      .expect("Mac approval request")
  }
}

fn edit(note: &str) -> Value {
  json!({"calendar_item_identifier":"r", "notes":note})
}

#[test]
fn same_id_is_not_authority_and_only_the_displayed_payload_can_run() {
  let f = Fixture::start(&[EDIT]);
  let ((first, request), a) = f.submit(RED, edit("private-a"), true);
  let ((second, _), b) = f.submit(RED, edit("private-b"), false);
  let ((blue, _), c) = f.submit(BLUE, edit("private-c"), true);
  assert_eq!(request.reminder_list_ids.unwrap(), ["home", "work"]);
  assert_eq!(first.bot_id(), "red");
  assert_eq!(first.tool_name(), EDIT);
  assert_eq!(blue.bot_id(), "blue");
  assert!(f.effects.lock().unwrap().is_empty());
  assert_eq!(http_get_body("/health", "127.0.0.1", f.port).0, 200);
  assert!(!first.begin_execution());
  second.decide(true);
  b.join().unwrap();
  assert!(!second.begin_execution());
  first.decide(false);
  first.decide(true);
  blue.decide(false);
  for result in [a, c] {
    let error = result.join().unwrap();
    assert_eq!(error["code"], "approval_denied");
    assert!(!error.to_string().contains("private-"));
  }
  let effects = f.effects.lock().unwrap();
  assert_eq!(effects.len(), 1);
  assert!(effects[0].contains("private-b"));
  assert!(!format!("{:?}", f.handle.usage_audit_entries()).contains("private-"));
}

#[test]
fn indirect_eventkit_capabilities_prompt_but_cannot_grant_a_missing_permission() {
  let f = Fixture::start(&[
    MOVE,
    COMPLETE,
    UNCOMPLETE,
    "eventkit.reminders.alarms",
    "eventkit.reminders.recurrence",
  ]);
  call(f.port, RED, EDIT, edit("direct"), false);
  for (key, value) in [
    ("is_completed", json!(true)),
    ("is_completed", json!(false)),
    ("completion_date", Value::Null),
    ("calendar_identifier", json!("work")),
    ("alarms", json!([])),
    ("recurrence_rules", Value::Null),
  ] {
    let mut args = json!({"calendar_item_identifier":"r"});
    args[key] = value;
    assert_eq!(
      call(f.port, BLUE, EDIT, args.clone(), true)["code"],
      "capability_disabled"
    );
    let ((ticket, _), result) = f.submit(RED, args, true);
    ticket.decide(false);
    assert_eq!(result.join().unwrap()["code"], "approval_denied");
  }
  assert_eq!(f.effects.lock().unwrap().len(), 1);
}

#[test]
fn cancellation_is_scoped_and_conservative_for_ambiguous_http_ids() {
  let f = Fixture::start(&[EDIT]);
  let ((one, _), a) = f.submit(RED, edit("one"), true);
  let ((two, _), b) = f.submit(RED, edit("two"), true);
  let ((other, _), c) = f.submit(BLUE, edit("other"), false);
  let cancel = json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}});
  assert_eq!(
    http_post("/mcp", "127.0.0.1", f.port, &cancel.to_string(), Some(RED)).0,
    204
  );
  one.decide(true);
  two.decide(true);
  other.decide(true);
  for result in [a, b] {
    assert_eq!(result.join().unwrap()["code"], "approval_cancelled");
  }
  c.join().unwrap();
  assert_eq!(f.effects.lock().unwrap().len(), 1);
}

#[test]
fn http_disconnect_withdraws_the_request_even_though_the_blocking_worker_survives() {
  let f = Fixture::start(&[EDIT]);
  let body =
    json!({"jsonrpc":"2.0","method":"tools/call","id":1,"params":{"name":EDIT,"arguments":edit("gone")}}).to_string();
  let mut stream = TcpStream::connect(("127.0.0.1", f.port)).unwrap();
  write!(stream, "POST /mcp HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {RED}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
  let (ticket, _) = f.prompt();
  drop(stream);
  assert!(!ticket.wait_for_decision());
  assert!(ticket.failure().error_json.unwrap().contains("approval_cancelled"));
  ticket.decide(true);
  assert!(f.effects.lock().unwrap().is_empty());
}

#[test]
fn retiring_one_agent_cancels_only_its_pending_action() {
  let f = Fixture::start(&[EDIT]);
  let ((withdrawn, _), red) = f.submit(RED, edit("withdrawn"), true);
  let ((kept, _), blue) = f.submit(BLUE, edit("kept"), false);
  let mut remaining = bot("blue", BLUE, &[EDIT]);
  remaining.approvals = Some(BotApprovals {
    tool_names: vec![EDIT.into()],
    ..Default::default()
  });
  let mut next = live::policy(config(vec![remaining]));
  next.enabled_capabilities.retain(|cap| cap == "eventkit.reminders.edit");
  f.handle.update_access(next).unwrap();
  assert!(!withdrawn.is_pending());
  assert!(kept.is_pending());
  withdrawn.decide(true);
  kept.decide(true);
  assert_eq!(red.join().unwrap()["code"], "approval_cancelled");
  blue.join().unwrap();
  let effects = f.effects.lock().unwrap();
  assert_eq!(effects.len(), 1);
  assert!(effects[0].contains("kept"));
}

#[test]
fn swapping_one_agents_card_cancels_only_its_pending_action() {
  let asking = |id, key, card| {
    let mut agent = contacts_bot(id, key, Some(&[card]));
    agent.approvals = Some(BotApprovals {
      tool_names: vec![EDIT_CONTACT.into()],
      ..Default::default()
    });
    agent
  };
  let rename = |card: &str, nickname: &str| json!({"contact_identifier":card, "nickname":nickname});
  let scope = |card: &str| Some(vec![card.to_owned()]);
  let mut red = asking("red", RED, "card-old");
  let blue = asking("blue", BLUE, "card-blue");
  let f = Fixture::with_config(contacts_config(vec![red.clone(), blue.clone()]));

  let ((old, old_request), old_result) = f.submit_tool(RED, EDIT_CONTACT, rename("card-old", "withdrawn"), true);
  let ((kept, kept_request), kept_result) = f.submit_tool(BLUE, EDIT_CONTACT, rename("card-blue", "kept"), false);
  assert_eq!(old.bot_id(), "red");
  assert_eq!(old_request.contact_ids, scope("card-old"));
  assert_eq!(kept.bot_id(), "blue");
  assert_eq!(kept_request.contact_ids, scope("card-blue"));

  red.contact_ids = scope("card-new");
  f.handle
    .update_access(live::policy(contacts_config(vec![red, blue])))
    .unwrap();
  assert!(!old.is_live());
  assert!(kept.is_pending());
  old.decide(true);
  assert!(!old.begin_execution());
  assert_eq!(old_result.join().unwrap()["code"], "approval_cancelled");
  assert!(f.effects.lock().unwrap().is_empty());
  kept.decide(true);
  kept_result.join().unwrap();

  let ((next, next_request), next_result) = f.submit_tool(RED, EDIT_CONTACT, rename("card-new", "next"), false);
  assert_eq!(next_request.contact_ids, scope("card-new"));
  next.decide(true);
  next_result.join().unwrap();

  let effects = f.effects.lock().unwrap();
  assert_eq!(*effects, [kept_request.payload_json, next_request.payload_json]);
  assert!(effects[0].contains("card-blue") && effects[0].contains("kept"));
  assert!(effects[1].contains("card-new") && effects[1].contains("next"));
}

#[test]
fn replacement_drop_revocation_and_restart_cannot_inherit_a_pending_decision() {
  let f = Fixture::start(&[EDIT]);
  for mode in ["replace", "drop", "revoke"] {
    let lease = f.handle.open_tunnel("red".into()).unwrap();
    let ((ticket, _), result) = f.submit(&lease.bearer_token(), edit(mode), true);
    match mode {
      "replace" => drop(f.handle.open_tunnel("red".into()).unwrap()),
      "drop" => drop(lease),
      _ => lease.cancel(),
    }
    ticket.decide(true);
    assert_eq!(result.join().unwrap()["code"], "approval_cancelled");
  }
  let ((ticket, _), result) = f.submit(RED, edit("stale"), true);
  f.handle.stop().unwrap();
  f.handle.start().unwrap();
  ticket.decide(true);
  assert_eq!(result.join().unwrap()["code"], "approval_cancelled");
  let ((next, _), result) = f.submit(RED, edit("next"), true);
  assert!(next.is_pending());
  next.decide(false);
  result.join().unwrap();
  assert!(f.effects.lock().unwrap().is_empty());
}
