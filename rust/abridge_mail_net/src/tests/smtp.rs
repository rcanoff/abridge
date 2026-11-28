use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use super::fake::{Step, expect, expect_prefix, send, serve};
use crate::smtp::{send_over, verify_over};
use crate::transport::Passthrough;
use crate::{Credentials, MailNetError, SmtpEndpoint, SmtpSecurity, Timeouts};

const PASSWORD: &str = "smtp-pass-Zr41";
const MESSAGE: &str = "From: Jordan Park <jpark@example.com>\r\nTo: Riley Brooks <rbrooks@example.com>\r\nSubject: Hi\r\n\r\nHello Riley\r\n.dot line\r\n";

fn credentials() -> Credentials {
  Credentials::new("jpark@example.com", PASSWORD.to_owned())
}

fn timeouts() -> Timeouts {
  Timeouts {
    connect: Duration::from_secs(5),
    command: Duration::from_secs(5),
    transfer: Duration::from_secs(5),
    ..Timeouts::default()
  }
}

fn starttls() -> SmtpEndpoint {
  SmtpEndpoint::new("smtp.example.com", 587, SmtpSecurity::StartTls)
}

fn starttls_and_auth(extensions: &str) -> Vec<Step> {
  vec![
    send("220 smtp.example.com ESMTP\n"),
    expect("EHLO [127.0.0.1]"),
    send("250-smtp.example.com\n250-PIPELINING\n250 STARTTLS\n"),
    expect("STARTTLS"),
    send("220 2.0.0 Ready to start TLS\n"),
    expect("EHLO [127.0.0.1]"),
    send(&format!("250-smtp.example.com\n{extensions}250 AUTH PLAIN LOGIN\n")),
    expect_prefix("AUTH PLAIN "),
    send("235 2.7.0 Authentication successful\n"),
  ]
}

fn recipients(list: &[&str]) -> Vec<String> {
  list.iter().map(|r| (*r).to_owned()).collect()
}

#[tokio::test]
async fn sends_over_required_starttls() {
  let mut steps = starttls_and_auth("250-SIZE 1000000\n250-8BITMIME\n");
  steps.extend([
    expect(&format!("MAIL FROM:<jpark@example.com> SIZE={}", MESSAGE.len())),
    send("250 2.1.0 Ok\n"),
    expect("RCPT TO:<rbrooks@example.com>"),
    send("250 2.1.5 Ok\n"),
    expect("DATA"),
    send("354 End data with <CR><LF>.<CR><LF>\n"),
    expect("From: Jordan Park <jpark@example.com>"),
    expect("To: Riley Brooks <rbrooks@example.com>"),
    expect("Subject: Hi"),
    expect(""),
    expect("Hello Riley"),
    expect("..dot line"),
    expect(""),
    expect("."),
    send("250 2.0.0 Ok: queued as 4F2A1\n"),
    expect("QUIT"),
    send("221 2.0.0 Bye\n"),
  ]);
  let (stream, server) = serve(steps);
  let receipt = send_over(
    stream,
    &Passthrough,
    &starttls(),
    &credentials(),
    timeouts(),
    "jpark@example.com",
    &recipients(&["rbrooks@example.com"]),
    MESSAGE.as_bytes(),
  )
  .await
  .unwrap();
  assert_eq!(receipt.accepted, vec!["rbrooks@example.com".to_owned()]);
  assert_eq!(receipt.response, "250 2.0.0 Ok: queued as 4F2A1");
  let transcript = server.await.unwrap().unwrap();
  let auth = transcript.lines().find(|l| l.starts_with("AUTH PLAIN ")).unwrap();
  let decoded = STANDARD.decode(auth.trim_start_matches("AUTH PLAIN ")).unwrap();
  assert_eq!(decoded, format!("\0jpark@example.com\0{PASSWORD}").into_bytes());
}

#[tokio::test]
async fn refuses_server_without_starttls() {
  let steps = vec![
    send("220 smtp.example.com ESMTP\n"),
    expect("EHLO [127.0.0.1]"),
    send("250-smtp.example.com\n250 AUTH PLAIN LOGIN\n"),
    Step::Hold,
  ];
  let (stream, server) = serve(steps);
  let err = verify_over(stream, &Passthrough, &starttls(), &credentials(), timeouts())
    .await
    .unwrap_err();
  assert_eq!(err, MailNetError::StartTlsUnavailable);
  let transcript = server.await.unwrap().unwrap();
  assert!(!transcript.contains("AUTH"));
}

#[tokio::test]
async fn verifies_implicit_tls_with_auth_login() {
  let steps = vec![
    send("220 smtp.example.com ESMTP\n"),
    expect("EHLO [127.0.0.1]"),
    send("250-smtp.example.com\n250-SIZE 20971520\n250 AUTH LOGIN\n"),
    expect("AUTH LOGIN"),
    send("334 VXNlcm5hbWU6\n"),
    expect(&STANDARD.encode("jpark@example.com")),
    send("334 UGFzc3dvcmQ6\n"),
    expect(&STANDARD.encode(PASSWORD)),
    send("235 2.7.0 Accepted\n"),
    expect("QUIT"),
    send("221 Bye\n"),
  ];
  let (stream, server) = serve(steps);
  let endpoint = SmtpEndpoint::new("smtp.example.com", 465, SmtpSecurity::ImplicitTls);
  let info = verify_over(stream, &Passthrough, &endpoint, &credentials(), timeouts())
    .await
    .unwrap();
  assert_eq!(info.max_message_size, Some(20_971_520));
  server.await.unwrap().unwrap();
}

#[tokio::test]
async fn auth_failure_hides_the_password() {
  let mut steps = starttls_and_auth("");
  steps.pop();
  steps.extend([send(&format!("535 5.7.8 Bad credentials {PASSWORD}\n")), Step::Hold]);
  let (stream, server) = serve(steps);
  let err = verify_over(stream, &Passthrough, &starttls(), &credentials(), timeouts())
    .await
    .unwrap_err();
  assert_eq!(err, MailNetError::AuthFailed);
  assert!(!err.to_string().contains(PASSWORD));
  assert!(!format!("{err:?}").contains(PASSWORD));
  drop(server);
}

#[tokio::test]
async fn refused_recipient_aborts_before_data() {
  let mut steps = starttls_and_auth("");
  steps.extend([
    expect("MAIL FROM:<jpark@example.com>"),
    send("250 Ok\n"),
    expect("RCPT TO:<rbrooks@example.com>"),
    send("250 Ok\n"),
    expect("RCPT TO:<nobody@example.com>"),
    send("550 5.1.1 User unknown\n"),
    expect("RSET"),
    send("250 Ok\n"),
    expect("QUIT"),
    send("221 Bye\n"),
  ]);
  let (stream, server) = serve(steps);
  let err = send_over(
    stream,
    &Passthrough,
    &starttls(),
    &credentials(),
    timeouts(),
    "jpark@example.com",
    &recipients(&["rbrooks@example.com", "nobody@example.com"]),
    MESSAGE.as_bytes(),
  )
  .await
  .unwrap_err();
  assert_eq!(
    err,
    MailNetError::RecipientRejected {
      recipients: vec!["nobody@example.com".to_owned()],
      reason: "550 5.1.1 User unknown".to_owned()
    }
  );
  assert!(err.to_string().contains("nothing was sent"));
  let transcript = server.await.unwrap().unwrap();
  assert!(!transcript.contains("DATA"));
}

#[tokio::test]
async fn refuses_message_over_size_limit() {
  let mut steps = starttls_and_auth("250-SIZE 10\n");
  steps.extend([expect("QUIT"), send("221 Bye\n")]);
  let (stream, server) = serve(steps);
  let err = send_over(
    stream,
    &Passthrough,
    &starttls(),
    &credentials(),
    timeouts(),
    "jpark@example.com",
    &recipients(&["rbrooks@example.com"]),
    MESSAGE.as_bytes(),
  )
  .await
  .unwrap_err();
  assert_eq!(
    err,
    MailNetError::MessageTooLarge {
      what: "message".to_owned(),
      limit: Some(10)
    }
  );
  let transcript = server.await.unwrap().unwrap();
  assert!(!transcript.contains("MAIL FROM"));
}

#[tokio::test]
async fn rejects_header_injection_in_envelope() {
  let (stream, server) = serve(vec![Step::Hold]);
  let err = send_over(
    stream,
    &Passthrough,
    &starttls(),
    &credentials(),
    timeouts(),
    "jpark@example.com>\r\nRCPT TO:<evil@example.com",
    &recipients(&["rbrooks@example.com"]),
    MESSAGE.as_bytes(),
  )
  .await
  .unwrap_err();
  assert_eq!(err.code(), "invalid_input");
  drop(server);
}

#[tokio::test(start_paused = true)]
async fn unconfirmed_data_is_reported_as_such() {
  let mut steps = starttls_and_auth("");
  steps.extend([
    expect("MAIL FROM:<jpark@example.com>"),
    send("250 Ok\n"),
    expect("RCPT TO:<rbrooks@example.com>"),
    send("250 Ok\n"),
    expect("DATA"),
    send("354 go ahead\n"),
    Step::Hold,
  ]);
  let (stream, _server) = serve(steps);
  let err = send_over(
    stream,
    &Passthrough,
    &starttls(),
    &credentials(),
    timeouts(),
    "jpark@example.com",
    &recipients(&["rbrooks@example.com"]),
    MESSAGE.as_bytes(),
  )
  .await
  .unwrap_err();
  assert_eq!(err.code(), "send_unconfirmed");
}

#[tokio::test(start_paused = true)]
async fn connect_phase_times_out() {
  let (stream, _server) = serve(vec![Step::Hold]);
  let err = verify_over(stream, &Passthrough, &starttls(), &credentials(), timeouts())
    .await
    .unwrap_err();
  assert_eq!(err.code(), "connect_timeout");
}
