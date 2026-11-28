//! Hostile sizes and shapes stay bounded.

use abridge_mail_content::{ContentError, Limits, Warning, decode_part, parse, parse_headers};

fn html_message(body: &str) -> Vec<u8> {
  format!(
    "From: Jordan Park <jpark@example.com>\r\nTo: rbrooks@example.com\r\nSubject: Big\r\nMIME-Version: 1.0\r\n\
     Content-Type: text/html; charset=utf-8\r\n\r\n{body}"
  )
  .into_bytes()
}

#[test]
fn rejects_oversized_message() {
  let limits = Limits {
    max_message_bytes: 100,
    ..Limits::default()
  };
  let error = parse(&[b'a'; 101], &limits).unwrap_err();
  assert_eq!(error, ContentError::MessageTooLarge { size: 101, max: 100 });
  assert_eq!(error.code(), "message_too_large");
  assert_eq!(
    decode_part(&[0; 101], None, None, "text/plain", &limits)
      .unwrap_err()
      .code(),
    "message_too_large"
  );
}

#[test]
fn rejects_non_message() {
  assert_eq!(parse(b"", &Limits::default()).unwrap_err(), ContentError::NotAMessage);
}

#[test]
fn cuts_html_and_markdown() {
  let body: String = (0..2000).map(|n| format!("<p>paragraph {n} has words</p>")).collect();
  let limits = Limits {
    max_html_bytes: 10_000,
    max_markdown_bytes: 1_000,
    ..Limits::default()
  };
  let parsed = parse(&html_message(&body), &limits).unwrap();
  assert!(parsed.body.markdown.len() <= 1_000);
  assert!(parsed.warnings.contains(&Warning::HtmlTruncated));
  assert!(parsed.warnings.contains(&Warning::MarkdownTruncated));
}

#[test]
fn bounds_part_count_and_depth() {
  let mut raw = String::from(
    "From: jpark@example.com\r\nSubject: Parts\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b\"\r\n\r\n",
  );
  for index in 0..50 {
    raw.push_str(&format!(
      "--b\r\nContent-Type: application/octet-stream; name=\"f{index}.bin\"\r\n\r\nx\r\n"
    ));
  }
  raw.push_str("--b--\r\n");
  let limits = Limits {
    max_parts: 10,
    ..Limits::default()
  };
  let parsed = parse(raw.as_bytes(), &limits).unwrap();
  assert!(parsed.attachments.len() < 10);
  assert!(parsed.warnings.contains(&Warning::PartLimit));

  let mut nested = String::from("From: jpark@example.com\r\nSubject: Deep\r\nMIME-Version: 1.0\r\n");
  for depth in 0..40 {
    nested.push_str(&format!(
      "Content-Type: multipart/mixed; boundary=\"d{depth}\"\r\n\r\n--d{depth}\r\n"
    ));
  }
  nested.push_str("Content-Type: text/plain\r\n\r\ndeep text\r\n");
  let parsed = parse(nested.as_bytes(), &Limits::default()).unwrap();
  assert!(parsed.warnings.contains(&Warning::MimeDepthLimit));
}

#[test]
fn deep_html_is_flattened() {
  let body = format!("{}deep{}", "<div><span>".repeat(3000), "</span></div>".repeat(3000));
  let parsed = parse(&html_message(&body), &Limits::default()).unwrap();
  assert_eq!(parsed.body.markdown, "deep");
  assert!(parsed.warnings.contains(&Warning::HtmlDepthLimit));
}

#[test]
fn parses_header_section_alone() {
  let (headers, warnings) = parse_headers(
    b"From: Jordan Park <jpark@example.com>\r\nTo: Riley Brooks <rbrooks@example.com>\r\nSubject: =?UTF-8?Q?A=C3=A7=C3=A3o?=\r\n\
      Message-ID: <h-1@example.com>\r\nReferences: <a@example.com>\r\n <b@example.com>\r\nIn-Reply-To: <b@example.com>\r\n\r\n",
    &Limits::default(),
  )
  .unwrap();
  assert!(warnings.is_empty());
  assert_eq!(headers.subject.as_deref(), Some("Ação"));
  assert_eq!(headers.message_id.as_deref(), Some("h-1@example.com"));
  assert_eq!(headers.references, vec!["a@example.com", "b@example.com"]);
  assert_eq!(headers.to[0].name.as_deref(), Some("Riley Brooks"));
}

#[test]
fn strips_invisible_characters_from_headers() {
  let (headers, _) = parse_headers(
    "From: Jordan\u{200b}Park <jpark@example.com>\r\nSubject: Pay\u{202e}now\u{feff}\r\n\r\n".as_bytes(),
    &Limits::default(),
  )
  .unwrap();
  assert_eq!(headers.subject.as_deref(), Some("Paynow"));
  assert_eq!(headers.from[0].name.as_deref(), Some("JordanPark"));
}
