use rusqlite::Connection;
use std::path::Path;

use super::super::{EntityRow, Snapshot, Source, fail_next_loads, foreign_key, is_busy, load, owner_note, row_by_pk};
use super::settings_folders;
use crate::notes::attachment_fixture::attachment_store;
use crate::notes::fixture::{add_recently_deleted, sample_store};

const NOTES: &str = "Personal / Notes";
const ARCHIVE: &str = "Personal / Notes / Archive";

fn edit(store: &Path, sql: &str) {
  Connection::open(store)
    .expect("fixture db")
    .execute_batch(sql)
    .expect("fixture edit");
}

fn titles(store: &Path) -> Vec<String> {
  settings_folders(store)
    .expect("folders")
    .into_iter()
    .map(|choice| choice.title)
    .collect()
}

fn folder_id(store: &Path, title: &str) -> String {
  settings_folders(store)
    .expect("folders")
    .into_iter()
    .find(|choice| choice.title == title)
    .expect("folder choice")
    .id
}

fn load_ids(store: &Path, ids: &[String]) -> Snapshot {
  Source {
    path: store,
    folders: Some(ids),
  }
  .load()
  .expect("scoped snapshot")
}

fn scoped(store: &Path, titles: &[&str]) -> Snapshot {
  let ids: Vec<String> = titles.iter().map(|title| folder_id(store, title)).collect();
  load_ids(store, &ids)
}

fn pks(rows: &[EntityRow]) -> Vec<i64> {
  rows.iter().map(|row| row.pk).collect()
}

fn body_pks(snap: &Snapshot) -> Vec<i64> {
  snap.note_data.iter().map(|row| row.pk).collect()
}

fn assert_nothing_shared(snap: &Snapshot) {
  for rows in [
    &snap.accounts,
    &snap.folders,
    &snap.notes,
    &snap.attachments,
    &snap.inline_attachments,
    &snap.media,
  ] {
    assert!(rows.is_empty(), "{rows:?}");
  }
  assert!(snap.note_data.is_empty());
  assert!(snap.restricted);
}

#[test]
fn choices_show_paths_and_opaque_stable_ids() {
  let (_db, store) = sample_store();
  assert_eq!(titles(&store), [NOTES, ARCHIVE]);
  let before = folder_id(&store, ARCHIVE);
  assert_ne!(before, folder_id(&store, NOTES));
  for private in ["fold-2", "acct-1", "Archive", "TEST-UUID"] {
    assert!(!before.contains(private));
  }

  edit(
    &store,
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZTITLE2 = 'Renamed', ZPARENT = NULL WHERE Z_PK = 3;",
  );
  assert_eq!(folder_id(&store, "Personal / Renamed"), before);

  edit(&store, "UPDATE Z_METADATA SET Z_UUID = 'OTHER-UUID';");
  assert_ne!(folder_id(&store, "Personal / Renamed"), before);
}

/// Reads settle on identifiers alone, so a missing name must not hide a folder they still share.
#[test]
fn unnamed_folders_stay_offered_and_readable() {
  for missing in ["NULL", "''", "' '"] {
    for (unnamed, title) in [
      ("1", "Unnamed account / Notes / Archive"),
      ("2", "Personal / Untitled folder / Archive"),
      ("3", "Personal / Notes / Untitled folder"),
      ("1, 2, 3", "Unnamed account / Untitled folder / Untitled folder"),
    ] {
      let (_db, store) = sample_store();
      let selected = [folder_id(&store, ARCHIVE)];

      edit(
        &store,
        &format!("UPDATE ZICCLOUDSYNCINGOBJECT SET ZNAME = {missing}, ZTITLE2 = {missing} WHERE Z_PK IN ({unnamed});"),
      );
      assert_eq!(folder_id(&store, title), selected[0], "{missing}, {unnamed}");
      let snap = load_ids(&store, &selected);
      assert_eq!(pks(&snap.folders), [3], "{missing}, {unnamed}");
      assert_eq!(pks(&snap.notes), [12, 13, 18], "{missing}, {unnamed}");

      edit(
        &store,
        "UPDATE ZICCLOUDSYNCINGOBJECT SET ZNAME = 'Personal' WHERE Z_PK = 1;
         UPDATE ZICCLOUDSYNCINGOBJECT SET ZTITLE2 = 'Notes' WHERE Z_PK = 2;
         UPDATE ZICCLOUDSYNCINGOBJECT SET ZTITLE2 = 'Archive' WHERE Z_PK = 3;",
      );
      assert_eq!(folder_id(&store, ARCHIVE), selected[0], "{missing}, {unnamed}");
    }
  }
}

#[test]
fn ineligible_folders_are_neither_offered_nor_readable() {
  for change in [
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZMARKEDFORDELETION = 1 WHERE Z_PK = 3;",
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZMARKEDFORDELETION = 1 WHERE Z_PK = 2;",
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZNEEDSINITIALFETCHFROMCLOUD = 1 WHERE Z_PK = 3;",
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZSMARTFOLDERQUERYJSON = '{}' WHERE Z_PK = 3;",
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZSMARTFOLDERQUERYJSON = '{}' WHERE Z_PK = 2;",
    "ALTER TABLE ZICCLOUDSYNCINGOBJECT ADD COLUMN ZSMARTFOLDERQUERYJSON1 TEXT;
     UPDATE ZICCLOUDSYNCINGOBJECT SET ZSMARTFOLDERQUERYJSON1 = '{}' WHERE Z_PK = 3;",
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZPARENT = 90 WHERE Z_PK = 3;",
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZPARENT = 999 WHERE Z_PK = 3;",
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZPARENT = 3 WHERE Z_PK = 2;",
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZIDENTIFIER = ' ' WHERE Z_PK = 3;",
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZIDENTIFIER = 'fold-2' WHERE Z_PK = 2;",
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZACCOUNT8 = 999 WHERE Z_PK = 3;",
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZACCOUNT = 1 WHERE Z_PK = 3;",
    "INSERT INTO ZICCLOUDSYNCINGOBJECT (Z_PK, Z_ENT, ZIDENTIFIER) VALUES (95, 1, 'acct-1');",
    "UPDATE Z_METADATA SET Z_UUID = NULL;",
  ] {
    let (_db, store) = sample_store();
    add_recently_deleted(&store);
    edit(
      &store,
      "ALTER TABLE ZICCLOUDSYNCINGOBJECT ADD COLUMN ZMARKEDFORDELETION INTEGER;
       ALTER TABLE ZICCLOUDSYNCINGOBJECT ADD COLUMN ZNEEDSINITIALFETCHFROMCLOUD INTEGER;
       ALTER TABLE ZICCLOUDSYNCINGOBJECT ADD COLUMN ZSMARTFOLDERQUERYJSON TEXT;",
    );
    assert_eq!(titles(&store), [NOTES, ARCHIVE], "Recently Deleted is not a choice");
    let archive = folder_id(&store, ARCHIVE);

    edit(&store, change);
    assert!(
      settings_folders(&store)
        .expect("folders")
        .iter()
        .all(|choice| choice.id != archive),
      "{change}"
    );
    assert_nothing_shared(&load_ids(&store, &[archive]));
  }
}

#[test]
fn same_path_in_two_accounts_stays_distinguishable() {
  let (_db, store) = sample_store();
  edit(
    &store,
    "INSERT INTO ZICCLOUDSYNCINGOBJECT (Z_PK, Z_ENT, ZIDENTIFIER, ZNAME) VALUES (80, 1, 'acct-2', 'Personal');
     INSERT INTO ZICCLOUDSYNCINGOBJECT (Z_PK, Z_ENT, ZIDENTIFIER, ZTITLE2, ZACCOUNT8)
       VALUES (81, 2, 'fold-3', 'Notes', 80);",
  );
  let choices = settings_folders(&store).expect("folders");
  let same: Vec<_> = choices
    .iter()
    .filter(|choice| choice.title.starts_with(NOTES) && !choice.title.contains("Archive"))
    .collect();
  assert_eq!(same.len(), 2);
  assert_ne!(same[0].id, same[1].id);
  assert_ne!(same[0].title, same[1].title);
}

/// Tools take the bare folder identifier, so one that two accounts use names no single folder.
#[test]
fn folder_identifier_shared_across_accounts_is_unavailable() {
  for account in ["80", "NULL"] {
    let (_db, store) = sample_store();
    let selected = [folder_id(&store, ARCHIVE)];
    assert_eq!(pks(&load_ids(&store, &selected).folders), [3]);

    edit(
      &store,
      &format!(
        "INSERT INTO ZICCLOUDSYNCINGOBJECT (Z_PK, Z_ENT, ZIDENTIFIER, ZNAME) VALUES (80, 1, 'acct-2', 'Work');
         INSERT INTO ZICCLOUDSYNCINGOBJECT (Z_PK, Z_ENT, ZIDENTIFIER, ZTITLE2, ZACCOUNT8)
           VALUES (81, 2, 'fold-2', 'Other', {account});"
      ),
    );
    assert_eq!(titles(&store), [NOTES], "{account}");
    assert_nothing_shared(&load_ids(&store, &selected));
  }
}

/// A row whose identifier columns disagree is no folder itself, but it still claims both values.
#[test]
fn conflicting_identifier_columns_still_claim_their_values() {
  for (first, second) in [("fold-2", "fold-9"), ("fold-9", "fold-2")] {
    let (_db, store) = sample_store();
    let selected = [folder_id(&store, ARCHIVE)];
    assert_eq!(pks(&load_ids(&store, &selected).folders), [3]);

    edit(
      &store,
      &format!(
        "ALTER TABLE ZICCLOUDSYNCINGOBJECT ADD COLUMN ZIDENTIFIER1 TEXT;
         INSERT INTO ZICCLOUDSYNCINGOBJECT (Z_PK, Z_ENT, ZIDENTIFIER, ZIDENTIFIER1, ZTITLE2, ZACCOUNT8)
           VALUES (81, 2, '{first}', '{second}', 'Other', 1);"
      ),
    );
    assert_eq!(titles(&store), [NOTES], "{first}, {second}");
    assert_nothing_shared(&load_ids(&store, &selected));
  }
}

#[test]
fn child_folder_does_not_share_its_parent() {
  let (_db, store) = sample_store();
  edit(
    &store,
    "ALTER TABLE ZICCLOUDSYNCINGOBJECT ADD COLUMN ZNESTEDTITLEFORSORTING TEXT;
     ALTER TABLE ZICCLOUDSYNCINGOBJECT ADD COLUMN ZACCOUNTNAMEFORACCOUNTLISTSORTING TEXT;
     UPDATE ZICCLOUDSYNCINGOBJECT SET ZTITLE2 = 'Hidden parent' WHERE Z_PK = 2;
     UPDATE ZICCLOUDSYNCINGOBJECT SET ZNESTEDTITLEFORSORTING = 'Hidden parent/Archive',
       ZACCOUNTNAMEFORACCOUNTLISTSORTING = 'Personal' WHERE Z_PK = 3;",
  );
  let snap = scoped(&store, &["Personal / Hidden parent / Archive"]);
  assert_eq!(pks(&snap.accounts), [1]);
  assert_eq!(pks(&snap.folders), [3]);
  assert_eq!(pks(&snap.notes), [12, 13, 18]);
  assert_eq!(pks(&snap.attachments), [40]);
  assert_eq!(pks(&snap.media), [30]);
  assert_eq!(body_pks(&snap), [1012, 1013, 1018]);
  let loaded = format!("{snap:?}");
  for hidden in [
    "Hidden parent",
    "Personal",
    "fold-1",
    "From suffix",
    "alpha snippet",
    "note-a",
  ] {
    assert!(!loaded.contains(hidden), "{hidden}");
  }
}

#[test]
fn parent_folder_does_not_share_its_child() {
  let (_db, store) = sample_store();
  let snap = scoped(&store, &[NOTES]);
  assert_eq!(pks(&snap.folders), [2]);
  assert_eq!(pks(&snap.notes), [10, 11, 14, 15, 16, 17, 19, 20]);
  assert_eq!(pks(&snap.attachments), [41]);
  assert!(snap.media.is_empty());
  let loaded = format!("{snap:?}");
  for hidden in ["Archive", "fold-2", "Encrypted", "Beta Unique", "pic.jpg"] {
    assert!(!loaded.contains(hidden), "{hidden}");
  }
}

#[test]
fn empty_and_stale_selections_match_nothing() {
  let (_db, store) = sample_store();
  assert_nothing_shared(&load_ids(&store, &[]));
  assert_nothing_shared(&load_ids(&store, &["fold-1".to_string(), NOTES.to_string()]));
}

#[test]
fn moved_note_follows_its_current_folder() {
  let (_db, store) = sample_store();
  edit(&store, "UPDATE ZICCLOUDSYNCINGOBJECT SET ZFOLDER = 2 WHERE Z_PK = 18;");
  let archive = scoped(&store, &[ARCHIVE]);
  assert_eq!(pks(&archive.notes), [12, 13]);
  assert!(archive.attachments.is_empty() && archive.media.is_empty());
  let notes = scoped(&store, &[NOTES]);
  assert!(pks(&notes.notes).contains(&18));
  assert_eq!(pks(&notes.media), [30]);
}

#[test]
fn nested_attachments_inherit_the_shared_note() {
  let (_dir, store) = attachment_store();
  edit(&store, "UPDATE ZICCLOUDSYNCINGOBJECT SET ZNOTE = NULL WHERE Z_PK = 42;");
  let archive = scoped(&store, &[ARCHIVE]);
  assert_eq!(pks(&archive.attachments), [40, 42, 43, 44, 45, 46, 47]);
  assert_eq!(pks(&archive.inline_attachments), [60]);
  assert_eq!(pks(&archive.media), [30, 31, 32]);
  let notes = scoped(&store, &[NOTES]);
  assert_eq!(pks(&notes.attachments), [41]);
  assert_eq!(pks(&notes.inline_attachments), [61]);
}

#[test]
fn deeply_nested_items_keep_their_settled_owner_and_raw_links() {
  let (_dir, store) = attachment_store();
  // Gallery 43 (note 18) > page 42 > page 48 > inline 62, and hidden attachment 41 (note 19) > page 49.
  edit(
    &store,
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZNOTE = NULL WHERE Z_PK = 42;
     INSERT INTO ZICCLOUDSYNCINGOBJECT (Z_PK, Z_ENT, ZIDENTIFIER, ZPARENTATTACHMENT)
       VALUES (48, 4, 'att-deep', 42), (49, 4, 'att-hidden', 41), (62, 6, 'inline-deep', 48);
     UPDATE ZICCLOUDSYNCINGOBJECT SET ZALTTEXT = 'peridotglass' WHERE Z_PK = 62;",
  );
  let archive = scoped(&store, &[ARCHIVE]);
  assert_eq!(pks(&archive.attachments), [40, 42, 43, 44, 45, 46, 47, 48]);
  assert_eq!(pks(&archive.inline_attachments), [60, 62]);
  for row in archive.attachments.iter().chain(&archive.inline_attachments) {
    assert_eq!(owner_note(&archive, row), Some(18), "{}", row.pk);
  }
  for (rows, pk, parent) in [
    (&archive.attachments, 42, 43),
    (&archive.attachments, 48, 42),
    (&archive.inline_attachments, 62, 48),
  ] {
    let row = row_by_pk(rows, pk).expect("nested row");
    assert_eq!(foreign_key(row, "note"), None, "{pk}");
    assert_eq!(foreign_key(row, "parentAttachment"), Some(parent), "{pk}");
  }

  let notes = scoped(&store, &[NOTES]);
  assert_eq!(pks(&notes.attachments), [41, 49]);
  for row in notes.attachments.iter().chain(&notes.inline_attachments) {
    assert_eq!(owner_note(&notes, row), Some(19), "{}", row.pk);
    assert_eq!(owner_note(&archive, row), None, "{}", row.pk);
  }

  let all = load(&store).expect("snapshot");
  assert!(all.attachment_owners.is_empty());
  let direct = row_by_pk(&all.attachments, 43).expect("gallery");
  assert_eq!(owner_note(&all, direct), Some(18));
  let nested = row_by_pk(&all.attachments, 48).expect("nested page");
  assert_eq!(owner_note(&all, nested), None);

  let search = |title| {
    let ids = [folder_id(&store, title)];
    let source = Source {
      path: &store,
      folders: Some(&ids),
    };
    crate::notes::search::search_notes(source, &serde_json::json!({"query": "peridotglass"})).unwrap()
  };
  let hits = search(ARCHIVE);
  assert_eq!(hits.as_array().unwrap().len(), 1);
  assert_eq!(
    hits[0]["identifier"].as_str(),
    super::text(row_by_pk(&archive.notes, 18).unwrap(), "identifier")
  );
  assert_eq!(search(NOTES), serde_json::json!([]));
  edit(&store, "UPDATE ZICCLOUDSYNCINGOBJECT SET ZNOTE = 19 WHERE Z_PK = 62");
  assert_eq!(search(ARCHIVE), serde_json::json!([]));
  assert_eq!(search(NOTES), serde_json::json!([]));
}

#[test]
fn matching_reverse_links_keep_the_note() {
  let (_dir, store) = attachment_store();
  edit(
    &store,
    "ALTER TABLE ZICCLOUDSYNCINGOBJECT ADD COLUMN ZATTACHMENT INTEGER;
     UPDATE ZICCLOUDSYNCINGOBJECT SET ZATTACHMENT = 40 WHERE Z_PK = 30;
     UPDATE ZICNOTEDATA SET ZNOTE = 18 WHERE Z_PK = 1018;",
  );
  let snap = scoped(&store, &[ARCHIVE]);
  assert_eq!(pks(&snap.notes), [12, 13, 18]);
  assert_eq!(pks(&snap.media), [30, 31, 32]);
}

/// Note 18 is in the selected folder and owns every attachment there. Each change makes one of its
/// objects unclear, so the note goes too: a body with a missing attachment could be overwritten.
#[test]
fn unclear_ownership_hides_the_note_and_its_objects() {
  for change in [
    // Shared with a note in the other folder.
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZNOTEDATA = 1018 WHERE Z_PK = 10;",
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZMEDIA = 30 WHERE Z_PK = 41;",
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZNOTE = 10 WHERE Z_PK = 42;",
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZPARENTATTACHMENT = 41 WHERE Z_PK = 60;",
    "UPDATE ZICNOTEDATA SET ZNOTE = 10 WHERE Z_PK = 1018;",
    "UPDATE ZICNOTEDATA SET ZNOTE = 18 WHERE Z_PK = 1010;",
    // An inherited relationship stored in a second column.
    "ALTER TABLE ZICCLOUDSYNCINGOBJECT ADD COLUMN ZNOTE1 INTEGER;
     UPDATE ZICCLOUDSYNCINGOBJECT SET ZNOTE1 = 10 WHERE Z_PK = 40;",
    "ALTER TABLE ZICCLOUDSYNCINGOBJECT ADD COLUMN ZMEDIA1 INTEGER;
     UPDATE ZICCLOUDSYNCINGOBJECT SET ZMEDIA1 = 32 WHERE Z_PK = 40;",
    "ALTER TABLE ZICCLOUDSYNCINGOBJECT ADD COLUMN ZATTACHMENT INTEGER;
     UPDATE ZICCLOUDSYNCINGOBJECT SET ZATTACHMENT = 41 WHERE Z_PK = 30;",
    // Media that names, or is named by, another attachment of the same note.
    "ALTER TABLE ZICCLOUDSYNCINGOBJECT ADD COLUMN ZATTACHMENT INTEGER;
     UPDATE ZICCLOUDSYNCINGOBJECT SET ZATTACHMENT = 44 WHERE Z_PK = 30;",
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZMEDIA = 30 WHERE Z_PK = 44;",
    // Dangling, cyclic, or pointing at the wrong kind of object.
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZNOTEDATA = 999 WHERE Z_PK = 18;",
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZMEDIA = 999 WHERE Z_PK = 40;",
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZMEDIA = 41 WHERE Z_PK = 40;",
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZPARENTATTACHMENT = 999 WHERE Z_PK = 42;",
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZPARENTATTACHMENT = 42 WHERE Z_PK = 43;",
    // An attachment that no note claims.
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZNOTE = NULL WHERE Z_PK = 43;",
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZNOTE = NULL WHERE Z_PK IN (42, 43);
     UPDATE ZICCLOUDSYNCINGOBJECT SET ZMEDIA = 30 WHERE Z_PK = 42;",
    // Identifiers that do not name one object.
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZIDENTIFIER = 'att-1' WHERE Z_PK = 41;",
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZIDENTIFIER = 'att-1' WHERE Z_PK = 60;",
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZIDENTIFIER = 'att-1' WHERE Z_PK = 61;",
    "ALTER TABLE ZICCLOUDSYNCINGOBJECT ADD COLUMN ZIDENTIFIER1 TEXT;
     UPDATE ZICCLOUDSYNCINGOBJECT SET ZIDENTIFIER1 = 'att-1' WHERE Z_PK = 61;",
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZIDENTIFIER = 'note-i' WHERE Z_PK = 10;",
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZIDENTIFIER = NULL WHERE Z_PK = 30;",
    // The note itself.
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZACCOUNT = 999 WHERE Z_PK = 18;",
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZACCOUNT8 = 1 WHERE Z_PK = 18;",
    "ALTER TABLE ZICCLOUDSYNCINGOBJECT ADD COLUMN ZFOLDER1 INTEGER;
     UPDATE ZICCLOUDSYNCINGOBJECT SET ZFOLDER1 = 2 WHERE Z_PK = 18;",
    "ALTER TABLE ZICCLOUDSYNCINGOBJECT ADD COLUMN ZMARKEDFORDELETION INTEGER;
     UPDATE ZICCLOUDSYNCINGOBJECT SET ZMARKEDFORDELETION = 1 WHERE Z_PK = 18;",
  ] {
    let (_dir, store) = attachment_store();
    edit(&store, change);
    let snap = scoped(&store, &[ARCHIVE]);
    assert_eq!(pks(&snap.notes), [12, 13], "{change}");
    assert_eq!(body_pks(&snap), [1012, 1013], "{change}");
    assert!(snap.attachments.is_empty(), "{change}");
    assert!(snap.inline_attachments.is_empty(), "{change}");
    assert!(snap.media.is_empty(), "{change}");
  }
}

#[test]
fn orphan_attachment_is_not_loaded() {
  let (_dir, store) = attachment_store();
  edit(&store, "UPDATE ZICCLOUDSYNCINGOBJECT SET ZNOTE = NULL WHERE Z_PK = 44;");
  let snap = scoped(&store, &[NOTES, ARCHIVE]);
  assert!(pks(&snap.notes).contains(&18));
  assert!(!pks(&snap.attachments).contains(&44));
}

#[test]
fn shared_media_does_not_give_an_orphan_attachment_an_owner() {
  let (_db, store) = sample_store();
  edit(
    &store,
    "UPDATE ZICCLOUDSYNCINGOBJECT SET ZNOTE = NULL, ZMEDIA = 30 WHERE Z_PK = 41;",
  );
  let snap = scoped(&store, &[NOTES, ARCHIVE]);
  assert!(snap.attachments.is_empty() && snap.media.is_empty());
  assert_eq!(pks(&snap.notes), [10, 11, 12, 13, 14, 15, 16, 17, 19, 20]);
  assert!(!body_pks(&snap).contains(&1018));
}

#[test]
fn unrestricted_source_loads_the_whole_store() {
  let (_dir, store) = attachment_store();
  let all = Source::all(&store).load().expect("snapshot");
  let direct = load(&store).expect("snapshot");
  assert!(!all.restricted);
  assert_eq!(pks(&all.folders), [2, 3]);
  assert_eq!(pks(&all.notes), pks(&direct.notes));
  assert_eq!(pks(&all.attachments), pks(&direct.attachments));
  assert_eq!(body_pks(&all), body_pks(&direct));
}

#[test]
fn scoped_load_reports_a_locked_store() {
  let (_db, store) = sample_store();
  let ids = [folder_id(&store, NOTES)];
  let source = Source {
    path: &store,
    folders: Some(&ids),
  };
  let _faults = fail_next_loads(1);
  assert!(is_busy(&source.load().expect_err("locked")));
  assert!(source.load().is_ok());
}
