//! `mail_export_messages` (and `mail_get_message` `remote_images`) through the MCP HTTP surface, against the
//! in-process IMAP fake and a scripted `webkit` bridge that writes the PDFs it is asked for (`test-sync` feature).
#![cfg(feature = "test-sync")]

mod support;

use std::io::Read;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use abridge_core::test_sync::mail::{FakeMailServer, unroute_mail_dir};
use abridge_core::{
  MailAccountConfig, MailSecret, MailSmtpSecurity, ProviderBridge, ProviderConfig, ProviderRequest, ProviderResponse,
  ServerConfig, ServerHandle, create_server, start_server, stop_server,
};
use serde_json::{Value, json};
use support::port::{allocate_test_port, http_post_json};

const TOKEN: &str = "mail-export-token";
const KEY_HEX: &str = "8f1c2b3a4d5e6f708192a3b4c5d6e7f80112233445566778899aabbccddeeff0";
const RILEY: &str = "Riley Brooks <rbrooks@example.com>";
const RENDER_FAILS: &str = "Render fails here";

type Calls = Arc<Mutex<Vec<(String, Value)>>>;

/// `render_pdf` with `output_path` writes `%PDF-1.4` plus its page count (one page per message section) and fails
/// for a page containing [`RENDER_FAILS`]; without it answers `pdf_data`. `merge_pdfs` concatenates its inputs.
struct ScriptedBridge {
  calls: Calls,
}

fn pages_of(path: &str) -> u64 {
  let text = std::fs::read_to_string(path).unwrap();
  text
    .lines()
    .filter_map(|line| line.strip_prefix("pages="))
    .map(|n| n.parse::<u64>().unwrap())
    .sum()
}

fn write_new(path: &str, bytes: &[u8]) -> Result<u64, ()> {
  let parent = Path::new(path).parent().unwrap();
  assert!(parent.is_dir(), "the output folder must exist");
  let mut file = std::fs::OpenOptions::new()
    .write(true)
    .create_new(true)
    .mode(0o600)
    .open(path)
    .map_err(|_| ())?;
  std::io::Write::write_all(&mut file, bytes).unwrap();
  Ok(bytes.len() as u64)
}

fn failure(code: &str) -> ProviderResponse {
  ProviderResponse {
    ok: false,
    payload_json: String::new(),
    error_json: Some(json!({ "code": code, "message": code }).to_string()),
  }
}

fn success(payload: Value) -> ProviderResponse {
  ProviderResponse {
    ok: true,
    payload_json: payload.to_string(),
    error_json: None,
  }
}

impl ProviderBridge for ScriptedBridge {
  fn call_provider(&self, request: ProviderRequest) -> ProviderResponse {
    let payload: Value = serde_json::from_str(&request.payload_json).unwrap();
    self
      .calls
      .lock()
      .unwrap()
      .push((request.operation.clone(), payload.clone()));
    if request.provider != "webkit" {
      return failure("unknown_provider");
    }
    match request.operation.as_str() {
      "render_pdf" => {
        let html = payload["html"].as_str().unwrap();
        assert!(html.contains("Content-Security-Policy"));
        if html.contains(RENDER_FAILS) {
          return failure("render_failed");
        }
        let pages = html.matches("<section class=\"abridge-message\">").count().max(1);
        let bytes = format!("%PDF-1.4\npages={pages}\n");
        match payload["output_path"].as_str() {
          Some(path) => match write_new(path, bytes.as_bytes()) {
            Ok(size) => success(json!({ "file_path": path, "page_count": pages, "file_size": size })),
            Err(()) => failure("output_exists"),
          },
          None => success(json!({ "pdf_data": "JVBERi0xLjQK", "page_count": pages })),
        }
      }
      "merge_pdfs" => {
        let output = payload["output_path"].as_str().unwrap();
        let mut merged = b"%PDF-1.4\n".to_vec();
        let mut pages = 0;
        for input in payload["pdf_paths"].as_array().unwrap() {
          let input = input.as_str().unwrap();
          pages += pages_of(input);
          merged.extend_from_slice(
            std::fs::read_to_string(input)
              .unwrap()
              .trim_start_matches("%PDF-1.4\n")
              .as_bytes(),
          );
        }
        match write_new(output, &merged) {
          Ok(size) => success(json!({ "file_path": output, "page_count": pages, "file_size": size })),
          Err(()) => failure("output_exists"),
        }
      }
      _ => failure("unknown_operation"),
    }
  }
}

fn account() -> MailAccountConfig {
  MailAccountConfig {
    identifier: "acct0001".into(),
    address: "jpark@example.com".into(),
    display_name: "Jordan Park".into(),
    sender_name: String::new(),
    aliases: Vec::new(),
    imap_host: "imap.example.com".into(),
    imap_port: 993,
    smtp_host: "smtp.example.com".into(),
    smtp_port: 587,
    smtp_security: MailSmtpSecurity::StartTls,
    username: "jpark@example.com".into(),
    password: MailSecret::new(FakeMailServer::password().into()),
    database_key: MailSecret::new(KEY_HEX.into()),
    allow_write: false,
    allow_send: false,
  }
}

/// A plain-text message on November `day`.
fn message(id: &str, subject: &str, body: &str, day: u32) -> String {
  format!(
    "Message-ID: <{id}@example.com>\r\nDate: {day:02} Nov 2026 10:00:00 +0000\r\nFrom: {RILEY}\r\nTo: Jordan Park <jpark@example.com>\r\nSubject: {subject}\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{body}\r\n"
  )
}

/// An HTML message with one https and one http image.
fn with_images(day: u32) -> String {
  format!(
    "Message-ID: <photos@example.com>\r\nDate: {day:02} Nov 2026 10:00:00 +0000\r\nFrom: {RILEY}\r\nTo: Jordan Park <jpark@example.com>\r\nSubject: Trip photos\r\nMIME-Version: 1.0\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>Look <img src=\"https://img.example.com/beach.jpg\"> <img src=\"http://img.example.com/plain.jpg\"></p>\r\n"
  )
}

/// A message with `count` small text attachments.
fn with_attachments(count: usize, day: u32) -> String {
  let mut raw = format!(
    "Message-ID: <files@example.com>\r\nDate: {day:02} Nov 2026 10:00:00 +0000\r\nFrom: {RILEY}\r\nTo: Jordan Park <jpark@example.com>\r\nSubject: Travel receipts\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b1\"\r\n\r\n--b1\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nReceipts attached.\r\n"
  );
  for index in 0..count {
    raw.push_str(&format!(
      "--b1\r\nContent-Type: text/plain; name=\"receipt.txt\"\r\nContent-Disposition: attachment; filename=\"receipt.txt\"\r\n\r\nTotal {index}\r\n"
    ));
  }
  raw.push_str("--b1--\r\n");
  raw
}

struct Mail {
  handle: Arc<ServerHandle>,
  port: u16,
  dir: tempfile::TempDir,
  fake: FakeMailServer,
  calls: Calls,
  next_id: std::cell::Cell<u64>,
}

impl Mail {
  fn start(seed: impl FnOnce(&FakeMailServer)) -> Self {
    let fake = FakeMailServer::new();
    seed(&fake);
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().to_str().unwrap().to_owned();
    fake.route_mail_dir(&data_dir);
    let port = allocate_test_port();
    let accounts = vec![account()];
    let config = ServerConfig {
      host: "127.0.0.1".into(),
      port,
      bots: support::mail_bots(TOKEN, &accounts),
      app_version: "1.0.0".into(),
      enabled_providers: ["mail", "webkit"]
        .iter()
        .map(|name| ProviderConfig {
          name: (*name).into(),
          enabled: true,
        })
        .collect(),
      enabled_capabilities: vec!["mail.read".into(), "mail.search".into()],
      mail_accounts: accounts,
      mail_data_dir: data_dir,
    };
    let calls: Calls = Arc::default();
    let handle = create_server(config, Box::new(ScriptedBridge { calls: calls.clone() })).unwrap();
    start_server(handle.clone()).unwrap();
    Self {
      handle,
      port,
      dir,
      fake,
      calls,
      next_id: std::cell::Cell::new(1),
    }
  }

  fn call(&self, name: &str, arguments: Value) -> (bool, Value) {
    let id = self.next_id.get();
    self.next_id.set(id + 1);
    let body =
      json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name, "arguments": arguments } })
        .to_string();
    let (status, response) = http_post_json("/mcp", "127.0.0.1", self.port, &body, TOKEN);
    assert_eq!(status, 200, "{response}");
    assert!(!response.contains(FakeMailServer::password()) && !response.contains(KEY_HEX));
    let envelope: Value = serde_json::from_str(&response).unwrap();
    let result = &envelope["result"];
    let text = result["content"][0]["text"].as_str().unwrap();
    (result["isError"] == json!(true), serde_json::from_str(text).unwrap())
  }

  fn ok(&self, arguments: Value) -> Value {
    let (is_error, payload) = self.call("mail_export_messages", arguments);
    assert!(!is_error, "{payload}");
    payload
  }

  fn error(&self, arguments: Value) -> Value {
    let (is_error, payload) = self.call("mail_export_messages", arguments);
    assert!(is_error, "should fail: {payload}");
    payload
  }

  fn synced(&self, indexed: u64) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !self
      .handle
      .mail_account_statuses()
      .iter()
      .all(|status| status.indexed_count >= indexed && status.last_sync_utc.is_some())
    {
      assert!(Instant::now() < deadline, "mail never synced");
      std::thread::sleep(Duration::from_millis(50));
    }
  }

  /// `message_identifier`s matching `search`, oldest first.
  fn identifiers(&self, search: Value) -> Vec<String> {
    let mut arguments = search;
    arguments["limit"] = json!(100);
    arguments["sort"] = json!("newest");
    let (_, found) = self.call("mail_search_messages", arguments);
    let mut ids: Vec<String> = found["messages"]
      .as_array()
      .unwrap()
      .iter()
      .map(|hit| hit["message_identifier"].as_str().unwrap().to_owned())
      .collect();
    ids.reverse();
    ids
  }

  fn calls(&self, operation: &str) -> Vec<Value> {
    self
      .calls
      .lock()
      .unwrap()
      .iter()
      .filter(|(name, _)| name == operation)
      .map(|(_, payload)| payload.clone())
      .collect()
  }
}

impl Drop for Mail {
  fn drop(&mut self) {
    let _ = stop_server(self.handle.clone());
    unroute_mail_dir(self.dir.path().to_str().unwrap_or_default());
  }
}

fn mode(path: &Path) -> u32 {
  std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn names_in(dir: &Path) -> Vec<String> {
  let mut names: Vec<String> = std::fs::read_dir(dir)
    .unwrap()
    .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
    .collect();
  names.sort();
  names
}

fn path_of(value: &Value) -> PathBuf {
  PathBuf::from(value.as_str().unwrap())
}

#[test]
fn eml_by_identifiers_and_search() {
  let mail = Mail::start(|fake| {
    fake.add_message("INBOX", &message("first", "Flight to Lisbon", "Seat 12A.", 2), &[]);
    fake.add_message("INBOX", &message("second", "Hotel booking", "Two nights.", 3), &[]);
    fake.add_message("INBOX", &message("third", "Dinner", "Tacos?", 4), &[]);
  });
  mail.synced(3);
  let server: Vec<Vec<u8>> = mail.fake.messages("INBOX").into_iter().map(|(_, raw)| raw).collect();
  let ids = mail.identifiers(json!({ "from": "riley" }));
  assert_eq!(ids.len(), 3);

  let missing = "acct0001.m999999";
  let by_ids = mail.ok(json!({ "message_identifiers": [ids[1].clone(), ids[0].clone(), missing], "title": "Trip" }));
  assert_eq!(by_ids["message_count"], 2);
  assert_eq!(by_ids["format"], "eml");
  assert_eq!(
    by_ids["skipped"],
    json!([{ "message_identifier": missing, "code": "message_not_found", "message": by_ids["skipped"][0]["message"] }])
  );
  let directory = path_of(&by_ids["export_directory"]);
  assert!(directory.ends_with("Trip"));
  assert_eq!(mode(&directory), 0o700);
  assert!(by_ids["expires_hint"].is_string());
  let files = by_ids["files"].as_array().unwrap();
  assert_eq!(files.len(), 2);
  // Oldest first: the Flight message is 001 whatever order the identifiers came in.
  let first = path_of(&files[0]["path"]);
  assert!(
    first
      .file_name()
      .unwrap()
      .to_str()
      .unwrap()
      .starts_with("001 - 2026-11-02 - Riley Brooks - Flight to Lisbon")
  );
  assert_eq!(files[0]["message_identifier"], ids[0]);
  assert_eq!(std::fs::read(&first).unwrap(), server[0], "eml is the server's bytes");
  assert_eq!(std::fs::read(path_of(&files[1]["path"])).unwrap(), server[1]);
  assert_eq!(files[0]["file_size"], server[0].len());
  assert_eq!(mode(&first), 0o600);
  assert_eq!(by_ids["attachment_paths"].as_array().unwrap().len(), 2);
  let index = std::fs::read_to_string(path_of(&by_ids["index_path"])).unwrap();
  assert!(index.starts_with("# Trip\n\n2 messages. Times are in "), "{index}");
  assert!(index.contains(&format!("| 1 | 2026-11-02 10:00 +00:00 | Riley Brooks | Flight to Lisbon | {} | 001 - 2026-11-02 - Riley Brooks - Flight to Lisbon.eml |", ids[0])), "{index}");

  let by_search = mail.ok(json!({ "search": { "from": "riley", "before": "2026-11-04" }, "order": "newest" }));
  assert_eq!(by_search["message_count"], 2);
  assert_eq!(by_search["matched"], 2);
  let newest = path_of(&by_search["files"][0]["path"]);
  assert!(
    newest.file_name().unwrap().to_str().unwrap().contains("Hotel booking"),
    "{newest:?}"
  );
  assert!(by_search.get("skipped").is_none());
}

#[test]
fn combined_pdf_prints_parts_and_merges_them_in_order() {
  let mail = Mail::start(|fake| {
    for day in 1..=27 {
      fake.add_message(
        "INBOX",
        &message(&format!("n{day}"), &format!("Note {day:02}"), "Text.", day),
        &[],
      );
    }
  });
  mail.synced(27);
  let export = mail.ok(json!({
    "search": { "from": "riley" }, "format": "pdf", "title": "Notes", "time_zone": "America/New_York"
  }));
  assert_eq!(export["message_count"], 27);
  // Up to 100 messages, each is printed on its own so its start page is known.
  let renders = mail.calls("render_pdf");
  assert_eq!(renders.len(), 27);
  let first = renders[0]["html"].as_str().unwrap();
  assert_eq!(first.matches("<section class=\"abridge-message\">").count(), 1);
  assert!(first.contains("Note 01") && renders[1]["html"].as_str().unwrap().contains("Note 02"));
  assert!(
    first.contains("<th>Date</th><td>2026-11-01 05:00 -05:00</td>"),
    "{first}"
  );
  assert_eq!(renders[0]["allow_remote_images"], false);
  assert!(first.contains("img-src data:;"));
  let merges = mail.calls("merge_pdfs");
  assert_eq!(merges.len(), 1);
  let parts = merges[0]["pdf_paths"].as_array().unwrap();
  assert_eq!(parts.len(), 27);
  assert_eq!(parts[0], renders[0]["output_path"]);
  let files = export["files"].as_array().unwrap();
  assert_eq!(files.len(), 1);
  assert_eq!(files[0]["kind"], "pdf");
  assert_eq!(files[0]["page_count"], 27);
  let sections = files[0]["sections"].as_array().unwrap();
  assert_eq!(sections.len(), 27);
  assert_eq!(sections[26]["subject"], "Note 27");
  assert_eq!(sections[26]["start_page"], 27);
  assert_eq!(sections[26]["page_count"], 1);
  let pdf = path_of(&files[0]["path"]);
  assert_eq!(pdf.file_name().unwrap(), "Notes.pdf");
  let directory = path_of(&export["export_directory"]);
  assert_eq!(names_in(&directory), vec!["Notes.pdf", "index.md"], "parts removed");
  let index = std::fs::read_to_string(directory.join("index.md")).unwrap();
  assert!(index.contains("Times are in America/New_York"), "{index}");
  assert!(
    index.contains("| 27 | 2026-11-27 05:00 -05:00 | Riley Brooks | Note 27 |") && index.contains("| Notes.pdf | 27 |"),
    "{index}"
  );
  assert!(export.get("notes").is_none());
}

#[test]
fn large_combined_pdf_keeps_chunks_without_page_numbers() {
  let mail = Mail::start(|fake| {
    for index in 0..101u32 {
      let raw = message(
        &format!("n{index}"),
        &format!("Item {index:03}"),
        "Text.",
        1 + index % 28,
      );
      fake.add_message("INBOX", &raw, &[]);
    }
  });
  mail.synced(101);
  let export = mail.ok(json!({ "search": { "from": "riley" }, "format": "pdf", "title": "Many" }));
  assert_eq!(export["message_count"], 101);
  let renders = mail.calls("render_pdf");
  assert_eq!(renders.len(), 5, "25 messages per part");
  assert_eq!(
    renders[0]["html"]
      .as_str()
      .unwrap()
      .matches("<section class=\"abridge-message\">")
      .count(),
    25
  );
  assert_eq!(mail.calls("merge_pdfs")[0]["pdf_paths"].as_array().unwrap().len(), 5);
  assert!(export["files"][0].get("sections").is_none());
  assert!(
    export["notes"][0]
      .as_str()
      .unwrap()
      .contains("page numbers are left out"),
    "{export}"
  );
  let index = std::fs::read_to_string(path_of(&export["index_path"])).unwrap();
  assert!(!index.contains("| Pages |"));
}

#[test]
fn per_message_pdfs_remote_images_and_a_failure() {
  let mail = Mail::start(|fake| {
    fake.add_message("INBOX", &message("ok", "Itinerary", "Day one.", 2), &[]);
    fake.add_message("INBOX", &message("bad", "Broken", RENDER_FAILS, 3), &[]);
    fake.add_message("INBOX", &with_images(4), &[]);
  });
  mail.synced(3);
  let ids = mail.identifiers(json!({ "from": "riley" }));
  let export = mail.ok(json!({ "message_identifiers": ids, "format": "pdf", "combine": false, "remote_images": true }));
  assert_eq!(export["message_count"], 2);
  assert_eq!(export["skipped"][0]["message_identifier"], ids[1]);
  assert_eq!(export["skipped"][0]["code"], "pdf_render_failed");
  let files = export["files"].as_array().unwrap();
  assert_eq!(files.len(), 2);
  assert!(
    path_of(&files[1]["path"])
      .to_str()
      .unwrap()
      .contains("003 - 2026-11-04 - Riley Brooks - Trip photos.pdf")
  );
  let renders = mail.calls("render_pdf");
  assert!(renders.iter().all(|payload| payload["allow_remote_images"] == true));
  let photos = renders
    .iter()
    .map(|payload| payload["html"].as_str().unwrap())
    .find(|html| html.contains("Trip photos"))
    .unwrap();
  assert!(photos.contains("img-src data: https:;") && !photos.contains("http:;"));
  assert!(photos.contains("src=\"https://img.example.com/beach.jpg\""));
  assert!(!photos.contains("http://img.example.com/plain.jpg"));
  assert!(mail.calls("merge_pdfs").is_empty());

  // A combined export retries a failed part one message at a time.
  let combined = mail.ok(json!({ "message_identifiers": ids, "format": "pdf" }));
  assert_eq!(combined["message_count"], 2);
  assert_eq!(combined["skipped"][0]["code"], "pdf_render_failed");
  assert_eq!(combined["files"][0]["page_count"], 2);
  let sections = combined["files"][0]["sections"].as_array().unwrap();
  assert_eq!(sections.len(), 2);
  assert_eq!(sections[1]["message_identifier"], ids[2]);
  assert_eq!(sections[1]["start_page"], 2);
  let index = std::fs::read_to_string(path_of(&combined["index_path"])).unwrap();
  assert!(index.contains("not exported (pdf_render_failed)"), "{index}");

  let (is_error, single) = mail.call(
    "mail_get_message",
    json!({ "message_identifier": ids[2], "format": "pdf", "remote_images": true }),
  );
  assert!(!is_error, "{single}");
  assert_eq!(mail.calls("render_pdf").last().unwrap()["allow_remote_images"], true);
  let (is_error, refused) = mail.call(
    "mail_get_message",
    json!({ "message_identifier": ids[2], "format": "eml", "remote_images": true }),
  );
  assert!(is_error && refused["code"] == "invalid_arguments", "{refused}");
}

/// Entry names of a zip, from its central directory, with each entry's inflated bytes.
fn zip_entries(path: &Path) -> Vec<(String, Vec<u8>)> {
  let bytes = std::fs::read(path).unwrap();
  let u16_at = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]) as usize;
  let u32_at = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]) as usize;
  let end = bytes.len() - 22;
  let mut at = u32_at(end + 16);
  let mut entries = Vec::new();
  for _ in 0..u16_at(end + 10) {
    let compressed = u32_at(at + 20);
    let name_len = u16_at(at + 28);
    let offset = u32_at(at + 42);
    let name = String::from_utf8(bytes[at + 46..at + 46 + name_len].to_vec()).unwrap();
    let data = offset + 30 + u16_at(offset + 26) + u16_at(offset + 28);
    let mut inflated = Vec::new();
    flate2::read::DeflateDecoder::new(&bytes[data..data + compressed])
      .read_to_end(&mut inflated)
      .unwrap();
    entries.push((name, inflated));
    at += 46 + name_len;
  }
  entries
}

#[test]
fn attachments_folder_zip_and_caps() {
  let mail = Mail::start(|fake| {
    fake.add_message("INBOX", &message("plain", "Boarding pass", "Gate 4.", 2), &[]);
    fake.add_message("INBOX", &with_attachments(51, 3), &[]);
  });
  mail.synced(2);
  let export = mail.ok(json!({
    "search": { "from": "riley" }, "include_attachments": true, "archive": "zip", "title": "Receipts"
  }));
  assert_eq!(export["message_count"], 2);
  assert_eq!(export["skipped"][0]["code"], "attachments_capped");
  // 2 eml files + 50 attachments: the first 50 are listed.
  assert_eq!(export["files"].as_array().unwrap().len(), 50);
  assert_eq!(export["files_more"], 2);
  assert!(
    export["files_hint"]
      .as_str()
      .unwrap()
      .contains("index_path lists every message")
  );
  let directory = path_of(&export["export_directory"]);
  let folder = directory.join("attachments/002");
  assert_eq!(mode(&folder), 0o700);
  let saved = names_in(&folder);
  assert_eq!(saved.len(), 50);
  assert!(saved.contains(&"receipt.txt".to_owned()) && saved.contains(&"receipt (2).txt".to_owned()));
  assert_eq!(std::fs::read_to_string(folder.join("receipt.txt")).unwrap(), "Total 0");
  let index = std::fs::read_to_string(path_of(&export["index_path"])).unwrap();
  assert!(
    index.contains("| Attachments |") && index.contains("attachments/002/receipt (50).txt"),
    "{index}"
  );
  let archive = path_of(&export["archive_path"]);
  assert_eq!(archive, directory.join("Receipts.zip"));
  assert_eq!(mode(&archive), 0o600);
  assert_eq!(export["attachment_paths"], json!([export["archive_path"]]));
  let entries = zip_entries(&archive);
  assert_eq!(entries.len(), 53);
  let names: Vec<&str> = entries.iter().map(|(name, _)| name.as_str()).collect();
  assert!(names[0].starts_with("001 - 2026-11-02 - Riley Brooks - Boarding pass.eml"));
  assert!(names.contains(&"attachments/002/receipt.txt") && names.contains(&"index.md"));
  assert!(names.iter().all(|name| !name.starts_with('/') && !name.contains("..")));
  let server = mail.fake.messages("INBOX");
  assert_eq!(entries[0].1, server[0].1);
  let zip_size = std::fs::metadata(&archive).unwrap().len();
  assert!(
    export["total_size"].as_u64().unwrap() > zip_size,
    "total_size covers the files and the zip"
  );
}

#[test]
fn destination_directory_rules() {
  let subject =
    "Contract for the Lisbon apartment lease with the signed annex and the deposit receipt (ref 556994 attached)";
  let mail = Mail::start(|fake| {
    let raw = with_attachments(1, 2).replace("Subject: Travel receipts", &format!("Subject: {subject}"));
    fake.add_message("INBOX", &raw, &[]);
  });
  mail.synced(1);
  let home = std::env::home_dir().unwrap();
  let base = tempfile::Builder::new()
    .prefix("abridge-export-test-")
    .tempdir_in(&home)
    .unwrap();
  let base_path = base.path().canonicalize().unwrap();
  let target = base_path.to_str().unwrap();
  let export = mail.ok(json!({
    "search": { "query": "contract" }, "destination_directory": target, "title": "For lawyers",
    "include_attachments": true, "archive": "zip"
  }));
  let directory = path_of(&export["export_directory"]);
  assert_eq!(directory, base_path.join("For lawyers"));
  assert!(export.get("expires_hint").is_none());
  assert_eq!(names_in(&directory).len(), 4, "message, attachments, index, zip");
  // Every folder the export made is 0700 and every file 0600.
  let mut pending = vec![directory.clone()];
  let mut files = 0;
  while let Some(dir) = pending.pop() {
    assert_eq!(mode(&dir), 0o700, "{dir:?}");
    for entry in std::fs::read_dir(&dir).unwrap() {
      let path = entry.unwrap().path();
      if path.is_dir() {
        pending.push(path);
      } else {
        assert_eq!(mode(&path), 0o600, "{path:?}");
        files += 1;
      }
    }
  }
  assert_eq!(files, 4, "eml, attachment, index, zip");
  // A long subject is cut at a word, never inside an unclosed bracket, and keeps its extension.
  let eml = names_in(&directory)
    .into_iter()
    .find(|name| name.ends_with(".eml"))
    .unwrap();
  assert!(
    eml.starts_with("001 - 2026-11-02 - Riley Brooks - Contract for the Lisbon"),
    "{eml}"
  );
  assert!(eml.ends_with("….eml") && !eml.contains('('), "{eml}");
  assert!(eml.len() <= 255);

  let again =
    mail.error(json!({ "search": { "query": "contract" }, "destination_directory": target, "title": "For lawyers" }));
  assert_eq!(again["code"], "destination_exists");
  assert_eq!(names_in(&directory).len(), 4, "nothing overwritten");

  let outside = std::env::temp_dir().canonicalize().unwrap();
  let refused =
    mail.error(json!({ "search": { "query": "contract" }, "destination_directory": outside.to_str().unwrap() }));
  assert_eq!(refused["code"], "invalid_destination");
  assert!(refused["message"].as_str().unwrap().contains("outside your home"));

  std::fs::create_dir(base_path.join("real")).unwrap();
  std::os::unix::fs::symlink(base_path.join("real"), base_path.join("linked")).unwrap();
  let linked = mail.error(
    json!({ "search": { "query": "contract" }, "destination_directory": base_path.join("linked").to_str().unwrap() }),
  );
  assert_eq!(linked["code"], "invalid_destination");
  assert!(names_in(&base_path.join("real")).is_empty());
}

#[test]
fn argument_rules() {
  let mail = Mail::start(|fake| {
    fake.add_message("INBOX", &message("one", "Contract", "Signed.", 2), &[]);
  });
  mail.synced(1);
  for arguments in [
    json!({ "search": { "query": "contract" }, "combine": false }),
    json!({ "search": { "query": "contract" }, "remote_images": true }),
    json!({ "search": { "query": "contract" }, "message_identifiers": ["acct0001.m1"] }),
    json!({}),
    json!({ "search": { "mailbox": "inbox" } }),
  ] {
    assert_eq!(
      mail.error(arguments.clone())["code"],
      "invalid_arguments",
      "{arguments}"
    );
  }
  let nothing = mail.error(json!({ "message_identifiers": ["acct0001.m999999"] }));
  assert_eq!(nothing["code"], "nothing_to_export");
}
