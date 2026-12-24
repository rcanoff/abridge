//! Group membership can revert after Messages purges the events. Settings issues a revision; any snapshot can
//! retire it. Each empty marker is independent: retirement needs no free space to rewrite the other selections.
//! Its name holds only the current fingerprint and a random revision, never names, handles or message content.

use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::super::shape::ChatInfo;
use super::{Conversation, GROUP_STYLE, MessagesError, conversations, selection_id, store};
use crate::private_dir::OpenDir;

fn directory(store: &Path) -> io::Result<PathBuf> {
  let home = store::home_of(store).ok_or(ErrorKind::InvalidInput)?;
  let app = if cfg!(debug_assertions) {
    "ABridge Debug"
  } else {
    "ABridge"
  };
  Ok(
    home
      .join("Library/Application Support")
      .join(app)
      .join("message-groups"),
  )
}

/// Acquire before the first SQLite read: a stale snapshot cannot invalidate a newer revision.
fn lock(path: &Path, deadline: Option<Instant>) -> io::Result<OpenDir> {
  let dir = OpenDir::establish(path)?;
  let until = deadline.unwrap_or_else(|| Instant::now() + Duration::from_millis(500));
  loop {
    match dir.try_lock() {
      Ok(()) => return Ok(dir),
      Err(err) if err.kind() == ErrorKind::WouldBlock && Instant::now() < until => {
        std::thread::sleep(
          until
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis(5)),
        );
      }
      Err(err) => return Err(err),
    }
  }
}

#[cfg(test)]
pub(in crate::messages) fn hold_markers(store: &Path) -> OpenDir {
  lock(&directory(store).unwrap(), None).unwrap()
}

fn unavailable(_: io::Error) -> MessagesError {
  MessagesError::new("messages_error", "ABridge couldn’t verify the selected conversations")
}

/// Unrestricted agents never issue selections. Without active group markers, skip catalog construction entirely.
pub(in crate::messages) fn observe(
  path: &Path,
  conn: &Connection,
  deadline: Option<Instant>,
) -> Result<(), MessagesError> {
  let root = directory(path).map_err(unavailable)?;
  if !root.try_exists().map_err(unavailable)? {
    return Ok(());
  }
  let dir = lock(&root, deadline).map_err(unavailable)?;
  let names = dir.markers().map_err(unavailable)?;
  if names.iter().any(|name| name.starts_with("chat-v1-")) {
    reconcile(&dir, &conversations(conn)?, names);
  }
  Ok(())
}

fn catalog_dir(root: &Path, issue: bool, deadline: Option<Instant>) -> io::Result<Option<OpenDir>> {
  if !root.try_exists()? {
    if !issue {
      return Ok(None);
    }
    let app = root.parent().expect("group directory has an application parent");
    let setup = std::fs::create_dir_all(app.parent().expect("Application Support"))
      .and_then(|()| OpenDir::establish(app))
      .and_then(|_| lock(root, deadline));
    return match setup {
      Ok(dir) => Ok(Some(dir)),
      Err(_) if !root.try_exists()? => Ok(None),
      Err(error) => Err(error),
    };
  }
  lock(root, deadline).map(Some)
}

pub(super) fn current(
  path: &Path,
  conn: &Connection,
  issue: bool,
  deadline: Option<Instant>,
) -> Result<Vec<Conversation>, MessagesError> {
  let root = directory(path).map_err(unavailable)?;
  let Some(dir) = catalog_dir(&root, issue, deadline).map_err(unavailable)? else {
    // The marker directory may be lost independently of the direct chats and saved agent selections.
    let mut chats = conversations(conn)?;
    chats.retain(|chat| chat.style != GROUP_STYLE);
    return Ok(chats);
  };
  let mut chats = conversations(conn)?;
  let names = dir.markers().map_err(unavailable)?;
  let mut revisions = reconcile(&dir, &chats, names);
  chats.retain_mut(|chat| {
    if chat.style != GROUP_STYLE {
      return true;
    }
    // Issuance can fail independently for one group, e.g. on a full disk. Omit only that group.
    let marker = revisions
      .remove(&chat.id)
      .or_else(|| if issue { create(&dir, &chat.id).ok() } else { None });
    let Some(marker) = marker else { return false };
    chat.id = selection_id(Sha256::new().chain_update(marker));
    true
  });
  Ok(chats)
}

/// Capture the specific revision before a checked send. Never hold the lock over a call into Messages:
/// an old script result must not retire a freshly reselected group.
pub(in crate::messages) fn group_before_dispatch(
  path: &Path,
  expected: &ChatInfo,
  selected: Option<&[String]>,
) -> Result<Option<String>, MessagesError> {
  let root = directory(path).map_err(unavailable)?;
  let Some(dir) = catalog_dir(&root, false, None).map_err(unavailable)? else {
    return Ok(None);
  };
  let names = dir.markers().map_err(unavailable)?;
  if names.is_empty() {
    return Ok(None);
  }
  let chats = store::with_read_transaction(path, false, conversations)?;
  let mut revisions = reconcile(&dir, &chats, names);
  let Some(chat) = chats.iter().find(|chat| {
    chat.rowid == expected.rowid
      && chat.guid == expected.guid
      && chat.style == GROUP_STYLE
      && expected.service.as_ref() == Some(&chat.service)
      && expected.participants.len() == chat.handles.len()
      && expected.participants.iter().all(|who| chat.handles.contains(who))
  }) else {
    return Ok(None);
  };
  let Some(marker) = revisions.remove(&chat.id) else {
    return Ok(None);
  };
  if let Some(ids) = selected
    && !ids.contains(&selection_id(Sha256::new().chain_update(&marker)))
  {
    return Ok(None);
  }
  Ok(Some(marker))
}

pub(in crate::messages) fn retire_live(store: &Path, name: String) {
  // An exact revision is never reused. If another reader holds the catalog lock, the old marker
  // can still be atomically removed without changing that reader's other selections.
  let dir = directory(store).and_then(|path| lock(&path, None).or_else(|_| OpenDir::establish(&path)));
  retire(dir.as_ref().ok(), name);
}

fn create(dir: &OpenDir, id: &str) -> io::Result<String> {
  let mut nonce = [0; 16];
  getrandom::fill(&mut nonce).map_err(|_| ErrorKind::Other)?;
  let name = format!("{id}.{:032x}", u128::from_le_bytes(nonce));
  dir.create_marker(&name)?;
  Ok(name)
}

/// If the volume rejects both removal and quarantine, never accept that revision while waiting for recovery.
/// A separate marker protects each group, so even this case cannot disable a sibling or a direct chat.
static PENDING: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn retire(dir: Option<&OpenDir>, name: String) {
  if dir.is_none_or(|dir| dir.retire_marker(&name).is_err()) {
    let mut pending = PENDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if !pending.contains(&name) {
      pending.push(name);
    }
  }
}

/// Retire before issuing, even when allocating the new revision will fail. Never admit an ambiguous marker.
fn reconcile(dir: &OpenDir, chats: &[Conversation], names: Vec<String>) -> HashMap<String, String> {
  let live: HashSet<_> = chats
    .iter()
    .filter(|chat| chat.style == GROUP_STYLE)
    .map(|chat| chat.id.as_str())
    .collect();
  let mut revisions: HashMap<String, String> = HashMap::new();
  let mut pending = PENDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
  let mut stale = Vec::new();
  for name in names {
    let Some((id, revision)) = name.split_once('.') else {
      continue;
    };
    if !id.starts_with("chat-v1-") || revision.len() != 32 || !revision.bytes().all(|byte| byte.is_ascii_hexdigit()) {
      continue;
    }
    if let Some(index) = pending.iter().position(|old| old == &name) {
      stale.push(pending.swap_remove(index));
    } else if !live.contains(id) {
      stale.push(name);
    } else if let Some(previous) = revisions.get_mut(id) {
      if !previous.is_empty() {
        stale.push(std::mem::take(previous));
      }
      stale.push(name);
    } else {
      revisions.insert(id.to_owned(), name);
    }
  }
  drop(pending);
  for name in stale {
    retire(Some(dir), name);
  }
  revisions.retain(|_, name| !name.is_empty());
  revisions
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::messages::{fixture::sample_store, settings_chats};
  use std::os::unix::fs::PermissionsExt;

  #[test]
  fn an_observed_change_is_durable_even_while_the_catalog_is_locked() {
    let store = sample_store();
    settings_chats(&store.path).unwrap();
    let dir = hold_markers(&store.path);
    let old = dir.markers().unwrap().pop().unwrap();
    retire_live(&store.path, old.clone());
    drop(dir);
    assert!(!hold_markers(&store.path).markers().unwrap().contains(&old));
  }

  #[test]
  fn marker_loss_changes_only_the_missing_revision() {
    let store = sample_store();
    let before = settings_chats(&store.path).unwrap();
    let root = directory(&store.path).unwrap();
    let dir = hold_markers(&store.path);
    let markers = dir.markers().unwrap();
    let name = &markers[0];
    let metadata = std::fs::metadata(root.join(name)).unwrap();
    assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
    assert_eq!(metadata.len(), 0);
    dir.retire_marker(name).unwrap();
    drop(dir);
    let after = settings_chats(&store.path).unwrap();
    assert_eq!(before.len(), after.len());
    assert_eq!(
      before
        .iter()
        .filter(|chat| !after.iter().any(|new| new.id == chat.id))
        .count(),
      1
    );
  }

  #[test]
  fn failed_unlink_quarantines_only_the_changed_group_before_reopening() {
    use crate::messages::fixture::{DIRECT, JORDAN};
    use crate::private_dir::FAIL_MARKER_UNLINK;
    let store = sample_store();
    let grant = |title: &str| {
      settings_chats(&store.path)
        .unwrap()
        .into_iter()
        .find(|c| c.title.starts_with(title))
        .unwrap()
        .id
    };
    let old = grant("Trip Crew");
    let direct = grant(JORDAN);
    let visible = |id: &str| {
      store::with_scoped_snapshot(&store.path, Some(&[id.to_owned()]), |conn| {
        let mut stmt = conn.prepare("SELECT guid FROM chat")?;
        Ok(
          stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?,
        )
      })
      .unwrap()
    };
    store
      .connection()
      .execute("INSERT INTO chat_handle_join (chat_id,handle_id) VALUES (2,3)", [])
      .unwrap();
    FAIL_MARKER_UNLINK.set(true);
    assert_eq!(visible(&direct), [DIRECT]);
    assert!(!FAIL_MARKER_UNLINK.take());
    assert!(directory(&store.path).unwrap().join(".retired").is_file());
    store
      .connection()
      .execute("DELETE FROM chat_handle_join WHERE chat_id=2 AND handle_id=3", [])
      .unwrap();
    assert!(visible(&old).is_empty());
    assert_ne!(grant("Trip Crew"), old);
    assert!(visible(&old).is_empty());
    assert_eq!(visible(&direct), [DIRECT]);
  }

  #[test]
  fn direct_choices_remain_available_when_group_storage_cannot_be_created() {
    use crate::messages::fixture::JORDAN;
    use crate::private_dir::READ_ONLY_MARKERS;
    let store = sample_store();
    let root = directory(&store.path).unwrap();
    std::fs::create_dir_all(root.parent().unwrap()).unwrap();
    OpenDir::establish(root.parent().unwrap()).unwrap();
    READ_ONLY_MARKERS.set(true);
    let result = settings_chats(&store.path);
    READ_ONLY_MARKERS.set(false);
    let direct = result.unwrap();
    assert!(!root.exists());
    assert!(direct.iter().any(|chat| chat.title.starts_with(JORDAN)));
    assert!(!direct.iter().any(|chat| chat.title.starts_with("Trip Crew")));
    let recovered = settings_chats(&store.path).unwrap();
    assert!(recovered.iter().any(|chat| chat.title.starts_with("Trip Crew")));
    assert!(direct.iter().all(|chat| recovered.iter().any(|new| new.id == chat.id)));
  }

  #[test]
  fn read_only_storage_preserves_siblings_and_denies_the_restored_group_through_recovery() {
    use crate::messages::fixture::{DIRECT, JORDAN};
    use crate::private_dir::READ_ONLY_MARKERS;
    let store = sample_store();
    let conn = store.connection();
    conn
      .execute_batch(
        "INSERT INTO chat(ROWID, guid, style, service_name, display_name, chat_identifier)
       VALUES(99, 'iMessage;+;chat99', 43, 'iMessage', 'Studio', 'chat99');
       INSERT INTO chat_handle_join(chat_id, handle_id) VALUES(99,1), (99,2);",
      )
      .unwrap();
    let grants = settings_chats(&store.path).unwrap();
    let id = |title: &str| &grants.iter().find(|c| c.title.starts_with(title)).unwrap().id;
    let group = id("Trip Crew");
    let direct = id(JORDAN);
    let sibling = id("Studio");
    let visible = |id: &String| {
      store::with_scoped_snapshot(&store.path, Some(std::slice::from_ref(id)), |db| {
        let mut stmt = db.prepare("SELECT guid FROM chat")?;
        Ok(
          stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?,
        )
      })
      .unwrap()
    };
    conn
      .execute("INSERT INTO chat_handle_join(chat_id,handle_id) VALUES (2,3)", [])
      .unwrap();
    READ_ONLY_MARKERS.set(true);
    assert_eq!(visible(direct), [DIRECT]);
    assert_eq!(visible(sibling), ["iMessage;+;chat99"]);
    assert!(visible(group).is_empty());
    let catalog = settings_chats(&store.path).unwrap();
    assert!(catalog.iter().any(|choice| &choice.id == direct));
    assert!(catalog.iter().any(|choice| &choice.id == sibling));
    assert!(!catalog.iter().any(|choice| choice.title.starts_with("Trip Crew")));
    conn
      .execute("DELETE FROM chat_handle_join WHERE chat_id=2 AND handle_id=3", [])
      .unwrap();
    assert!(visible(group).is_empty());
    READ_ONLY_MARKERS.set(false);
    assert!(visible(group).is_empty());
    let renewed = settings_chats(&store.path).unwrap();
    assert!(
      renewed
        .iter()
        .any(|choice| choice.title.starts_with("Trip Crew") && &choice.id != group)
    );
    assert!(visible(group).is_empty());
    assert_eq!(visible(sibling), ["iMessage;+;chat99"]);
    assert_eq!(visible(direct), [DIRECT]);
  }
}
