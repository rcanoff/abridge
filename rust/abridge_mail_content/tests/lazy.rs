//! A message fetched part by part renders the same body as the full message.

use std::collections::HashMap;

use abridge_mail_content::{Limits, PartNode, build_body, decode_part, parse, plan_parts};

fn node(path: &str, mime: &str) -> PartNode {
  PartNode {
    part_path: path.to_string(),
    mime_type: mime.to_string(),
    charset: Some("utf-8".to_string()),
    ..PartNode::default()
  }
}

#[test]
fn part_by_part_matches_full_parse() {
  let raw = std::fs::read(format!("{}/tests/fixtures/inline_cid.eml", env!("CARGO_MANIFEST_DIR"))).unwrap();
  let full = parse(&raw, &Limits::default()).unwrap();

  let mut image = node("2.2", "image/png");
  image.content_id = Some("ii_floorplan01".to_string());
  image.filename = Some("floor-plan.png".to_string());
  image.disposition = Some("inline".to_string());
  image.transfer_encoding = Some("base64".to_string());
  image.charset = None;
  let root = PartNode {
    mime_type: "multipart/alternative".to_string(),
    children: vec![
      node("1", "text/plain"),
      PartNode {
        part_path: "2".to_string(),
        mime_type: "multipart/related".to_string(),
        children: vec![node("2.1", "text/html"), image],
        ..PartNode::default()
      },
    ],
    ..PartNode::default()
  };
  let plan = plan_parts(&root, &Limits::default());
  let fetched: HashMap<&str, &[u8]> = HashMap::from([
    ("1", "Here is the new layout:\n\n[image: floor-plan.png]\n\nDesks by the window are first come, first served.\n".as_bytes()),
    (
      "2.1",
      "<div dir=\"ltr\">Here is the new layout:<div><img src=\"cid:ii_floorplan01\" alt=\"floor-plan.png\" width=\"562\" height=\"300\"><br></div><div>Desks by the <i>window</i> are first come, first served.</div></div>".as_bytes(),
    ),
  ]);
  let mut texts = HashMap::new();
  for part in plan.text_parts() {
    let bytes = fetched[part.part_path.as_str()];
    let decoded = decode_part(
      bytes,
      part.transfer_encoding.as_deref(),
      part.charset.as_deref(),
      "text/plain",
      &Limits::default(),
    )
    .unwrap();
    texts.insert(part.part_path.clone(), decoded.text.unwrap());
  }
  let outcome = build_body(&plan, &texts, Some("New office layout"), &Limits::default());
  assert_eq!(outcome.body, full.body);
  assert_eq!(outcome.snippet, full.snippet);
  assert_eq!(plan.attachments.len(), 1);
  assert_eq!(plan.attachments[0].part_path, full.attachments[0].part_path);
  assert_eq!(plan.attachments[0].content_id, full.attachments[0].content_id);
  assert!(plan.attachments[0].inline);
}

#[test]
fn metadata_file_names_match_the_parsed_message() {
  let raw = "From: Riley Brooks <rbrooks@example.com>\r\nTo: Jordan Park <jpark@example.com>\r\nSubject: Report\r\n\
MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nAttached.\r\n\
--b\r\nContent-Type: application/pdf; name=\"relatório-11-11.pdf\"\r\n\
Content-Disposition: attachment; filename=\"relatório-11-11.pdf\"\r\n\r\n%PDF-1.4\r\n--b--\r\n";
  let full = parse(raw.as_bytes(), &Limits::default()).unwrap();
  assert_eq!(full.attachments[0].filename, "relatório-11-11.pdf");
  // The same name as a server may report it in BODYSTRUCTURE: raw, read as Latin-1, or encoded.
  for (key, value) in [
    ("filename", "relatório-11-11.pdf"),
    ("filename", "relatÃ³rio-11-11.pdf"),
    ("filename*", "utf-8''relat%C3%B3rio-11-11.pdf"),
  ] {
    let name = abridge_mail_content::decode_part_filename(&[], &[(key.to_string(), value.to_string())]);
    let mut pdf = node("2", "application/pdf");
    pdf.disposition = Some("attachment".to_string());
    pdf.filename = name;
    let root = PartNode {
      mime_type: "multipart/mixed".to_string(),
      children: vec![node("1", "text/plain"), pdf],
      ..PartNode::default()
    };
    let plan = plan_parts(&root, &Limits::default());
    assert_eq!(plan.attachments[0].filename, full.attachments[0].filename, "{value}");
  }
}
