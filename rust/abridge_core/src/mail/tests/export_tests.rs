//! `mail_export_messages` pieces: the batched raw fetch against the fake server, file names, the index, the
//! destination rules, and the zip.

use std::io::Read;
use std::os::unix::fs::PermissionsExt;

use abridge_mail_store::{Address, MailboxRole};

use super::fixture::{Harness, RILEY, message, tuning};
use crate::mail::fake::FakeServer;
use crate::mail::tools::export_dest::check_destination;
use crate::mail::tools::export_index::{IndexRow, index_markdown, stamp};
use crate::mail::tools::export_names::{Names, clean, message_stem};
use crate::mail::tools::export_zip::write_zip;

fn riley() -> Vec<Address> {
  vec![Address {
    name: Some("Riley Brooks".into()),
    address: "rbrooks@example.com".into(),
  }]
}

#[test]
fn export_fetch_batches_and_reports_each_message() {
  let server = FakeServer::new(true);
  for (id, day) in [("a", 2), ("b", 3), ("c", 4)] {
    server.add(
      "INBOX",
      &message(id, RILEY, &format!("Note {id}"), "Body text.", day),
      &[],
    );
  }
  let h = Harness::new(server, tuning());
  let mut session = h.session();
  h.full_pass(&mut session);
  let rows: Vec<i64> = (1..=3).map(|uid| h.row(MailboxRole::Inbox, uid).unwrap()).collect();
  h.server.expunge("INBOX", 2);
  let before = h.server.commands_matching("BODY.PEEK[]");
  let results = h
    .account
    .fetch_raw_many(&[rows[2], rows[1], rows[0], 999_999], 1024 * 1024, None);
  assert_eq!(
    h.server.commands_matching("BODY.PEEK[]") - before,
    1,
    "one batched fetch"
  );
  let order: Vec<i64> = results.iter().map(|(id, _)| *id).collect();
  assert_eq!(order, vec![rows[2], rows[1], rows[0], 999_999]);
  let raw = results[0].1.as_ref().unwrap();
  assert!(String::from_utf8_lossy(raw).contains("Message-ID: <c@example.com>"));
  assert_eq!(raw, &h.account.fetch_raw(rows[2], 1024 * 1024).unwrap());
  assert_eq!(results[1].1.as_ref().unwrap_err().code, "message_not_on_server");
  assert!(results[2].1.is_ok());
  assert_eq!(results[3].1.as_ref().unwrap_err().code, "message_not_found");
  let small = h.account.fetch_raw_many(&[rows[0]], 10, None);
  assert_eq!(small[0].1.as_ref().unwrap_err().code, "message_too_large");
}

fn utc() -> jiff::tz::TimeZone {
  jiff::tz::TimeZone::UTC
}

#[test]
fn export_names_stay_in_their_folder() {
  let clean60 = |text: &str| clean(text, 60, 200);
  assert_eq!(clean60("Re: plan/../x").as_deref(), Some("Re plan .. x"));
  assert_eq!(clean60("..hidden").as_deref(), Some("hidden"));
  assert_eq!(clean60("\u{202E}gpj.exe\u{0007}").as_deref(), Some("gpj.exe"));
  assert_eq!(clean60(" ../ "), None);
  let long = clean60(&"x".repeat(300)).unwrap();
  assert_eq!(long.chars().count(), 60);
  assert!(long.ends_with('…'));
  let stem = message_stem(7, 3, 1_793_620_800, &utc(), &riley(), "Re: Budget / Q4", 200);
  assert_eq!(stem, "007 - 2026-11-02 - Riley Brooks - Re Budget Q4");
  assert_eq!(
    message_stem(12, 4, 0, &utc(), &[], "", 200),
    "0012 - 1970-01-01 - No subject"
  );
  let zone = jiff::tz::TimeZone::get("America/New_York").unwrap();
  assert!(message_stem(1, 3, 1_793_620_800 - 10 * 3600, &zone, &riley(), "x", 200).starts_with("001 - 2026-11-01"));
}

#[test]
fn export_names_cut_at_words_and_balance_brackets() {
  let cut = clean("Southern Cross Travel Insurance - Confirmation of policy", 30, 200).unwrap();
  assert_eq!(cut, "Southern Cross Travel…");
  let bracket = clean("Your booking reference (556994 for the hotel stay)", 30, 200).unwrap();
  assert_eq!(bracket, "Your booking reference…");
  let closed = clean("Invoice (paid) for the long weekend trip in March", 25, 200).unwrap();
  assert_eq!(closed, "Invoice (paid) for the…");
  let one_word = clean(&"a".repeat(50), 20, 200).unwrap();
  assert_eq!(one_word.chars().count(), 20, "one long word is cut inside it");
  let wide = clean(&"旅行の確認 ".repeat(30), 80, 60).unwrap();
  assert!(wide.len() <= 60 && wide.ends_with('…'), "{wide}");
  let subject = "Travel itinerary for the conference in Lisbon with hotel, flights, and the ground transfer (ref 4471)";
  let stem = message_stem(3, 3, 1_793_620_800, &utc(), &riley(), subject, 200);
  assert!(
    stem.starts_with("003 - 2026-11-02 - Riley Brooks - Travel itinerary"),
    "{stem}"
  );
  assert!(stem.ends_with('…') && !stem.contains('('), "{stem}");
  let short = message_stem(3, 3, 1_793_620_800, &utc(), &riley(), subject, 60);
  assert!(short.len() <= 60, "{short}");
}

#[test]
fn export_names_are_unique_case_insensitively() {
  let mut names = Names::default();
  assert_eq!(names.unique("Report", "pdf"), "Report.pdf");
  assert_eq!(names.unique("report", "pdf"), "report (2).pdf");
  assert_eq!(names.attachment("../../etc/passwd", 200), "etc passwd");
  assert_eq!(names.attachment("figures.TXT", 200), "figures.TXT");
  assert_eq!(names.attachment("Figures.txt", 200), "Figures (2).txt");
  assert_eq!(names.attachment("", 200), "attachment");
  assert_eq!(names.attachment("...", 200), "attachment (2)");
  let long = names.attachment(&format!("{}.pdf", "Quarterly statement ".repeat(10)), 200);
  assert!(long.ends_with("….pdf"), "{long}");
}

#[test]
fn export_index_lists_rows_pages_and_attachments() {
  let row = |number: usize, pages: Option<(u64, u64)>, attachments: Vec<String>| IndexRow {
    number,
    date: 1_793_620_800,
    from: "Riley | Brooks".into(),
    subject: "Re: Launch\nplan".into(),
    message_identifier: format!("acct0001.m{number}"),
    file: "Trip mail.pdf".into(),
    pages,
    attachments,
  };
  let zone = jiff::tz::TimeZone::get("America/New_York").unwrap();
  let plain = index_markdown("Trip mail", &[row(1, None, vec![])], &zone);
  assert!(
    plain.starts_with("# Trip mail\n\n1 message. Times are in America/New_York with their UTC offset.\n"),
    "{plain}"
  );
  assert!(plain.contains("| # | Date | From | Subject | Message identifier | File |\n|---|---|---|---|---|---|\n"));
  assert!(
    plain
      .contains("| 1 | 2026-11-02 07:00 -05:00 | Riley \\| Brooks | Re: Launch plan | acct0001.m1 | Trip mail.pdf |\n"),
    "{plain}"
  );
  let rows = [
    row(1, Some((1, 2)), vec![]),
    row(2, Some((3, 1)), vec!["attachments/002/a.txt".into()]),
  ];
  let paged = index_markdown("Trip mail", &rows, &utc());
  assert!(
    paged.contains("| File | Pages | Attachments |\n|---|---|---|---|---|---|---|---|\n"),
    "{paged}"
  );
  assert!(paged.contains("| acct0001.m1 | Trip mail.pdf | 1–2 |  |\n"), "{paged}");
  assert!(
    paged.contains("| acct0001.m2 | Trip mail.pdf | 3 | attachments/002/a.txt |\n"),
    "{paged}"
  );
  assert_eq!(stamp(1_793_620_800, &utc()), "2026-11-02 12:00 +00:00");
}

#[test]
fn export_sync_note_while_bodies_are_missing() {
  use crate::mail::tools::export_messages::export_sync_note;
  let server = FakeServer::new(true);
  server.add("INBOX", &message("a", RILEY, "Flight", "Seat 12A.", 2), &[]);
  let h = Harness::new(server, tuning());
  let mut session = h.session();
  h.full_pass_metadata_only(&mut session);
  let accounts = vec![h.account.clone()];
  let note = export_sync_note(&accounts, true).unwrap();
  assert!(note.contains("body matches in uncached mail are missing"), "{note}");
  assert!(
    note.contains("only by body text") && note.contains("mail_list_accounts"),
    "{note}"
  );
  assert!(
    export_sync_note(&accounts, false).is_none(),
    "filters do not depend on bodies"
  );
  h.body_pass(&mut session);
  assert!(export_sync_note(&accounts, true).is_none());
}

#[test]
fn export_destination_rules() {
  let home = tempfile::tempdir().unwrap();
  let home_path = home.path().canonicalize().unwrap();
  let desktop = home_path.join("Desktop");
  std::fs::create_dir(&desktop).unwrap();
  let text = |path: &std::path::Path| path.to_str().unwrap().to_owned();
  assert_eq!(check_destination(&text(&desktop), &home_path).unwrap(), desktop);
  assert!(check_destination(&format!("{}/", text(&desktop)), &home_path).is_ok());
  let outside = tempfile::tempdir().unwrap();
  let error = check_destination(&text(&outside.path().canonicalize().unwrap()), &home_path).unwrap_err();
  assert_eq!(error.code, "invalid_destination");
  assert!(error.message.contains("outside your home"), "{}", error.message);
  std::os::unix::fs::symlink(&desktop, home_path.join("Link")).unwrap();
  let linked = check_destination(&text(&home_path.join("Link")), &home_path).unwrap_err();
  assert!(linked.message.contains("symbolic link"), "{}", linked.message);
  std::fs::create_dir(desktop.join("Inner")).unwrap();
  let through = check_destination(&text(&home_path.join("Link/Inner")), &home_path).unwrap_err();
  assert!(through.message.contains("symbolic link"));
  for hidden in [".ssh", "Library"] {
    std::fs::create_dir(home_path.join(hidden)).unwrap();
    assert!(
      check_destination(&text(&home_path.join(hidden)), &home_path).is_err(),
      "{hidden}"
    );
  }
  for bad in ["Desktop", "", "/no/such/folder"] {
    assert!(check_destination(bad, &home_path).is_err(), "{bad}");
  }
  let dotted = format!("{}/Desktop/../Desktop", text(&home_path));
  assert!(check_destination(&dotted, &home_path).is_err());
  std::fs::write(home_path.join("file.txt"), "x").unwrap();
  assert!(check_destination(&text(&home_path.join("file.txt")), &home_path).is_err());
}

/// Entries of a zip as `(name, inflated bytes)`, read from its central directory.
fn read_zip(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
  let u16_at = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]) as usize;
  let u32_at = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]) as usize;
  let end = bytes.len() - 22;
  assert_eq!(u32_at(end), 0x0605_4b50);
  let count = u16_at(end + 10);
  let mut at = u32_at(end + 16);
  let mut entries = Vec::new();
  for _ in 0..count {
    assert_eq!(u32_at(at), 0x0201_4b50);
    let compressed = u32_at(at + 20);
    let name_len = u16_at(at + 28);
    let offset = u32_at(at + 42);
    let name = String::from_utf8(bytes[at + 46..at + 46 + name_len].to_vec()).unwrap();
    let data_at = offset + 30 + u16_at(offset + 26) + u16_at(offset + 28);
    let mut inflated = Vec::new();
    flate2::read::DeflateDecoder::new(&bytes[data_at..data_at + compressed])
      .read_to_end(&mut inflated)
      .unwrap();
    let crc = u32_at(at + 16) as u32;
    let mut check = flate2::Crc::new();
    check.update(&inflated);
    assert_eq!(check.sum(), crc, "{name}");
    entries.push((name, inflated));
    at += 46 + name_len;
  }
  entries
}

#[test]
fn export_zip_holds_relative_files_and_refuses_links() {
  let dir = tempfile::tempdir().unwrap();
  let a = dir.path().join("a.eml");
  let b = dir.path().join("b.txt");
  std::fs::write(&a, "Message-ID: <a@example.com>\r\n\r\nhello").unwrap();
  std::fs::write(&b, vec![b'z'; 100_000]).unwrap();
  let output = dir.path().join("export.zip");
  let entries = vec![
    ("001 - a.eml".to_owned(), a.as_path()),
    ("attachments/001/b.txt".to_owned(), b.as_path()),
  ];
  let size = write_zip(&output, &entries).unwrap();
  let bytes = std::fs::read(&output).unwrap();
  assert_eq!(size, bytes.len() as u64);
  assert_eq!(std::fs::metadata(&output).unwrap().permissions().mode() & 0o777, 0o600);
  let read = read_zip(&bytes);
  assert_eq!(read[0].0, "001 - a.eml");
  assert_eq!(read[0].1, std::fs::read(&a).unwrap());
  assert_eq!(read[1].0, "attachments/001/b.txt");
  assert_eq!(read[1].1.len(), 100_000);
  assert!(write_zip(&output, &entries).is_err(), "never overwrites");
  let link = dir.path().join("link.eml");
  std::os::unix::fs::symlink(&a, &link).unwrap();
  assert!(write_zip(&dir.path().join("l.zip"), &[("x".to_owned(), link.as_path())]).is_err());
  for bad in ["/abs", "../up", "a//b", "a/./b"] {
    assert!(
      write_zip(
        &dir.path().join(format!("{}.zip", bad.len())),
        &[(bad.to_owned(), a.as_path())]
      )
      .is_err()
    );
  }
}

struct NoBridge;

impl crate::providers::ProviderBridge for NoBridge {
  fn call_provider(&self, _request: crate::config::ProviderRequest) -> crate::config::ProviderResponse {
    panic!("an eml export never calls the bridge");
  }
}

#[test]
fn export_run_stops_at_the_size_cap_and_keeps_what_it_wrote() {
  use crate::mail::tools::export_dest;
  use crate::mail::tools::export_messages::{Item, MAX_EXPORT_TOTAL, Options};
  use crate::mail::tools::export_run::Run;

  let server = FakeServer::new(true);
  for (id, day) in [("a", 2), ("b", 3), ("c", 4), ("d", 5)] {
    server.add("INBOX", &message(id, RILEY, &format!("Note {id}"), "Body.", day), &[]);
  }
  let h = Harness::new(server, tuning());
  let mut session = h.session();
  h.full_pass(&mut session);
  let items: Vec<Item> = (1..=4)
    .map(|uid| {
      let row = h.row(MailboxRole::Inbox, uid).unwrap();
      Item {
        account: h.account.clone(),
        detail: h.account.message_detail(row).unwrap(),
        identifier: format!("acct0001.m{row}"),
      }
    })
    .collect();
  let options = Options::read(&serde_json::json!({ "title": "Capped" })).unwrap();
  let destination = export_dest::create(
    None,
    &format!("Capped {}", std::process::id()),
    std::iter::once(h.account.identifier()),
    options.include_attachments,
    None,
  )
  .unwrap();
  let mut run = Run::new(&destination, &options, &NoBridge, items.len());
  run.total = MAX_EXPORT_TOTAL - 1;
  let mut skipped = Vec::new();
  run.window(&items[..3], &mut skipped);
  run.window(&items[3..], &mut skipped);
  let codes: Vec<&str> = skipped.iter().map(|entry| entry["code"].as_str().unwrap()).collect();
  assert_eq!(codes, vec!["export_size_limit"; 3]);
  assert_eq!(skipped[0]["message_identifier"], items[1].identifier);
  let response = run.finish();
  assert_eq!(response["message_count"], 1);
  let files = response["files"].as_array().unwrap();
  assert_eq!(files.len(), 1);
  assert!(std::path::Path::new(files[0]["path"].as_str().unwrap()).exists());
  let index = std::fs::read_to_string(response["index_path"].as_str().unwrap()).unwrap();
  assert!(index.contains("Note a") && !index.contains("Note b"), "{index}");
  let _ = std::fs::remove_dir_all(&destination.path);
}
