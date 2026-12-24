//! Folder-scoped reads. Identifiers and relationship keys settle who owns what first; content is
//! then read by primary key, only for what the selected folders own. Anything unclear is left out.

use rusqlite::{Connection, params};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::Path;

use super::{EntityRow, Snapshot, SqlValue, entity_ids, note_data_row, read_snapshot, store_uuid, text, whole_i64};
use crate::AgentResourceChoice;
use crate::notes::attributes::attributes_for;
use crate::notes::columns::is_attribute_column;
use crate::notes::error::NotesError;
use crate::notes::rows::{keys_having, read_rows};
use crate::notes::write::TRASH_FOLDER_TYPE;

const OBJECTS: &str = "ZICCLOUDSYNCINGOBJECT";
const BODIES: &str = "ZICNOTEDATA";
const BY_KEY: &str = "WHERE Z_PK IN (SELECT value FROM json_each(?1)) ORDER BY Z_PK";
/// Folder attributes that repeat an account label or the names of parent folders.
const LABELS: [&str; 2] = ["accountNameForAccountListSorting", "nestedTitleForSorting"];

/// Folders Settings can offer, with the account and full path as a label for the local list.
pub(crate) fn settings_folders(path: &Path) -> Result<Vec<AgentResourceChoice>, NotesError> {
  read_snapshot(path, |conn| {
    let folders = live_folders(conn, &entity_ids(conn)?)?;
    let account_rows = by_key(
      conn,
      OBJECTS,
      &["name"],
      folders.values().map(|folder| folder.account).collect(),
    )?;
    let title_rows = by_key(conn, OBJECTS, &["title"], folders.keys().copied().collect())?;
    let accounts: HashMap<i64, &str> = account_rows
      .iter()
      .filter_map(|row| Some((row.pk, label(row, "name")?)))
      .collect();
    let titles: HashMap<i64, &str> = title_rows
      .iter()
      .filter_map(|row| Some((row.pk, label(row, "title")?)))
      .collect();

    let mut choices: Vec<AgentResourceChoice> = folders
      .iter()
      .filter_map(|(pk, folder)| {
        let mut names: Vec<&str> = path_to_root(&folders, *pk)?
          .iter()
          .map(|pk| titles.get(pk).copied().unwrap_or("Untitled folder"))
          .collect();
        names.push(accounts.get(&folder.account).copied().unwrap_or("Unnamed account"));
        names.reverse();
        Some(AgentResourceChoice {
          id: folder.id.clone(),
          title: names.join(" / "),
          supports_selected_send: false,
        })
      })
      .collect();
    let mut uses: HashMap<String, usize> = HashMap::new();
    for choice in &choices {
      *uses.entry(choice.title.clone()).or_default() += 1;
    }
    for choice in &mut choices {
      if uses.get(&choice.title).is_some_and(|count| *count > 1) {
        let mark = &choice.id[choice.id.len().saturating_sub(6)..];
        choice.title = format!("{} ({mark})", choice.title);
      }
    }
    choices.sort_by_cached_key(|choice| (choice.title.to_lowercase(), choice.id.clone()));
    Ok(choices)
  })
}

pub(super) fn load(path: &Path, selected: &[String]) -> Result<Snapshot, NotesError> {
  read_snapshot(path, |conn| {
    let ids = entity_ids(conn)?;
    let mut keys = live_folders(conn, &ids)?;
    keys.retain(|_, folder| selected.contains(&folder.id));
    let folders = content(conn, "ICFolder", &["account", "parent"], keys.keys().copied().collect())?;
    let account_of: HashMap<i64, i64> = folders
      .iter()
      .filter_map(|row| Some((row.pk, keys.get(&row.pk)?.account)))
      .collect();
    let owned = if account_of.is_empty() {
      Owned::default()
    } else {
      owned_by(conn, &ids, &account_of)?
    };
    Ok(Snapshot {
      restricted: true,
      uuid: store_uuid(conn)?,
      accounts: by_key(conn, OBJECTS, &["identifier"], account_of.values().copied().collect())?,
      folders,
      notes: content(conn, "ICNote", &["account", "folder", "noteData"], owned.notes)?,
      attachments: content(
        conn,
        "ICAttachment",
        &["note", "media", "mergeableData", "parentAttachment"],
        owned.attachments,
      )?,
      inline_attachments: content(
        conn,
        "ICInlineAttachment",
        &["note", "parentAttachment"],
        owned.inline_attachments,
      )?,
      attachment_owners: owned.attachment_owners,
      media: content(conn, "ICMedia", &[], owned.media)?,
      note_data: by_key(conn, BODIES, &["data", "cryptoTag"], owned.bodies)?
        .into_iter()
        .map(note_data_row)
        .collect(),
    })
  })
}

struct Folder {
  id: String,
  account: i64,
  parent: Option<i64>,
}

/// Folders with one clear identity, account, and chain of parents, none of them smart, deleted, or
/// still to be downloaded. Agents pass the bare identifier, so it must be unique across accounts,
/// counting folders that are left out here.
fn live_folders(conn: &Connection, ids: &HashMap<String, i64>) -> Result<HashMap<i64, Folder>, NotesError> {
  let Some(store) = store_uuid(conn)?.filter(|uuid| !uuid.trim().is_empty()) else {
    return Ok(HashMap::new());
  };
  let Some(&folder_ent) = ids.get("ICFolder") else {
    return Ok(HashMap::new());
  };
  let account_rows = keys(conn, ids, "ICAccount", &["identifier", "markedForDeletion"])?;
  let mut accounts = unique_identifiers(account_rows.iter());
  for row in &account_rows {
    if is_set(row, "markedForDeletion") {
      accounts.remove(&row.pk);
    }
  }
  let rows = keys(
    conn,
    ids,
    "ICFolder",
    &[
      "identifier",
      "account",
      "parent",
      "folderType",
      "markedForDeletion",
      "needsInitialFetchFromCloud",
    ],
  )?;
  let identifiers = unique_identifiers(rows.iter());
  let smart = keys_having(conn, OBJECTS, folder_ent, "smartFolderQueryJSON")?;
  let mut folders = HashMap::new();
  for row in &rows {
    let (Ok(Some(account)), Ok(parent)) = (single_key(row, "account"), single_key(row, "parent")) else {
      continue;
    };
    let (Some(account_identifier), Some(identifier)) = (accounts.get(&account), identifiers.get(&row.pk)) else {
      continue;
    };
    let trash = populated(row, "folderType").any(|value| matches!(value, SqlValue::Int(TRASH_FOLDER_TYPE)));
    if !trash
      && !smart.contains(&row.pk)
      && !is_set(row, "markedForDeletion")
      && !is_set(row, "needsInitialFetchFromCloud")
    {
      let id = folder_id(&store, account_identifier, identifier);
      folders.insert(row.pk, Folder { id, account, parent });
    }
  }
  let rooted: HashSet<i64> = folders
    .keys()
    .copied()
    .filter(|pk| path_to_root(&folders, *pk).is_some())
    .collect();
  folders.retain(|pk, _| rooted.contains(pk));
  Ok(folders)
}

/// The folder, then each parent up to the top level. `None` when a parent is missing, belongs to
/// another account, or repeats.
fn path_to_root(folders: &HashMap<i64, Folder>, pk: i64) -> Option<Vec<i64>> {
  let account = folders.get(&pk)?.account;
  let mut chain = Vec::new();
  let mut next = Some(pk);
  while let Some(pk) = next {
    let folder = folders.get(&pk)?;
    if folder.account != account || chain.contains(&pk) {
      return None;
    }
    chain.push(pk);
    next = folder.parent;
  }
  Some(chain)
}

/// Each part is prefixed with its length, so two different triples never hash the same bytes.
/// Saved grants hold this value: a change here needs a new version and drops every selection.
fn folder_id(store: &str, account: &str, folder: &str) -> String {
  let mut hash = Sha256::new();
  for part in ["abridge.notes.folder.v1", store, account, folder] {
    hash.update((part.len() as u64).to_be_bytes());
    hash.update(part.as_bytes());
  }
  format!("notes-folder-v1:{}", hex::encode(hash.finalize()))
}

#[derive(Default)]
struct Owned {
  notes: Vec<i64>,
  attachments: Vec<i64>,
  inline_attachments: Vec<i64>,
  /// Both kinds of attachment share one table, so their keys never collide.
  attachment_owners: HashMap<i64, i64>,
  media: Vec<i64>,
  bodies: Vec<i64>,
}

/// Live notes in the given folders (folder key to account key) and everything only they own.
fn owned_by(
  conn: &Connection,
  ids: &HashMap<String, i64>,
  account_of: &HashMap<i64, i64>,
) -> Result<Owned, NotesError> {
  let notes = keys(
    conn,
    ids,
    "ICNote",
    &["identifier", "account", "folder", "noteData", "markedForDeletion"],
  )?;
  let attachments = keys(
    conn,
    ids,
    "ICAttachment",
    &["identifier", "note", "media", "parentAttachment"],
  )?;
  let inline = keys(
    conn,
    ids,
    "ICInlineAttachment",
    &["identifier", "note", "parentAttachment"],
  )?;
  let media = keys(conn, ids, "ICMedia", &["identifier", "attachment"])?;
  let bodies = read_rows(conn, BODIES, &["note"], "ORDER BY Z_PK", params![])?;

  let mut groups = Groups::default();
  groups.add_identified(&notes, &unique_identifiers(notes.iter()), Node::Note);
  // A note body names either kind of attachment by the same bare identifier.
  let unique = unique_identifiers(attachments.iter().chain(&inline));
  groups.add_identified(&attachments, &unique, Node::Attachment);
  groups.add_identified(&inline, &unique, Node::Inline);
  groups.add_identified(&media, &unique_identifiers(media.iter()), Node::Media);
  // A body or media file belongs to the one row that names it. Naming an owner back is optional,
  // but it must be that same row.
  let body_owners = sole_owners(&notes, "noteData");
  for row in &bodies {
    groups.add(Node::Body(row.pk), !is_owned(row, "note", &body_owners));
  }
  let media_owners = sole_owners(&attachments, "media");

  // Parents first: until another relationship is linked, joining a group twice means a cycle.
  for row in &attachments {
    groups.link(Node::Attachment(row.pk), row, PARENT, Node::Attachment);
    if is_orphan(row) {
      groups.mark_unclear(Node::Attachment(row.pk));
    }
  }
  for row in &inline {
    groups.link(Node::Inline(row.pk), row, PARENT, Node::Attachment);
    groups.link(Node::Inline(row.pk), row, "note", Node::Note);
    if is_orphan(row) {
      groups.mark_unclear(Node::Inline(row.pk));
    }
  }
  for row in &attachments {
    groups.link(Node::Attachment(row.pk), row, "note", Node::Note);
    groups.link(Node::Attachment(row.pk), row, "media", Node::Media);
  }
  for row in &media {
    groups.link(Node::Media(row.pk), row, "attachment", Node::Attachment);
    if !is_owned(row, "attachment", &media_owners) {
      groups.mark_unclear(Node::Media(row.pk));
    }
  }
  for row in &notes {
    groups.link(Node::Note(row.pk), row, "noteData", Node::Body);
  }
  for row in &bodies {
    groups.link(Node::Body(row.pk), row, "note", Node::Note);
  }

  let shared: HashSet<i64> = notes
    .iter()
    .filter(|row| !is_set(row, "markedForDeletion"))
    .filter(|row| {
      let (Ok(Some(folder)), Ok(Some(account))) = (single_key(row, "folder"), single_key(row, "account")) else {
        return false;
      };
      account_of.get(&folder) == Some(&account)
    })
    .map(|row| row.pk)
    .collect();
  let mut owned = Owned::default();
  for (note, members) in groups.settle() {
    if !shared.contains(&note) {
      continue;
    }
    for member in members {
      match member {
        Node::Note(pk) => owned.notes.push(pk),
        Node::Attachment(pk) => {
          owned.attachments.push(pk);
          owned.attachment_owners.insert(pk, note);
        }
        Node::Inline(pk) => {
          owned.inline_attachments.push(pk);
          owned.attachment_owners.insert(pk, note);
        }
        Node::Media(pk) => owned.media.push(pk),
        Node::Body(pk) => owned.bodies.push(pk),
      }
    }
  }
  Ok(owned)
}

const PARENT: &str = "parentAttachment";

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Node {
  Note(i64),
  Attachment(i64),
  Inline(i64),
  Media(i64),
  Body(i64),
}

/// Objects joined by every relationship they claim, in either direction (a disjoint-set forest).
/// A group is usable only when it holds exactly one note and nothing unclear.
#[derive(Default)]
struct Groups {
  index: HashMap<Node, usize>,
  nodes: Vec<Node>,
  parents: Vec<usize>,
  unclear: Vec<bool>,
}

impl Groups {
  fn add(&mut self, node: Node, unclear: bool) {
    let at = self.nodes.len();
    self.index.insert(node, at);
    self.nodes.push(node);
    self.parents.push(at);
    self.unclear.push(unclear);
  }

  fn add_identified(&mut self, rows: &[EntityRow], unique: &HashMap<i64, &str>, node: fn(i64) -> Node) {
    for row in rows {
      self.add(node(row.pk), !unique.contains_key(&row.pk));
    }
  }

  fn mark_unclear(&mut self, node: Node) {
    if let Some(&at) = self.index.get(&node) {
      self.unclear[at] = true;
    }
  }

  /// Joins `from` to every target its columns name, so a conflict taints all the claimed owners.
  fn link(&mut self, from: Node, row: &EntityRow, relation: &str, to: fn(i64) -> Node) {
    let Some(&from) = self.index.get(&from) else {
      return;
    };
    for (position, value) in populated(row, relation).enumerate() {
      if position > 0 {
        self.unclear[from] = true;
      }
      let Some(&target) = whole_key(value).and_then(|pk| self.index.get(&to(pk))) else {
        self.unclear[from] = true;
        continue;
      };
      let (from_root, target_root) = (self.root(from), self.root(target));
      if from_root != target_root {
        self.parents[from_root] = target_root;
      } else if relation == PARENT {
        self.unclear[from] = true;
      }
    }
  }

  fn root(&mut self, mut at: usize) -> usize {
    while self.parents[at] != at {
      self.parents[at] = self.parents[self.parents[at]];
      at = self.parents[at];
    }
    at
  }

  /// Usable groups by their note's key. Members include the note.
  fn settle(mut self) -> HashMap<i64, Vec<Node>> {
    let mut groups: HashMap<usize, (Vec<i64>, bool, Vec<Node>)> = HashMap::new();
    for at in 0..self.nodes.len() {
      let root = self.root(at);
      let (notes, unclear, members) = groups.entry(root).or_default();
      *unclear |= self.unclear[at];
      members.push(self.nodes[at]);
      if let Node::Note(pk) = self.nodes[at] {
        notes.push(pk);
      }
    }
    groups
      .into_values()
      .filter_map(|(notes, unclear, members)| match notes.as_slice() {
        [note] if !unclear => Some((*note, members)),
        _ => None,
      })
      .collect()
  }
}

/// Identifiers and relationships of every row of one entity. Never ask for a name or text here.
fn keys(
  conn: &Connection,
  ids: &HashMap<String, i64>,
  entity: &str,
  names: &[&str],
) -> Result<Vec<EntityRow>, NotesError> {
  let Some(ent) = ids.get(entity) else {
    return Ok(Vec::new());
  };
  read_rows(conn, OBJECTS, names, "WHERE Z_ENT = ?1 ORDER BY Z_PK", params![ent])
}

fn content(conn: &Connection, entity: &str, extra: &[&str], pks: Vec<i64>) -> Result<Vec<EntityRow>, NotesError> {
  let names: Vec<&str> = attributes_for(entity)
    .iter()
    .map(|attribute| attribute.name)
    .filter(|name| !LABELS.contains(name))
    .chain(extra.iter().copied())
    .collect();
  by_key(conn, OBJECTS, &names, pks)
}

fn by_key(conn: &Connection, table: &str, names: &[&str], pks: Vec<i64>) -> Result<Vec<EntityRow>, NotesError> {
  if pks.is_empty() {
    return Ok(Vec::new());
  }
  read_rows(conn, table, names, BY_KEY, params![json!(pks).to_string()])
}

/// Row key to identifier, for rows with one identifier that no other row claims. A row whose
/// columns disagree has none of its own, but still claims each value it holds.
fn unique_identifiers<'a>(rows: impl Iterator<Item = &'a EntityRow> + Clone) -> HashMap<i64, &'a str> {
  // The one row claiming each identifier, or `None` when several do.
  let mut claims: HashMap<&str, Option<i64>> = HashMap::new();
  for row in rows.clone() {
    for value in populated(row, "identifier") {
      let SqlValue::Text(identifier) = value else {
        continue;
      };
      let claim = claims.entry(identifier).or_insert(Some(row.pk));
      if *claim != Some(row.pk) {
        *claim = None;
      }
    }
  }
  rows
    .filter_map(|row| Some((row.pk, label(row, "identifier")?)))
    .filter(|(pk, identifier)| claims.get(identifier) == Some(&Some(*pk)))
    .collect()
}

/// Every value of an attribute. `store::non_null` reports a conflict between columns as absent.
fn populated<'a>(row: &'a EntityRow, attribute: &'a str) -> impl Iterator<Item = &'a SqlValue> {
  row
    .values
    .iter()
    .filter(move |(column, _)| is_attribute_column(column, attribute))
    .map(|(_, value)| value)
}

fn named<'a>(row: &'a EntityRow, relation: &'a str) -> impl Iterator<Item = i64> {
  populated(row, relation).filter_map(whole_key)
}

/// Each key that `relation` names, to the row naming it, or to `None` when several rows do.
fn sole_owners(rows: &[EntityRow], relation: &str) -> HashMap<i64, Option<i64>> {
  let mut owners = HashMap::new();
  for row in rows {
    for target in named(row, relation) {
      owners
        .entry(target)
        .and_modify(|owner| *owner = None)
        .or_insert(Some(row.pk));
    }
  }
  owners
}

fn is_owned(row: &EntityRow, reverse: &str, owners: &HashMap<i64, Option<i64>>) -> bool {
  matches!(owners.get(&row.pk), Some(Some(owner)) if named(row, reverse).all(|pk| pk == *owner))
}

struct Unclear;

fn single_key(row: &EntityRow, relation: &str) -> Result<Option<i64>, Unclear> {
  let mut values = populated(row, relation);
  match (values.next(), values.next()) {
    (None, _) => Ok(None),
    (Some(value), None) => whole_key(value).map(Some).ok_or(Unclear),
    _ => Err(Unclear),
  }
}

fn whole_key(value: &SqlValue) -> Option<i64> {
  match value {
    SqlValue::Int(value) => Some(*value),
    SqlValue::Real(value) => whole_i64(*value),
    _ => None,
  }
}

fn is_set(row: &EntityRow, attribute: &str) -> bool {
  populated(row, attribute).any(|value| !matches!(value, SqlValue::Int(0)))
}

/// Names neither a note nor a parent. Media it shares with another attachment proves no owner.
fn is_orphan(row: &EntityRow) -> bool {
  ["note", PARENT]
    .iter()
    .all(|relation| populated(row, relation).next().is_none())
}

fn label<'a>(row: &'a EntityRow, attribute: &str) -> Option<&'a str> {
  text(row, attribute).filter(|value| !value.trim().is_empty())
}

#[cfg(test)]
mod tests;
