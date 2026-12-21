//! Compose round trips, replies, forwards, drafts, and rejection of bad input.

use abridge_mail_content::{
  Address, AddressError, BodySource, ComposeError, ForwardContext, Limits, Outgoing, OutgoingAttachment, Purpose,
  ReplyContext, compose, parse, prepare_draft_for_sending,
};

const DATE: i64 = 1_795_705_200;

fn jordan() -> Address {
  Address::new(Some("Jordan Park"), "jpark@example.com")
}

fn riley() -> Address {
  Address::new(Some("Riley Brooks"), "rbrooks@example.com")
}

fn outgoing(body: &str) -> Outgoing {
  Outgoing {
    from: jordan(),
    to: vec![riley()],
    cc: vec![Address::new(None, "team@example.com")],
    bcc: vec![Address::new(None, "audit@example.com")],
    subject: "Quarterly plan: ação".to_string(),
    body_markdown: body.to_string(),
    date: DATE,
    message_id_domain: "example.com".to_string(),
    ..Outgoing::default()
  }
}

#[test]
fn round_trips_new_message_with_attachment() {
  let mut message = outgoing(
    "Hi Riley,\n\nHere is the **plan**:\n\n- Budget\n- Hiring\n\nSee [the doc](https://docs.example.com/plan).",
  );
  let pdf: Vec<u8> = (0..=255u8).cycle().take(5000).collect();
  message.attachments.push(OutgoingAttachment {
    filename: "plan.pdf".to_string(),
    mime_type: "application/pdf".to_string(),
    bytes: pdf.clone(),
  });
  let composed = compose(&message, &Limits::default()).unwrap();
  assert_eq!(
    composed.recipients,
    vec!["rbrooks@example.com", "team@example.com", "audit@example.com"]
  );
  assert!(composed.message_id.ends_with("@example.com"));
  let text = String::from_utf8_lossy(&composed.bytes);
  assert!(
    !text.to_ascii_lowercase().contains("\nbcc:"),
    "Bcc header must not be sent"
  );
  assert!(text.contains("multipart/mixed") && text.contains("multipart/alternative"));

  let parsed = parse(&composed.bytes, &Limits::default()).unwrap();
  assert_eq!(parsed.headers.subject.as_deref(), Some("Quarterly plan: ação"));
  assert_eq!(parsed.headers.from, vec![jordan()]);
  assert_eq!(parsed.headers.to, vec![riley()]);
  assert_eq!(parsed.headers.cc, vec![Address::new(None, "team@example.com")]);
  assert!(parsed.headers.bcc.is_empty());
  assert_eq!(parsed.headers.message_id.as_deref(), Some(composed.message_id.as_str()));
  assert_eq!(parsed.headers.date, Some(DATE));
  assert_eq!(parsed.body.source, BodySource::Html);
  assert_eq!(
    parsed.body.markdown,
    "Hi Riley,\n\nHere is the **plan**:\n\n- Budget\n- Hiring\n\nSee [the doc](https://docs.example.com/plan)."
  );
  assert_eq!(parsed.attachments.len(), 1);
  assert_eq!(parsed.attachments[0].filename, "plan.pdf");
  assert_eq!(parsed.attachments[0].mime_type, "application/pdf");
  assert_eq!(parsed.attachments[0].bytes, pdf);
  let plain = parsed.plain_source.as_deref().unwrap().replace("\r\n", "\n");
  assert_eq!(plain.trim_end(), message.body_markdown);
}

#[test]
fn html_part_uses_div_paragraphs() {
  let composed = compose(&outgoing("First line\n\nSecond line"), &Limits::default()).unwrap();
  let parsed = parse(&composed.bytes, &Limits::default()).unwrap();
  let html = parsed.html_source.unwrap();
  assert!(
    html.contains("<div>First line</div><div><br></div><div>Second line</div>"),
    "{html}"
  );
  assert!(!html.contains("<p>"));
}

#[test]
fn reply_threads_and_quotes_once() {
  let original_raw = std::fs::read(format!("{}/tests/fixtures/gmail_reply.eml", env!("CARGO_MANIFEST_DIR"))).unwrap();
  let original = parse(&original_raw, &Limits::default()).unwrap();
  let mut message = outgoing("Booked. See you there.");
  message.from = riley();
  message.to = vec![jordan()];
  message.cc.clear();
  message.bcc.clear();
  message.subject = original.headers.subject.clone().unwrap();
  message.reply = Some(ReplyContext::from_message(&original));
  let composed = compose(&message, &Limits::default()).unwrap();
  assert_eq!(composed.subject, "Re: Offsite agenda");

  let parsed = parse(&composed.bytes, &Limits::default()).unwrap();
  assert_eq!(parsed.headers.subject.as_deref(), Some("Re: Offsite agenda"));
  assert_eq!(parsed.headers.in_reply_to, vec!["CAJordan777@mail.example.com"]);
  assert_eq!(
    parsed.headers.references,
    vec![
      "CAJordan444@mail.example.com",
      "CARiley555@mail.example.com",
      "CAJordan777@mail.example.com"
    ]
  );
  assert_eq!(parsed.body.markdown, "Booked. See you there.");
  let quoted = parsed.body.quoted_markdown.unwrap();
  assert!(
    quoted.starts_with(
      "On 2026-11-20 18:05 UTC, Jordan Park <jpark@example.com> wrote:\n> Works for me. I'll book the room."
    ),
    "{quoted}"
  );
  let html = parsed.html_source.unwrap();
  assert!(html.contains("<blockquote type=\"cite\""));
  let plain = parsed.plain_source.unwrap().replace("\r\n", "\n");
  assert!(plain.contains("\n> Works for me. I'll book the room.\n"), "{plain}");
}

#[test]
fn forward_adds_prefix_header_block_and_attachments() {
  let original_raw = std::fs::read(format!("{}/tests/fixtures/inline_cid.eml", env!("CARGO_MANIFEST_DIR"))).unwrap();
  let original = parse(&original_raw, &Limits::default()).unwrap();
  let mut forward = ForwardContext::from_message(&original, true);
  assert!(
    forward.attachments.is_empty(),
    "inline images are not forwarded as attachments"
  );
  forward.attachments.push(OutgoingAttachment {
    filename: "notes.txt".to_string(),
    mime_type: "text/plain".to_string(),
    bytes: b"desk notes".to_vec(),
  });
  let mut message = outgoing("FYI");
  message.subject = original.headers.subject.clone().unwrap();
  message.forward = Some(forward);
  let composed = compose(&message, &Limits::default()).unwrap();
  assert_eq!(composed.subject, "Fwd: New office layout");
  let parsed = parse(&composed.bytes, &Limits::default()).unwrap();
  assert!(
    parsed.body.quoted_markdown.is_none(),
    "forwarded content stays in the body"
  );
  assert!(
    parsed.body.markdown.starts_with(
      "FYI\n\n---------- Forwarded message ---------\nFrom: Riley Brooks <rbrooks@example.com>\nDate: 2026-11-25 09:00 UTC\n\
       Subject: New office layout\nTo: Jordan Park <jpark@example.com>\n\nHere is the new layout:"
    ),
    "{}",
    parsed.body.markdown
  );
  assert_eq!(parsed.attachments.len(), 1);
  assert_eq!(parsed.attachments[0].filename, "notes.txt");
  assert_eq!(parsed.attachments[0].bytes, b"desk notes");
}

#[test]
fn draft_keeps_bcc_and_sending_strips_it() {
  let mut message = outgoing("Draft body");
  message.purpose = Purpose::Draft;
  let draft = compose(&message, &Limits::default()).unwrap();
  let draft_text = String::from_utf8_lossy(&draft.bytes).to_string();
  assert!(
    draft_text.contains("Bcc: <audit@example.com>") || draft_text.contains("Bcc: audit@example.com"),
    "{draft_text}"
  );

  let sendable = prepare_draft_for_sending(&draft.bytes, &Limits::default()).unwrap();
  assert_eq!(
    sendable.recipients,
    vec!["rbrooks@example.com", "team@example.com", "audit@example.com"]
  );
  assert_eq!(sendable.headers.from, [jordan()]);
  let sent_text = String::from_utf8_lossy(&sendable.bytes);
  assert!(!sent_text.contains("audit@example.com"));
  assert_eq!(
    sendable.bytes.len() + draft_text.lines().find(|l| l.starts_with("Bcc:")).unwrap().len() + 2,
    draft.bytes.len()
  );

  let mut empty = outgoing("No recipients yet");
  empty.purpose = Purpose::Draft;
  empty.to.clear();
  empty.cc.clear();
  empty.bcc.clear();
  let empty_draft = compose(&empty, &Limits::default()).unwrap();
  assert_eq!(
    prepare_draft_for_sending(&empty_draft.bytes, &Limits::default())
      .unwrap_err()
      .code(),
    "no_recipients"
  );
}

#[test]
fn rejects_header_injection() {
  let limits = Limits::default();
  let mut subject = outgoing("x");
  subject.subject = "Hello\r\nBcc: victim@example.com".to_string();
  assert_eq!(
    compose(&subject, &limits),
    Err(ComposeError::HeaderInjection { field: "subject" })
  );

  let mut name = outgoing("x");
  name.to = vec![Address::new(
    Some("Riley\nBcc: victim@example.com"),
    "rbrooks@example.com",
  )];
  assert_eq!(
    compose(&name, &limits),
    Err(ComposeError::HeaderInjection { field: "to" })
  );

  let mut address = outgoing("x");
  address.cc = vec![Address::new(None, "team@example.com\r\nX-Evil: 1")];
  assert_eq!(compose(&address, &limits).unwrap_err().code(), "header_injection");

  let mut filename = outgoing("x");
  filename.attachments.push(OutgoingAttachment {
    filename: "a.pdf\r\nContent-Type: text/html".to_string(),
    mime_type: "application/pdf".to_string(),
    bytes: vec![1],
  });
  assert_eq!(
    compose(&filename, &limits),
    Err(ComposeError::HeaderInjection {
      field: "attachment filename"
    })
  );

  let mut mime = outgoing("x");
  mime.attachments.push(OutgoingAttachment {
    filename: "a.pdf".to_string(),
    mime_type: "application/pdf\r\nX-Evil: 1".to_string(),
    bytes: vec![1],
  });
  assert_eq!(compose(&mime, &limits).unwrap_err().code(), "invalid_attachment_type");

  let mut reply = outgoing("x");
  reply.reply = Some(ReplyContext {
    message_id: Some("abc@example.com>\r\nBcc: victim@example.com".to_string()),
    ..ReplyContext::default()
  });
  assert_eq!(
    compose(&reply, &limits),
    Err(ComposeError::HeaderInjection { field: "references" })
  );

  let mut domain = outgoing("x");
  domain.message_id_domain = "example.com>\r\nX: y".to_string();
  assert_eq!(compose(&domain, &limits), Err(ComposeError::InvalidMessageIdDomain));
}

#[test]
fn rejects_bad_addresses_and_recipient_counts() {
  let limits = Limits::default();
  let mut bad = outgoing("x");
  bad.to = vec![Address::new(None, "not-an-address")];
  assert_eq!(
    compose(&bad, &limits),
    Err(ComposeError::InvalidAddress {
      field: "to",
      value: "not-an-address".to_string(),
      reason: AddressError::MissingAt,
    })
  );
  let mut bad_from = outgoing("x");
  bad_from.from = Address::new(None, "jpark@localhost");
  assert_eq!(compose(&bad_from, &limits).unwrap_err().code(), "invalid_address");

  let mut none = outgoing("x");
  none.to.clear();
  none.cc.clear();
  none.bcc.clear();
  assert_eq!(compose(&none, &limits), Err(ComposeError::NoRecipients));

  let mut many = outgoing("x");
  many.to = (0..501)
    .map(|n| Address::new(None, &format!("person{n}@example.com")))
    .collect();
  assert_eq!(compose(&many, &limits).unwrap_err().code(), "too_many_recipients");

  let mut large = outgoing("x");
  large.attachments.push(OutgoingAttachment {
    filename: "big.bin".to_string(),
    mime_type: String::new(),
    bytes: vec![0; 2048],
  });
  let small = Limits {
    max_outgoing_bytes: 1024,
    ..Limits::default()
  };
  assert_eq!(compose(&large, &small).unwrap_err().code(), "message_too_large");

  assert_eq!(
    Address::parse("Riley Brooks <rbrooks@example>"),
    Err(AddressError::InvalidDomain)
  );
}

#[test]
fn raw_html_in_markdown_is_not_sent_as_markup() {
  let composed = compose(
    &outgoing("<img src=x onerror=alert(1)> and [x](javascript:alert(1))"),
    &Limits::default(),
  )
  .unwrap();
  let parsed = parse(&composed.bytes, &Limits::default()).unwrap();
  let html = parsed.html_source.unwrap();
  assert!(!html.contains("<img"));
  assert!(!html.contains("javascript:"));
  assert!(html.contains("&lt;img src=x onerror=alert(1)&gt;"));
}
