//! Hand-written corpus of real-world-shaped emails with the exact Markdown each must produce.

use abridge_mail_content::{BodySource, Limits, ParsedMessage, parse};

fn fixture(name: &str) -> ParsedMessage {
  let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
  let raw = std::fs::read(&path).unwrap_or_else(|error| panic!("reading {path}: {error}"));
  parse(&raw, &Limits::default()).unwrap()
}

#[track_caller]
fn assert_body(
  message: &ParsedMessage,
  source: BodySource,
  markdown: &str,
  quoted: Option<&str>,
  signature: Option<&str>,
) {
  assert_eq!(message.body.markdown, markdown);
  assert_eq!(message.body.quoted_markdown.as_deref(), quoted);
  assert_eq!(message.body.signature.as_deref(), signature);
  assert_eq!(message.body.source, source);
  assert!(
    message.warnings.is_empty(),
    "unexpected warnings: {:?}",
    message.warnings
  );
}

#[test]
fn outlook_nested_tables_reply() {
  let message = fixture("outlook_reply.eml");
  assert_body(
    &message,
    BodySource::Html,
    "Hi Jordan,\n\nThanks for the numbers. Two changes before Friday:\n\n1. Move the Acme renewal to January\n\
     2. Drop the second license tier\n\n**Riley Brooks**\nOperations Lead",
    Some(
      "**From:** Jordan Park <jpark@example.com>\n**Sent:** Monday, November 23, 2026 4:02 PM\n\
       **To:** Riley Brooks <rbrooks@example.com>\n**Subject:** Q4 vendor review\n\nRiley, attached are the Q4 numbers.",
    ),
    None,
  );
  assert_eq!(message.headers.message_id.as_deref(), Some("DM6PR01MB0001@example.com"));
  assert_eq!(message.headers.in_reply_to, vec!["CAJordan001@mail.example.com"]);
  assert_eq!(
    message.headers.references,
    vec!["CAJordan000@mail.example.com", "CAJordan001@mail.example.com"]
  );
  assert_eq!(message.headers.date_utc().as_deref(), Some("2026-11-24T14:15:00Z"));
}

#[test]
fn newsletter_layout_tables() {
  let message = fixture("newsletter.eml");
  assert_body(
    &message,
    BodySource::Html,
    "[Acme Outdoors](https://click.acme-outdoors.example/ls/click?upn=aGVsbG8tdHJhY2tpbmctaWQtMTIzNDU2Nzg5MA&src=logo) \
     [View online](https://acme-outdoors.example/v/8731)\n\n# Winter gear is here\n\n\
     Hi Jordan, our **new** insulated jackets just landed. Free shipping over $50.\n\n\
     [Shop jackets](https://click.acme-outdoors.example/ls/click?upn=c2hvcC1ub3ctYnV0dG9u&utm_source=email&utm_medium=newsletter)\n\n\
     **Ridge Parka**\n$189\n\n[Trail Vest](https://acme-outdoors.example/p/trail-vest)\n\n$79\n\n\
     You are receiving this because you signed up at acme-outdoors.example.\n\
     [Unsubscribe](https://acme-outdoors.example/u/8731?t=abc) | [Preferences](https://acme-outdoors.example/prefs)",
    None,
    None,
  );
  assert!(!message.body.markdown.contains("Up to 40%"), "hidden preheader leaked");
  assert_eq!(message.headers.list.id.as_deref(), Some("news.acme-outdoors.example"));
  assert_eq!(
    message.headers.list.unsubscribe,
    vec![
      "mailto:unsub@acme-outdoors.example?subject=unsubscribe",
      "https://acme-outdoors.example/u/8731?t=abc"
    ]
  );
  assert_eq!(
    message.headers.list.unsubscribe_post.as_deref(),
    Some("List-Unsubscribe=One-Click")
  );
  assert!(
    message
      .snippet
      .starts_with("Acme Outdoors View online Winter gear is here Hi Jordan")
  );
}

#[test]
fn receipt_keeps_data_table() {
  let message = fixture("receipt.eml");
  assert_body(
    &message,
    BodySource::Html,
    "Thanks for your order, Jordan!\n\nOrder **#10482** · placed Nov 26, 2026\n\n| Item | Qty | Price |\n\
     | --- | --- | --- |\n| Cold brew concentrate \\| 1L | 2 | $24.00 |\n| Oat milk | 1 | $4.50 |\n\
     | **Total** |  | **$28.50** |\n\nQuestions? help@northwind.example",
    None,
    None,
  );
}

#[test]
fn gmail_reply_chain_plain_part() {
  let message = fixture("gmail_reply.eml");
  assert_body(
    &message,
    BodySource::Plain,
    "Works for me. I'll book the room.",
    Some(
      "On Thu, Nov 19, 2026 at 3:12 PM Riley Brooks <rbrooks@example.com> wrote:\n> Can we start at 10 instead of 9?\n>\n\
       > On Wed, Nov 18, 2026 at 9:00 AM Jordan Park <jpark@example.com> wrote:\n>\n>> Draft agenda attached.",
    ),
    Some("Jordan Park\nProduct, Example Co."),
  );
  assert_eq!(message.headers.cc[0].address, "team@example.com");
}

#[test]
fn gmail_reply_chain_html() {
  let message = fixture("gmail_reply_html.eml");
  assert_body(
    &message,
    BodySource::Html,
    "Works for me. I'll book [room 42](https://rooms.example.com/b/42).",
    Some(
      "On Thu, Nov 19, 2026 at 3:12 PM Riley Brooks <rbrooks@example.com> wrote:\n\n> Can we start at 10 instead of 9?\n>\n\
       > On Wed, Nov 18, 2026 at 9:00 AM Jordan Park <jpark@example.com> wrote:\n>\n> > Draft agenda attached.",
    ),
    Some("Jordan Park\nProduct, Example Co."),
  );
}

#[test]
fn apple_mail_reply() {
  let quoted = "> On Nov 23, 2026, at 11:02, Jordan Park <jpark@example.com> wrote:\n>\n> Lunch Thursday?";
  let plain = fixture("apple_reply.eml");
  assert_body(
    &plain,
    BodySource::Plain,
    "Thursday works. Noon at the usual place?\n\nRiley",
    Some(quoted),
    None,
  );
  let html = fixture("apple_reply_html.eml");
  assert_body(
    &html,
    BodySource::Html,
    "Thursday works. Noon at **the usual place**?\n\nRiley",
    Some(quoted),
    None,
  );
}

#[test]
fn plain_format_flowed() {
  let message = fixture("flowed.eml");
  assert_body(
    &message,
    BodySource::Plain,
    "The move is scheduled for Saturday morning. Expect about twenty minutes of downtime while DNS propagates.",
    Some(
      "Riley Brooks wrote on 2026-11-20 17:00:\n> Do we know how long the outage will be? Customers keep asking about it.",
    ),
    Some("Jordan"),
  );
}

#[test]
fn non_utf8_charset() {
  let message = fixture("latin1.eml");
  assert_body(
    &message,
    BodySource::Plain,
    "Olá Jordan,\n\nA reunião de amanhã foi movida para as 14h. Também vamos revisar a ação\nde marketing.",
    Some("Em seg., 23 de nov. de 2026 às 10:00, Jordan Park <jpark@example.com> escreveu:\n> Podemos mudar o horário?"),
    Some("Abraços,\nRiley"),
  );
  assert_eq!(message.headers.subject.as_deref(), Some("Reunião de amanhã"));
}

#[test]
fn calendar_invite() {
  let message = fixture("invite.eml");
  assert_body(
    &message,
    BodySource::Html,
    "**Invitation:** Quarterly planning\n- **When:** 2026-12-03 10:00–11:00 (America/New_York)\n\
     - **Where:** Room 4B, Building 2\n- **Link:** <https://meet.example.com/abc-defg-hij>\n\
     - **Organizer:** Jordan Park <jpark@example.com>\n\
     - **Attendees:** Riley Brooks <rbrooks@example.com>, Jordan Park <jpark@example.com> (accepted)\n\n\
     You have been invited to the following event.\n**Quarterly planning**\nThursday Dec 3, 2026 10am – 11am (EST)\n\
     [More details](https://calendar.example.com/event?eid=abc123&ctz=America/New_York)",
    None,
    None,
  );
  let invite = message.calendar.as_ref().unwrap();
  assert_eq!(invite.method.as_deref(), Some("REQUEST"));
  assert_eq!(invite.uid.as_deref(), Some("qp-2026-12-03@calendar.example.com"));
  assert_eq!(invite.attendees.len(), 2);
  assert_eq!(invite.attendees[0].status.as_deref(), Some("needs action"));
  let names: Vec<(&str, &str)> = message
    .attachments
    .iter()
    .map(|a| (a.filename.as_str(), a.mime_type.as_str()))
    .collect();
  assert_eq!(
    names,
    vec![("invite.ics", "text/calendar"), ("invite.ics", "application/ics")]
  );
}

#[test]
fn inline_cid_image() {
  let message = fixture("inline_cid.eml");
  assert_body(
    &message,
    BodySource::Html,
    "Here is the new layout:\n![floor-plan.png](attachment:ii_floorplan01)\nDesks by the *window* are first come, first served.",
    None,
    None,
  );
  let image = &message.attachments[0];
  assert_eq!(image.part_path, "2.2");
  assert_eq!(image.content_id.as_deref(), Some("ii_floorplan01"));
  assert!(image.inline);
  assert!(image.bytes.starts_with(b"\x89PNG"));
  assert_eq!(image.size, 70);
}

#[test]
fn bounced_message() {
  let message = fixture("bounce.eml");
  assert_body(
    &message,
    BodySource::Plain,
    "This is the mail system at host mx.example.com.\n\nI'm sorry to have to inform you that your message could not\n\
     be delivered to one or more recipients.\n\n<rbrooks@example.net>: host mx.example.net said: 550 5.1.1 User unknown\n\n\
     **Delivery report**\n- rbrooks@example.net: failed (5.1.1) — 550 5.1.1 User unknown",
    None,
    None,
  );
  assert_eq!(message.headers.auto_submitted.as_deref(), Some("auto-replied"));
  let original = message
    .attachments
    .iter()
    .find(|a| a.mime_type == "message/rfc822")
    .unwrap();
  assert_eq!(original.filename, "message.eml");
  let nested = parse(&original.bytes, &Limits::default()).unwrap();
  assert_eq!(nested.headers.subject.as_deref(), Some("Budget draft"));
  assert_eq!(nested.body.markdown, "Here is the budget draft.");
}

#[test]
fn html_only_with_hidden_preheader() {
  let message = fixture("preheader_html.eml");
  assert_body(
    &message,
    BodySource::Html,
    "Hello Jordan,\n\nYour statement for account ending in **4821** is ready.\n\n\
     Sign in to view it: [bank.example/statements](https://bank.example/statements?id=11)\n\n\
     © 2026 Example Bank. [Privacy](https://bank.example/privacy)",
    None,
    None,
  );
  assert!(!message.snippet.contains("November statement"));
}

#[test]
fn forward_keeps_forwarded_content() {
  let message = fixture("forward.eml");
  assert_body(
    &message,
    BodySource::Html,
    "Can you review this before Monday?\n\n---------- Forwarded message ---------\n\
     From: **Venue Team** <events@venue.example>\nDate: Fri, Nov 27, 2026 at 5:00 PM\nSubject: Venue contract\n\
     To: <jpark@example.com>\n\nPlease sign and return the contract by December 4.",
    None,
    None,
  );
}

fn html_body(html: &str) -> ParsedMessage {
  let raw = format!(
    "From: Riley Brooks <rbrooks@example.com>\r\nTo: jpark@example.com\r\nSubject: Re: Plan\r\nMIME-Version: 1.0\r\n\
     Content-Type: text/html; charset=utf-8\r\n\r\n{html}"
  );
  parse(raw.as_bytes(), &Limits::default()).unwrap()
}

fn plain_body(text: &str) -> ParsedMessage {
  let raw = format!(
    "From: Riley Brooks <rbrooks@example.com>\r\nTo: jpark@example.com\r\nSubject: Re: Plan\r\nMIME-Version: 1.0\r\n\
     Content-Type: text/plain; charset=utf-8\r\n\r\n{text}"
  );
  parse(raw.as_bytes(), &Limits::default()).unwrap()
}

#[test]
fn quote_markers_of_other_clients() {
  let outlook_web = html_body(
    "<div>Approved.</div><hr style=\"display:inline-block;width:98%\"><div id=\"divRplyFwdMsg\" dir=\"ltr\">\
     <b>From:</b> Jordan Park<br><b>Sent:</b> Monday<br><b>Subject:</b> Plan</div><div>Please approve.</div>",
  );
  assert_eq!(outlook_web.body.markdown, "Approved.\n\n---");
  assert_eq!(
    outlook_web.body.quoted_markdown.as_deref(),
    Some("**From:** Jordan Park\n**Sent:** Monday\n**Subject:** Plan\nPlease approve.")
  );

  let yahoo = html_body(
    "<div>Sure thing.</div><div class=\"yahoo_quoted\"><div>On Monday, November 23, 2026, 10:00 AM, Jordan Park \
     &lt;jpark@example.com&gt; wrote:</div><blockquote><div>Can you help?</div></blockquote></div>",
  );
  assert_eq!(yahoo.body.markdown, "Sure thing.");
  assert_eq!(
    yahoo.body.quoted_markdown.as_deref(),
    Some("On Monday, November 23, 2026, 10:00 AM, Jordan Park <jpark@example.com> wrote:\n\n> Can you help?")
  );

  let proton = html_body(
    "<div>Done.</div><div class=\"protonmail_signature_block\"><div>Sent with Proton Mail secure email.</div></div>\
     <div class=\"protonmail_quote\">On Monday, Nov 23rd, 2026 at 10:00, Jordan Park wrote:<br>\
     <blockquote class=\"protonmail_quote\" type=\"cite\">Status?</blockquote></div>",
  );
  assert_eq!(proton.body.markdown, "Done.");
  assert_eq!(
    proton.body.signature.as_deref(),
    Some("Sent with Proton Mail secure email.")
  );
  assert_eq!(
    proton.body.quoted_markdown.as_deref(),
    Some("On Monday, Nov 23rd, 2026 at 10:00, Jordan Park wrote:\n\n> Status?")
  );

  let original = plain_body(
    "Yes.\r\n\r\n-----Original Message-----\r\nFrom: Jordan Park\r\nSent: Monday\r\nSubject: Plan\r\n\r\nOK?\r\n",
  );
  assert_eq!(original.body.markdown, "Yes.");
  assert_eq!(
    original.body.quoted_markdown.as_deref(),
    Some("-----Original Message-----\nFrom: Jordan Park\nSent: Monday\nSubject: Plan\n\nOK?")
  );

  let underscores = plain_body(
    "Will do.\r\nSent from my iPhone\r\n\r\n________________________________\r\nDe: Jordan Park <jpark@example.com>\r\n\
     Enviado: segunda-feira, 23 de novembro de 2026 10:00\r\nPara: Riley Brooks\r\nAssunto: Plano\r\n\r\nPode revisar?\r\n",
  );
  assert_eq!(underscores.body.markdown, "Will do.\nSent from my iPhone");
  assert!(
    underscores
      .body
      .quoted_markdown
      .as_deref()
      .unwrap()
      .starts_with("________________________________\nDe: Jordan Park")
  );

  let mobile = plain_body("On my way.\r\n\r\nSent from my iPhone\r\n");
  assert_eq!(mobile.body.markdown, "On my way.");
  assert_eq!(mobile.body.signature.as_deref(), Some("Sent from my iPhone"));
}

#[test]
fn unknown_parts_are_attachments() {
  let raw = "From: Jordan Park <jpark@example.com>\r\nSubject: Files\r\nMIME-Version: 1.0\r\n\
             Content-Type: multipart/mixed; boundary=\"m\"\r\n\r\n--m\r\nContent-Type: text/plain\r\n\r\nSee attached.\r\n\
             --m\r\nContent-Type: application/ms-tnef\r\nContent-Transfer-Encoding: base64\r\n\r\neJ8+IhAA\r\n\
             --m\r\nContent-Type: application/x-unknown\r\nContent-Disposition: attachment\r\n\r\nraw\r\n\
             --m\r\nContent-Type: message/rfc822\r\n\r\nFrom: Riley Brooks <rbrooks@example.com>\r\nSubject: Inner\r\n\r\nInner body\r\n\
             --m--\r\n";
  let message = parse(raw.as_bytes(), &Limits::default()).unwrap();
  assert_eq!(message.body.markdown, "See attached.");
  let names: Vec<(&str, &str, &str)> = message
    .attachments
    .iter()
    .map(|a| (a.part_path.as_str(), a.filename.as_str(), a.mime_type.as_str()))
    .collect();
  assert_eq!(
    names,
    vec![
      ("2", "winmail.dat", "application/ms-tnef"),
      ("3", "part-3.bin", "application/x-unknown"),
      ("4", "message.eml", "message/rfc822"),
    ]
  );
  assert_eq!(message.attachments[0].bytes, vec![0x78, 0x9f, 0x3e, 0x22, 0x10, 0x00]);
  let inner = parse(&message.attachments[2].bytes, &Limits::default()).unwrap();
  assert_eq!(inner.headers.subject.as_deref(), Some("Inner"));
}

#[test]
fn newsletter_image_urls_and_duplicates_are_dropped() {
  let message = fixture("newsletter_images.eml");
  assert_body(
    &message,
    BodySource::Html,
    "[Seamlessly orchestrate routing policies across your entire organization.](https://track.routers.example/c/2)\n\n\
     **Cloud Gateway**\n\nFast, quiet, managed.\n\n[Read more](https://track.routers.example/c/4) about",
    None,
    None,
  );
  assert!(!message.body.markdown.contains("cdn.routers.example"));
}

#[test]
fn quoted_header_fields_and_signature_footer() {
  let message = fixture("support_reply.eml");
  assert_body(
    &message,
    BodySource::Html,
    "Hello Jordan,\n\nThank you for the photos. A replacement unit ships tomorrow.",
    Some(
      "**From:** jpark@example.com\n**Sent:** Wednesday, November 25, 2026 9:00 AM\n**To:** support@desk.example\n\
       **Subject:** Charger keeps faulting\n\nThe charger faults after ten minutes. Readings:\n\n| Time | Amps |\n\
       | --- | --- |\n| 10:00 | 32 |\n| 10:10 | 0 |",
    ),
    Some(
      "Best regards,\nRiley Brooks\nCustomer Support | Example Energy\n+1 555 0100\n\n\
       CONFIDENTIALITY NOTICE: This e-mail and any attachments are confidential and intended solely for the use of \
       the intended recipient. If you have received this message in error, please notify the sender and delete this e-mail.",
    ),
  );
}

#[test]
fn header_fields_on_one_line_are_split() {
  let message = html_body(
    "<div>Agreed.</div><div><b>From:</b> Jordan Park <b>Sent:</b> Monday <b>Cc:</b> <b>Subject:</b> Plan</div><div>Thoughts?</div>",
  );
  assert_eq!(message.body.markdown, "Agreed.");
  assert_eq!(
    message.body.quoted_markdown.as_deref(),
    Some("**From:** Jordan Park\n**Sent:** Monday\n**Subject:** Plan\nThoughts?")
  );
}

#[test]
fn table_in_quoted_history_stays_a_table() {
  let message = html_body(
    "<div>See below.</div><div class=\"gmail_quote\"><div>On Mon, Nov 23, 2026 at 10:00 AM Jordan Park \
     &lt;jpark@example.com&gt; wrote:</div><blockquote class=\"gmail_quote\"><div>Readings:</div>\
     <table><tr><th>Time</th><th>Amps</th></tr><tr><td>10:00</td><td>32</td></tr></table></blockquote></div>",
  );
  let quoted = message.body.quoted_markdown.unwrap();
  assert_eq!(
    quoted,
    "On Mon, Nov 23, 2026 at 10:00 AM Jordan Park <jpark@example.com> wrote:\n\n> Readings:\n>\n> | Time | Amps |\n\
     > | --- | --- |\n> | 10:00 | 32 |"
  );
  let events: Vec<_> = pulldown_cmark::Parser::new_ext(&quoted, pulldown_cmark::Options::ENABLE_TABLES).collect();
  assert!(
    events
      .iter()
      .any(|event| matches!(event, pulldown_cmark::Event::Start(pulldown_cmark::Tag::Table(_))))
  );
}

#[test]
fn signature_containers_and_closings() {
  let outlook = fixture("signature_containers.eml");
  assert_body(
    &outlook,
    BodySource::Html,
    "The keys are at the front desk.",
    None,
    Some("Riley Brooks\nFacilities"),
  );

  let apple = html_body("<div>See you at 3.</div><div id=\"AppleMailSignature\">Riley</div>");
  assert_eq!(apple.body.markdown, "See you at 3.");
  assert_eq!(apple.body.signature.as_deref(), Some("Riley"));

  let obrigado = plain_body("Segue o relatório.\r\n\r\nObrigado,\r\nRiley Brooks\r\n(11) 5555-0100\r\n");
  assert_eq!(obrigado.body.markdown, "Segue o relatório.");
  assert_eq!(
    obrigado.body.signature.as_deref(),
    Some("Obrigado,\nRiley Brooks\n(11) 5555-0100")
  );

  // Conservative: a closing word inside content, a lone closing, or long text after it stays in the body.
  let thanks_sentence = plain_body("Thanks for the numbers.\r\nThey look right.\r\n");
  assert_eq!(thanks_sentence.body.signature, None);
  let lone = plain_body("Can you send it?\r\n\r\nThanks!\r\n");
  assert_eq!(lone.body.markdown, "Can you send it?\n\nThanks!");
  assert_eq!(lone.body.signature, None);
  let long_after = plain_body(
    "Hi.\r\n\r\nThanks,\r\nThe next part is a long paragraph that keeps going with real content the reader needs to see.\r\n",
  );
  assert_eq!(long_after.body.signature, None);
  let only_signoff = plain_body("Thanks,\r\nRiley\r\n");
  assert_eq!(only_signoff.body.markdown, "Thanks,\nRiley");
}
