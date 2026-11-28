//! The exported page must load nothing remote and run nothing.

use abridge_mail_content::{EXPORT_CSP, ExportHeader, Limits, ParsedMessage, export_html, parse};

fn parse_raw(raw: &str) -> ParsedMessage {
  parse(raw.as_bytes(), &Limits::default()).unwrap()
}

fn fixture(name: &str) -> ParsedMessage {
  let raw = std::fs::read(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap();
  parse(&raw, &Limits::default()).unwrap()
}

/// Every URL-bearing attribute value in the page.
fn url_attributes(page: &str) -> Vec<String> {
  let lower = page.to_ascii_lowercase();
  let mut found = Vec::new();
  for attribute in [
    "src=\"",
    "href=\"",
    "background=\"",
    "srcset=\"",
    "action=\"",
    "poster=\"",
    "data=\"",
  ] {
    let mut rest = lower.as_str();
    while let Some(index) = rest.find(attribute) {
      let after = &rest[index + attribute.len()..];
      let end = after.find('"').unwrap_or(after.len());
      found.push(format!("{attribute}{}", &after[..end]));
      rest = &after[end..];
    }
  }
  found
}

const HOSTILE: &str = "From: Jordan Park <jpark@example.com>\r\nTo: Riley Brooks <rbrooks@example.com>\r\n\
Subject: <script>alert('subject')</script>\r\nMessage-ID: <hostile-1@example.com>\r\nMIME-Version: 1.0\r\n\
Content-Type: text/html; charset=utf-8\r\n\r\n\
<html><head><link rel=stylesheet href=https://evil.example/a.css><base href=https://evil.example/>\
<style>body{background:url(https://evil.example/bg.png)}</style><script>alert(1)</script></head>\
<body onload=\"alert(2)\" background=\"https://evil.example/body.png\">\
<p style=\"background-image:url(https://evil.example/p.png);color:red\">Styled</p>\
<img src=\"https://evil.example/track.gif\" alt=\"remote\"><img srcset=\"https://evil.example/2x.png 2x\">\
<img src=\"data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=\"><img src=\"//evil.example/relative.png\">\
<iframe src=\"https://evil.example/frame\"></iframe><object data=\"https://evil.example/o.swf\"></object>\
<form action=\"https://evil.example/post\"><input name=q></form>\
<a href=\"javascript:alert(3)\">js link</a> <a href=\"https://example.com/ok\" onclick=\"alert(4)\">ok link</a>\
<video poster=\"https://evil.example/poster.png\"></video><svg><image href=\"https://evil.example/svg.png\"/></svg>\
</body></html>";

#[test]
fn export_loads_nothing_and_runs_nothing() {
  let message = parse_raw(HOSTILE);
  let page = export_html(&message, &ExportHeader::from_message(&message));
  let lower = page.to_ascii_lowercase();
  assert!(page.contains(&format!(
    "<meta http-equiv=\"Content-Security-Policy\" content=\"{EXPORT_CSP}\">"
  )));
  assert!(EXPORT_CSP.starts_with("default-src 'none'; img-src data:; style-src 'unsafe-inline'"));
  let csp_index = lower.find("content-security-policy").unwrap();
  assert!(csp_index < lower.find("<body").unwrap());
  for forbidden in [
    "<script",
    "onload",
    "onclick",
    "<iframe",
    "<object",
    "<form",
    "<link",
    "<base",
    "<video",
    "<svg",
    "javascript:",
    "url(",
  ] {
    assert!(!lower.contains(forbidden), "page contains {forbidden}: {page}");
  }
  for attribute in url_attributes(&page) {
    assert!(
      attribute.starts_with("href=\"https://example.com/ok") || attribute.starts_with("src=\"data:image/"),
      "loadable or unsafe URL left in page: {attribute}"
    );
  }
  assert!(!lower.contains("evil.example/track.gif"));
  assert!(!lower.contains("data:image/svg"));
  assert!(page.contains("&lt;script&gt;alert(&#39;subject&#39;)&lt;/script&gt;"));
  assert!(page.contains("Styled"));
  assert!(page.contains("ok link"));
}

#[test]
fn export_inlines_cid_images() {
  let message = fixture("inline_cid.eml");
  let page = export_html(&message, &ExportHeader::from_message(&message));
  assert!(page.contains("src=\"data:image/png;base64,iVBORw0KGgo"), "{page}");
  assert!(!page.contains("cid:"));
  assert!(page.contains("<th>From</th><td>Riley Brooks &lt;rbrooks@example.com&gt;</td>"));
}

#[test]
fn export_neutralizes_newsletter_images() {
  let message = fixture("newsletter.eml");
  let page = export_html(&message, &ExportHeader::from_message(&message));
  for attribute in url_attributes(&page) {
    assert!(
      attribute.starts_with("href=\"https://") || attribute.starts_with("href=\"mailto:"),
      "{attribute}"
    );
  }
  assert!(!page.contains("img.acme-outdoors.example"));
  assert!(!page.contains("t.acme-outdoors.example/open"));
  assert!(!page.contains("Acme</title>"), "email head must not leak into the page");
}

#[test]
fn export_escapes_plain_text() {
  let message = fixture("flowed.eml");
  let page = export_html(&message, &ExportHeader::from_message(&message));
  assert!(page.contains("<pre class=\"abridge-plain\">The move is scheduled"));
  assert!(page.contains("&gt; Do we know"));
}

#[test]
fn remote_images_keep_only_https_sources() {
  use abridge_mail_content::{EXPORT_CSP_REMOTE_IMAGES, ExportOptions, export_html_with};
  let raw = "From: Riley Brooks <rbrooks@example.com>\r\nSubject: Photos\r\nMIME-Version: 1.0\r\n\
Content-Type: text/html; charset=utf-8\r\n\r\n<p><img src=\"https://img.example.com/a.png\">\
<img src=\"http://img.example.com/b.png\"><script>alert(1)</script>\
<p style=\"background:url(https://img.example.com/c.png)\">x</p></p>";
  let message = parse_raw(raw);
  let header = ExportHeader::from_message(&message);
  let remote = export_html_with(&message, &header, ExportOptions { remote_images: true });
  assert!(remote.contains(&format!("content=\"{EXPORT_CSP_REMOTE_IMAGES}\"")));
  assert!(EXPORT_CSP_REMOTE_IMAGES.contains("img-src data: https:;"));
  assert!(!EXPORT_CSP_REMOTE_IMAGES.contains("http:"));
  assert!(remote.contains("src=\"https://img.example.com/a.png\""), "{remote}");
  assert!(!remote.contains("http://img.example.com/b.png"));
  assert!(!remote.contains("c.png") && !remote.contains("<script"));
  let blocked = export_html(&message, &header);
  assert!(blocked.contains(&format!("content=\"{EXPORT_CSP}\"")));
  assert!(!blocked.contains("img.example.com"));
}

#[test]
fn document_puts_each_section_on_a_new_page() {
  use abridge_mail_content::{ExportOptions, export_document, export_section};
  let first = fixture("inline_cid.eml");
  let second = fixture("flowed.eml");
  let options = ExportOptions::default();
  let sections = vec![
    export_section(&first, &ExportHeader::from_message(&first), options),
    export_section(&second, &ExportHeader::from_message(&second), options),
  ];
  let page = export_document("Two <messages>", &sections, options);
  assert_eq!(page.matches("<section class=\"abridge-message\">").count(), 2);
  assert!(page.contains("section.abridge-message+section.abridge-message{break-before:page"));
  assert!(page.contains("<title>Two &lt;messages&gt;</title>"));
  assert_eq!(page.matches("Content-Security-Policy").count(), 1);
}

#[test]
fn header_lists_attachment_names() {
  let raw = "From: Riley Brooks <rbrooks@example.com>\r\nSubject: Figures\r\nMIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nSee attached.\r\n\
--b\r\nContent-Type: text/plain; name=\"figures.txt\"\r\nContent-Disposition: attachment; filename=\"figures.txt\"\r\n\r\n42\r\n--b--\r\n";
  let message = parse_raw(raw);
  let page = export_html(&message, &ExportHeader::from_message(&message));
  assert!(page.contains("<tr><th>Attachments</th><td>figures.txt <span"), "{page}");
}
