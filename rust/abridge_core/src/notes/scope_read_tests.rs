//! Reads limited to selected folders. `note-i` and its files, `note-c`, and `note-d` sit in
//! Notes/Archive; the other sample notes sit in its parent, Notes.

use flate2::Compression;
use flate2::write::GzEncoder;
use prost::Message;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::io::Write;
use std::path::Path;

use super::attachment_fixture::attachment_store;
use super::fixture::sample_store;
use super::proto_note::{AttachmentInfo, AttributeRun, NoteDocument, NoteVersion, TopotextString};
use super::search::cached_index_ptr;
use super::store::Source;
use super::{NotesError, attachment_file, call_scoped_at, call_with_store, search_window, settings_folders};

/// Grant IDs of every folder whose picker title passes `keep`.
fn grants(path: &Path, keep: impl Fn(&str) -> bool) -> Vec<String> {
  let ids: Vec<String> = settings_folders(path)
    .expect("folders")
    .into_iter()
    .filter(|choice| keep(&choice.title))
    .map(|choice| choice.id)
    .collect();
  assert!(!ids.is_empty(), "no fixture folder matched");
  ids
}

fn archive(path: &Path) -> Vec<String> {
  grants(path, |title| title.contains("Archive"))
}

fn parent(path: &Path) -> Vec<String> {
  grants(path, |title| !title.contains("Archive"))
}

fn scoped(path: &Path, operation: &str, arguments: Value, folders: &[String]) -> Result<Value, NotesError> {
  call_scoped_at(path, operation, &arguments, None, Some(folders))
}

fn attachment_error(path: &Path, arguments: &Value, folders: &[String]) -> Option<NotesError> {
  let source = Source {
    path,
    folders: Some(folders),
  };
  attachment_file::get_attachment(source, arguments, None, false).err()
}

fn sql(path: &Path, statements: &str) {
  Connection::open(path)
    .expect("fixture db")
    .execute_batch(statements)
    .expect("fixture change");
}

fn set_note_h_body(path: &Path, body: Vec<u8>) {
  Connection::open(path)
    .expect("fixture db")
    .execute("UPDATE ZICNOTEDATA SET ZDATA = ?1 WHERE Z_PK = 1017", [body])
    .expect("fixture body");
}

/// A body of `(text, link)` runs. An empty link is plain text.
fn linked_body_blob(parts: &[(&str, &str)]) -> Vec<u8> {
  let attribute_run = parts
    .iter()
    .map(|(text, link)| AttributeRun {
      length: i32::try_from(text.encode_utf16().count()).ok(),
      link: Some((*link).to_string()),
      ..AttributeRun::default()
    })
    .collect();
  body_blob(parts.iter().map(|(text, _)| *text).collect(), attribute_run)
}

fn body_blob(text: String, attribute_run: Vec<AttributeRun>) -> Vec<u8> {
  let document = NoteDocument {
    version: Some(NoteVersion {
      serialization_version: Some(0),
      minimum_supported_version: Some(0),
      data: Some(TopotextString {
        string: Some(text),
        attribute_run,
      }),
    }),
  };
  let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
  encoder.write_all(&document.encode_to_vec()).expect("gzip");
  encoder.finish().expect("gzip")
}

fn identifiers(notes: &Value) -> Vec<&str> {
  let mut found: Vec<&str> = notes
    .as_array()
    .expect("array")
    .iter()
    .filter_map(|note| note["identifier"].as_str())
    .collect();
  found.sort_unstable();
  found
}

#[test]
fn child_folder_hides_its_parent_and_account_name() {
  let (_db, path) = sample_store();
  let ids = archive(&path);

  let folders = scoped(&path, "list_folders", json!({}), &ids).unwrap();
  assert_eq!(identifiers(&folders), ["fold-2"]);
  assert_eq!(folders[0]["path"], "Archive");
  assert_eq!(folders[0]["note_count"], 3);
  assert!(folders[0].get("parent_identifier").is_none());
  assert!(folders[0]["account"].get("name").is_none());

  let notes = scoped(&path, "list_notes", json!({}), &ids).unwrap();
  assert_eq!(identifiers(&notes), ["note-c", "note-d", "note-i"]);
  for note in notes.as_array().unwrap() {
    assert_eq!(note["folder"], json!({ "identifier": "fold-2", "path": "Archive" }));
  }
  let detail = scoped(&path, "get_note", json!({ "note_identifier": "note-d" }), &ids).unwrap();
  assert_eq!(detail["folder"], json!({ "identifier": "fold-2", "path": "Archive" }));
}

#[test]
fn selected_parent_does_not_include_its_child() {
  let (_db, path) = sample_store();
  let ids = parent(&path);
  let folders = scoped(&path, "list_folders", json!({}), &ids).unwrap();
  assert_eq!(identifiers(&folders), ["fold-1"]);
  let error = scoped(&path, "get_note", json!({ "note_identifier": "note-d" }), &ids).unwrap_err();
  assert_eq!(error.code, "not_found");
}

#[test]
fn empty_selection_reads_nothing() {
  let (_db, path) = sample_store();
  for (operation, arguments) in [
    ("list_folders", json!({})),
    ("list_notes", json!({})),
    ("search_notes", json!({ "query": "alpha" })),
  ] {
    assert_eq!(
      scoped(&path, operation, arguments, &[]).unwrap(),
      json!([]),
      "{operation}"
    );
  }
}

#[test]
fn hidden_targets_read_as_missing() {
  let (_db, path) = sample_store();
  let ids = archive(&path);
  let read = |arguments: Value| scoped(&path, "get_note", arguments, &ids);

  assert_eq!(
    read(json!({ "note_identifier": "note-h" })),
    read(json!({ "note_identifier": "absent" }))
  );
  assert_eq!(read(json!({ "note_title": "Other" })).unwrap_err().code, "not_found");
  assert_eq!(
    read(json!({ "note_title": "x", "folder_identifier": "fold-1" })),
    read(json!({ "note_title": "x", "folder_identifier": "absent" }))
  );
  for operation in ["list_notes", "search_notes"] {
    let hidden = json!({ "query": "alpha", "folder_identifier": "fold-1" });
    assert_eq!(
      scoped(&path, operation, hidden, &ids).unwrap(),
      json!([]),
      "{operation}"
    );
  }

  let error = scoped(&path, "list_notes", json!({ "folder_path": "Elsewhere" }), &ids).unwrap_err();
  assert_eq!(error.code, "folder_path_not_found");
  assert!(error.message.contains("Archive (fold-2)"));
  for hidden in ["fold-1", "Notes", "Personal"] {
    assert!(!error.message.contains(hidden), "{hidden} in {}", error.message);
  }
}

#[test]
fn title_matches_only_selected_notes() {
  let (_db, path) = sample_store();
  let ids = archive(&path);
  sql(
    &path,
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZTITLE1 = 'Twin' WHERE ZIDENTIFIER IN ('note-d', 'note-h')",
  );
  let twin = json!({ "note_title": "Twin" });
  assert_eq!(
    call_with_store(&path, "get_note", &twin).unwrap_err().code,
    "note_title_ambiguous"
  );
  assert_eq!(
    scoped(&path, "get_note", twin.clone(), &ids).unwrap()["identifier"],
    "note-d"
  );

  sql(
    &path,
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZTITLE1 = 'Twin' WHERE ZIDENTIFIER = 'note-c'",
  );
  let error = scoped(&path, "get_note", twin, &ids).unwrap_err();
  assert_eq!(error.code, "note_title_ambiguous");
  assert!(error.message.contains("note-c in Archive") && error.message.contains("note-d in Archive"));
  assert!(!error.message.contains("note-h") && !error.message.contains("Notes/"));
}

#[test]
fn path_ambiguity_names_only_selected_folders() {
  let (_db, path) = sample_store();
  let one = archive(&path);
  sql(
    &path,
    "INSERT INTO ZICCLOUDSYNCINGOBJECT (Z_PK, Z_ENT, ZIDENTIFIER, ZTITLE2, ZACCOUNT8, ZPARENT) VALUES
       (4, 2, 'fold-private', 'Private', 1, NULL), (5, 2, 'fold-3', 'Archive', 1, 4)",
  );
  let arguments = json!({ "folder_path": "Archive" });
  let notes = scoped(&path, "list_notes", arguments.clone(), &one).unwrap();
  assert_eq!(identifiers(&notes), ["note-c", "note-d", "note-i"]);

  let both = archive(&path);
  assert_eq!(both.len(), 2);
  let error = scoped(&path, "list_notes", arguments, &both).unwrap_err();
  assert_eq!(error.code, "folder_path_ambiguous");
  assert!(error.message.contains("fold-2") && error.message.contains("fold-3"));
  assert!(!error.message.contains("rivate") && !error.message.contains("Notes"));
}

#[test]
fn hidden_attachment_is_missing_in_every_format() {
  let (_dir, path) = attachment_store();
  let ids = parent(&path);
  for format in ["markdown", "image", "original"] {
    let error = |identifier: &str| {
      attachment_error(
        &path,
        &json!({ "attachment_identifier": identifier, "format": format }),
        &ids,
      )
    };
    let missing = error("absent").expect("missing attachment");
    assert_eq!(missing.code, "not_found");
    // `att-locked` has its own error when it is visible, so this also proves the order.
    for hidden in ["att-1", "att-page", "att-scan", "att-locked"] {
      assert_eq!(error(hidden).as_ref(), Some(&missing), "{hidden} as {format}");
    }
  }
}

#[test]
fn attachment_access_follows_a_moved_note() {
  let (_dir, path) = attachment_store();
  let ids = archive(&path);
  let arguments = json!({ "attachment_identifier": "att-1" });
  assert_eq!(attachment_error(&path, &arguments, &ids), None);
  sql(
    &path,
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZFOLDER = 2 WHERE ZIDENTIFIER = 'note-i'",
  );
  assert_eq!(attachment_error(&path, &arguments, &ids).unwrap().code, "not_found");
}

#[test]
fn body_reference_does_not_fetch_a_hidden_attachment() {
  let (_db, path) = sample_store();
  let ids = parent(&path);
  set_note_h_body(
    &path,
    super::fixture::attachment_body_blob(&[("att-1", "public.image")]),
  );
  let arguments = json!({ "note_identifier": "note-h" });
  let everything = call_with_store(&path, "get_note", &arguments).unwrap();
  assert_eq!(everything["body"], "[Beta Unique](attachment:att-1)");

  let note = scoped(&path, "get_note", arguments, &ids).unwrap();
  assert_eq!(note["body"], "public.image");
  let listed = scoped(&path, "list_notes", json!({}), &ids).unwrap();
  let found = scoped(&path, "search_notes", json!({ "query": "other" }), &ids).unwrap();
  assert!(identifiers(&found).contains(&"note-h"));
  for shown in [&note, &listed, &found] {
    let shown = shown.to_string();
    for hidden in ["att-1", "Beta Unique", "pic.jpg", "ocr hit"] {
      assert!(!shown.contains(hidden), "{hidden} in {shown}");
    }
  }
  for query in ["beta", "\"att-1\""] {
    let hits = scoped(&path, "search_notes", json!({ "query": query }), &ids).unwrap();
    assert_eq!(hits, json!([]), "{query}");
  }
}

#[test]
fn body_note_links_keep_only_their_label() {
  let (_db, path) = sample_store();
  let ids = parent(&path);
  let app = "applenotes:note/hidden-target?ownerIdentifier=owner";
  let web = "https://www.icloud.com/notes/hidden-target";
  let site = "https://example.com/page";
  set_note_h_body(
    &path,
    linked_body_blob(&[
      ("Plan", app),
      (" ", ""),
      ("shared", web),
      (" ", ""),
      ("site", site),
      (" typed applenotes:note/typed", ""),
    ]),
  );
  let arguments = json!({ "note_identifier": "note-h" });
  assert_eq!(
    call_with_store(&path, "get_note", &arguments).unwrap()["body"],
    format!("[Plan]({app}) [shared]({web}) [site]({site}) typed applenotes:note/typed")
  );
  assert_eq!(
    scoped(&path, "get_note", arguments, &ids).unwrap()["body"],
    format!("Plan shared [site]({site}) typed applenotes:note/typed")
  );
  let search = |query: &str| scoped(&path, "search_notes", json!({ "query": query }), &ids).unwrap();
  assert_eq!(search("\"hidden-target\""), json!([]));
  assert_eq!(identifiers(&search("\"applenotes:note/typed\"")), ["note-h"]);
}

#[test]
fn attachment_note_links_are_neither_shown_nor_searchable() {
  let (_db, path) = sample_store();
  let ids = archive(&path);
  let set_url = |url: &str| {
    sql(
      &path,
      &format!("UPDATE ZICCLOUDSYNCINGOBJECT SET ZURLSTRING = '{url}' WHERE ZIDENTIFIER = 'att-1'"),
    );
  };
  let arguments = json!({ "note_identifier": "note-i" });
  let query = json!({ "query": "\"hidden-target\"" });

  let app = "applenotes:note/hidden-target";
  set_url(app);
  let everything = call_with_store(&path, "get_note", &arguments).unwrap();
  assert_eq!(everything["attachments"][0]["url"], app);
  let hits = call_with_store(&path, "search_notes", &query).unwrap();
  assert_eq!(identifiers(&hits), ["note-i"]);

  for link in [
    app,
    "AppleNotes://showNote?identifier=hidden-target",
    "mobilenotes://showNote?identifier=hidden-target",
    "x-apple-notes://hidden-target",
    "notes://hidden-target",
    "x-coredata://hidden-target/ICNote/p1",
    "https://www.icloud.com/notes/hidden-target",
    "https://icloud.com:443/notes?id=hidden-target",
    "https://www.icloud.com/#notes/hidden-target",
    "www.icloud.com/notes/hidden-target",
  ] {
    set_url(link);
    let note = scoped(&path, "get_note", arguments.clone(), &ids).unwrap();
    assert_eq!(note["body"], "[Beta Unique](attachment:att-1)", "{link}");
    assert_eq!(note["attachments"][0]["title"], "Beta Unique", "{link}");
    assert!(!note.to_string().contains("hidden-target"), "{link}");
    let hits = scoped(&path, "search_notes", query.clone(), &ids).unwrap();
    assert_eq!(hits, json!([]), "{link}");
  }

  for link in [
    "https://example.com/notes/hidden-target",
    "https://noticloud.com/notes/hidden-target",
    "https://www.icloud.com/iclouddrive/hidden-target",
  ] {
    set_url(link);
    let note = scoped(&path, "get_note", arguments.clone(), &ids).unwrap();
    assert_eq!(note["attachments"][0]["url"], link);
    let hits = scoped(&path, "search_notes", query.clone(), &ids).unwrap();
    assert_eq!(identifiers(&hits), ["note-i"], "{link}");
  }
}

#[test]
fn body_uses_only_items_of_its_own_note() {
  let (_dir, path) = attachment_store();
  let both = grants(&path, |_| true);
  assert_eq!(both.len(), 2);
  set_note_h_body(
    &path,
    super::fixture::attachment_body_blob(&[
      ("att-1", "public.image"),
      ("att-table", "com.apple.notes.table"),
      ("inline-tag", "com.apple.notes.inlinetextattachment.hashtag"),
    ]),
  );
  let note = scoped(&path, "get_note", json!({ "note_identifier": "note-h" }), &both).unwrap();
  assert_eq!(
    note["body"],
    "public.image com.apple.notes.table com.apple.notes.inlinetextattachment.hashtag"
  );
  assert!(note.get("attachments").is_none());
  for query in ["\"Beta Unique\"", "\"groceries\""] {
    let hits = scoped(&path, "search_notes", json!({ "query": query }), &both).unwrap();
    assert_eq!(identifiers(&hits), ["note-i"], "{query}");
  }
}

#[test]
fn gallery_page_belongs_to_the_note_of_its_gallery() {
  let (_dir, path) = attachment_store();
  let ids = archive(&path);
  sql(
    &path,
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZNOTE = NULL, ZOCRSUMMARY = 'lantern page' WHERE ZIDENTIFIER = 'att-page'",
  );
  let note = scoped(&path, "get_note", json!({ "note_identifier": "note-i" }), &ids).unwrap();
  let page = &note["attachments"][1]["pages"][0];
  assert_eq!(page["identifier"], "att-page");
  assert_eq!(page["text"], "lantern page");
  let hits = scoped(&path, "search_notes", json!({ "query": "lantern" }), &ids).unwrap();
  assert_eq!(identifiers(&hits), ["note-i"]);
  assert_eq!(hits[0]["matches"][0]["attachment_identifier"], "att-page");
}

#[test]
fn update_refuses_to_erase_hidden_content() {
  let _runner = super::osascript::set_runner_for_test(|_| Err(NotesError::new("notes_error", "stopped")));
  let get = json!({ "note_identifier": "note-h" });
  let update = json!({ "note_identifier": "note-h", "body": "changed" });
  let link = |url: &str| linked_body_blob(&[("Plan", url)]);
  let reference = |identifier: Option<&str>| {
    let run = AttributeRun {
      length: Some(1),
      attachment_info: Some(AttachmentInfo {
        attachment_identifier: identifier.map(str::to_string),
        type_uti: Some("public.image".to_string()),
      }),
      ..AttributeRun::default()
    };
    body_blob("\u{FFFC}".to_string(), vec![run])
  };
  let links = Some("hidden_links");
  let attachments = Some("unverified_attachments");
  let site = "[Plan](https://example.com/page)";
  for (case, blob, body, reason) in [
    ("note link", link("applenotes:note/hidden-target"), "Plan", links),
    ("attachment link", link("attachment:hidden-target"), "Plan", links),
    ("spaced link", link(" Attachment:hidden-target"), "Plan", links),
    ("broken link", link("attach\nment:hidden-target"), "Plan", links),
    ("web link", link("https://example.com/page"), site, None),
    ("no identifier", reference(None), "public.image", attachments),
    ("empty identifier", reference(Some("")), "public.image", attachments),
    ("blank identifier", reference(Some("  ")), "public.image", attachments),
    (
      "missing attachment",
      reference(Some("hidden-target")),
      "public.image",
      attachments,
    ),
    (
      "foreign attachment",
      reference(Some("att-1")),
      "public.image",
      attachments,
    ),
  ] {
    let (_db, path) = sample_store();
    let ids = parent(&path);
    set_note_h_body(&path, blob);

    let note = scoped(&path, "get_note", get.clone(), &ids).unwrap();
    assert_eq!(note["body"], body, "{case}");
    assert_eq!(note["body_update"]["reason"].as_str(), reason, "{case}");
    let refused = scoped(&path, "update_note", update.clone(), &ids).unwrap_err();
    // `notes_error` means the update got as far as the script, which this test stops.
    let code = if reason.is_some() {
      "body_would_drop_content"
    } else {
      "notes_error"
    };
    assert_eq!(refused.code, code, "{case}");
    for hidden in ["hidden-target", "att-1"] {
      assert!(!note.to_string().contains(hidden), "{case}");
      assert!(!refused.message.contains(hidden), "{case}");
    }

    let everything = call_with_store(&path, "get_note", &get).unwrap();
    assert!(everything.get("body_update").is_none(), "{case}");
    let stopped = call_with_store(&path, "update_note", &update).unwrap_err();
    assert_eq!(stopped.message, "stopped", "{case}");
  }
}

#[test]
fn warm_unrestricted_index_never_serves_a_selection() {
  let (_db, path) = sample_store();
  let ids = archive(&path);
  let query = json!({ "query": "\"Alpha Unique\"" });
  let everything = call_with_store(&path, "search_notes", &query).unwrap();
  assert_eq!(identifiers(&everything), ["note-h"]);
  let warm = cached_index_ptr(&path);
  assert!(warm.is_some());

  assert_eq!(scoped(&path, "search_notes", query.clone(), &ids).unwrap(), json!([]));
  assert_eq!(cached_index_ptr(&path), warm);

  sql(
    &path,
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZFOLDER = 3 WHERE ZIDENTIFIER = 'note-h'",
  );
  let hits = scoped(&path, "search_notes", query.clone(), &ids).unwrap();
  assert_eq!(identifiers(&hits), ["note-h"]);
  sql(
    &path,
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZFOLDER = 2 WHERE ZIDENTIFIER = 'note-h'",
  );
  assert_eq!(scoped(&path, "search_notes", query, &ids).unwrap(), json!([]));
}

#[test]
fn search_does_not_match_a_hidden_parent_name() {
  let (_db, path) = sample_store();
  let ids = archive(&path);
  let query = json!({ "query": "\"Notes/Archive\"" });
  let everything = call_with_store(&path, "search_notes", &query).unwrap();
  assert_eq!(identifiers(&everything), ["note-c", "note-d", "note-i"]);
  assert_eq!(scoped(&path, "search_notes", query, &ids).unwrap(), json!([]));
}

#[test]
fn search_window_ranks_like_search_without_its_limit() {
  let (_db, path) = sample_store();
  let ids = archive(&path);
  let public = call_with_store(&path, "search_notes", &json!({ "query": "archive", "limit": 100 })).unwrap();
  assert_eq!(public.as_array().unwrap().len(), 3);
  assert_eq!(search_window(&path, "archive", usize::MAX, None, Some).unwrap(), public);
  let first = search_window(&path, "archive", 1, None, Some).unwrap();
  assert_eq!(first.as_array().unwrap(), &public.as_array().unwrap()[..1]);
  let over_limit = call_with_store(&path, "search_notes", &json!({ "query": "archive", "limit": 101 }));
  assert_eq!(over_limit.unwrap_err().code, "notes_error");

  let selected = scoped(&path, "search_notes", json!({ "query": "archive" }), &ids).unwrap();
  assert_eq!(
    search_window(&path, "archive", 500, Some(&ids), Some).unwrap(),
    selected
  );
  assert_eq!(search_window(&path, "alpha", 500, Some(&ids), Some).unwrap(), json!([]));
}

#[test]
fn search_window_passes_the_public_limit() {
  let (_db, path) = sample_store();
  let ids = archive(&path);
  sql(
    &path,
    "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 101)
     INSERT INTO ZICCLOUDSYNCINGOBJECT (Z_PK, Z_ENT, ZIDENTIFIER, ZTITLE1, ZACCOUNT, ZFOLDER)
     SELECT 1000 + i, 3, 'many-' || i, 'Lantern ' || i, 1, 3 FROM n",
  );
  let public = scoped(&path, "search_notes", json!({ "query": "lantern", "limit": 100 }), &ids).unwrap();
  assert_eq!(public.as_array().unwrap().len(), 100);
  for folders in [None, Some(ids.as_slice())] {
    let window = search_window(&path, "lantern", 500, folders, Some).unwrap();
    assert_eq!(window.as_array().unwrap().len(), 101);
  }
}

#[test]
fn smart_folder_is_not_readable_from_a_selection() {
  let (_db, path) = sample_store();
  let ids = archive(&path);
  sql(
    &path,
    "ALTER TABLE ZICCLOUDSYNCINGOBJECT ADD COLUMN ZSMARTFOLDERQUERYJSON TEXT;
     UPDATE ZICCLOUDSYNCINGOBJECT SET ZSMARTFOLDERQUERYJSON = '{}' WHERE ZIDENTIFIER = 'fold-2'",
  );
  assert_eq!(scoped(&path, "list_folders", json!({}), &ids).unwrap(), json!([]));
  assert_eq!(scoped(&path, "list_notes", json!({}), &ids).unwrap(), json!([]));
}

#[test]
fn selection_refuses_operations_that_need_all_folders() {
  let (_db, path) = sample_store();
  let ids = archive(&path);
  for folders in [ids.as_slice(), &[]] {
    for operation in ["create_folder", "delete_folder", "delete_note"] {
      // Empty arguments: the refusal comes before the operation looks at them.
      let error = scoped(&path, operation, json!({}), folders).unwrap_err();
      assert_eq!(error.code, "capability_disabled", "{operation}");
    }
  }
}
