//! `mail_get_message` with `format: headers` against the fake server: fetched on demand before the body is
//! cached, never marking the message read, with the authentication summary and mismatch facts.

use abridge_mail_store::{BodyState, MailboxRole};
use serde_json::{Value, json};

use super::fixture::{Harness, JORDAN, tuning};
use crate::config::{ProviderRequest, ProviderResponse};
use crate::mail::fake::FakeServer;
use crate::mail::runtime::MailRuntime;
use crate::providers::ProviderBridge;

struct NoProvider;

impl ProviderBridge for NoProvider {
  fn call_provider(&self, _request: ProviderRequest) -> ProviderResponse {
    ProviderResponse {
      ok: false,
      payload_json: "{}".into(),
      error_json: None,
    }
  }
}

fn phish() -> String {
  format!(
    "Received: from evil.example.org (evil.example.org [198.51.100.7])\n by mx.example.com with ESMTPS; Wed, 25 Nov 2026 08:00:00 +0000\nAuthentication-Results: mx.example.com;\n spf=softfail smtp.mailfrom=evil.example.org;\n dkim=none;\n dmarc=fail header.from=bank.example.com\nReturn-Path: <x@evil.example.org>\nMessage-ID: <phish@evil.example.org>\nDate: 25 Nov 2026 08:00:00 +0000\nFrom: Bank Support <support@bank.example.com>\nReply-To: help@desk.example.net\nTo: {JORDAN}\nSubject: =?UTF-8?Q?Verify_your_account?=\nMIME-Version: 1.0\nContent-Type: text/plain; charset=utf-8\n\nClick here.\n"
  )
}

#[test]
fn headers_are_fetched_on_demand_without_marking_read() {
  let server = FakeServer::new(true);
  server.add("INBOX", &phish(), &[]);
  let h = Harness::new(server, tuning());
  let mut session = h.session();
  h.full_pass_metadata_only(&mut session);
  let mail = MailRuntime::without_sync(vec![h.account.clone()]);
  let row = h.row(MailboxRole::Inbox, 1).unwrap();
  let call = |arguments: Value| {
    crate::mail::tools::call(&mail, "get_message", &arguments, &NoProvider, false, None).map(|output| output.payload)
  };
  let answer = call(json!({ "message_identifier": format!("acct0001.m{row}"), "format": "headers" })).unwrap();

  assert_eq!(answer["message_identifier"], format!("acct0001.m{row}"));
  assert!(answer.get("snippet").is_none() && answer.get("headers_truncated").is_none());
  let text = answer["headers"].as_str().unwrap();
  assert!(text.contains("Subject: Verify your account\n"), "{text}");
  assert!(text.contains("Authentication-Results: mx.example.com; spf=softfail"));
  assert_eq!(answer["authentication"]["authserv_domain"], "example.com");
  assert_eq!(answer["authentication"]["authserv_ids"], json!(["mx.example.com"]));
  assert_eq!(answer["authentication"]["spf"]["result"], "softfail");
  assert_eq!(answer["authentication"]["dkim"]["result"], "none");
  assert_eq!(
    answer["authentication"]["dmarc"]["detail"],
    "header.from=bank.example.com"
  );
  assert_eq!(answer["return_path"], "x@evil.example.org");
  assert_eq!(answer["reply_to"], "help@desk.example.net");
  assert_eq!(answer["message_id"], "phish@evil.example.org");
  assert_eq!(answer["received"][0]["from"], "evil.example.org");
  assert_eq!(answer["received"][0]["date"], "2026-11-25T08:00:00Z");
  let facts: Vec<&str> = answer["mismatches"]
    .as_array()
    .unwrap()
    .iter()
    .map(|fact| fact.as_str().unwrap())
    .collect();
  assert!(facts.iter().any(|fact| fact.contains("Return-Path")), "{facts:?}");
  assert!(facts.iter().any(|fact| fact.contains("Reply-To")));
  assert!(facts.iter().any(|fact| fact.contains("SPF is softfail")));
  assert!(facts.iter().any(|fact| fact.contains("DMARC is fail")));

  assert!(
    !h.server.flags_of("INBOX", 1).unwrap().contains(&"\\Seen".to_owned()),
    "reading headers never sets \\Seen"
  );
  let detail = h.read(|s| s.message(row)).unwrap();
  assert_eq!(
    detail.body_state,
    BodyState::Missing,
    "the body is not fetched for headers"
  );

  let refused =
    call(json!({ "message_identifier": format!("acct0001.m{row}"), "format": "headers", "remote_images": true }))
      .unwrap_err();
  assert_eq!(refused.code, "invalid_arguments");
}

#[test]
fn headers_over_the_cap_are_cut_and_flagged() {
  let filler: String = (0..5_000)
    .map(|n| format!("X-Filler-{n}: {}\n", "y".repeat(60)))
    .collect();
  let raw = format!(
    "Message-ID: <big@example.com>\nDate: 25 Nov 2026 08:00:00 +0000\nFrom: {JORDAN}\nTo: {JORDAN}\nSubject: Big\n{filler}\nBody.\n"
  );
  let mut session_tuning = tuning();
  session_tuning.full_body_max = 64;
  let server = FakeServer::new(true);
  server.add("INBOX", &raw, &[]);
  let h = Harness::new(server, session_tuning);
  let mut session = h.session();
  h.full_pass_metadata_only(&mut session);
  let row = h.row(MailboxRole::Inbox, 1).unwrap();
  let (bytes, truncated) = h.account.fetch_header(row, 1_024).unwrap();
  assert!(truncated);
  assert_eq!(bytes.len(), 1_024);
}
