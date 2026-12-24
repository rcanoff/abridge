//! A group can return to exactly the same membership after Messages purges the events. Issue a revision only
//! from Settings and forget it when the group changes. This is not a grant: each agent still has to hold the
//! resulting selection ID. Only current fingerprints and random revisions live here, never names or messages.

use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::{self, ErrorKind, Write};
use std::path::Path;

use super::{Conversation, GROUP_STYLE, MessagesError, conversations, selection_id, store};
use crate::private_dir::OpenDir;

const FILE: &str = "message-groups.json";
const MAX_BYTES: u64 = 16 * 1024 * 1024;
type Revisions = HashMap<String, [u8; 16]>;

/// Acquire the directory lock before the deferred SQLite transaction's first read, so an older observation
/// cannot overwrite a newer one. Each call opens its own handle; dropping it releases the lock.
pub(super) fn current(path: &Path, conn: &Connection, issue: bool) -> Result<Vec<Conversation>, MessagesError> {
  let unavailable = |_| MessagesError::new("messages_error", "ABridge couldn’t verify the selected conversations");
  let dir = locked_directory(path).map_err(unavailable)?;
  let mut chats = conversations(conn)?;
  reconcile(&dir, &mut chats, issue).map_err(unavailable)?;
  Ok(chats)
}

fn locked_directory(store: &Path) -> io::Result<OpenDir> {
  let home = store::home_of(store).ok_or(ErrorKind::InvalidInput)?;
  let support = home.join("Library/Application Support");
  std::fs::create_dir_all(&support)?;
  let app = if cfg!(debug_assertions) {
    "ABridge Debug"
  } else {
    "ABridge"
  };
  let dir = OpenDir::establish(&support.join(app))?;
  dir.lock()?;
  Ok(dir)
}

fn reconcile(dir: &OpenDir, chats: &mut Vec<Conversation>, issue: bool) -> io::Result<()> {
  let mut revisions: Revisions = match dir.read_file(FILE, MAX_BYTES) {
    Ok(bytes) => serde_json::from_slice(&bytes)?,
    Err(error) if error.kind() == ErrorKind::NotFound => HashMap::new(),
    Err(error) => return Err(error),
  };
  let live: HashSet<_> = chats
    .iter()
    .filter(|chat| chat.style == GROUP_STYLE)
    .map(|chat| chat.id.as_str())
    .collect();
  let before = revisions.len();
  revisions.retain(|id, _| live.contains(id.as_str()));
  let mut changed = revisions.len() != before;
  if issue {
    for id in live {
      if !revisions.contains_key(id) {
        let mut revision = [0; 16];
        getrandom::fill(&mut revision).map_err(|_| ErrorKind::Other)?;
        revisions.insert(id.to_owned(), revision);
        changed = true;
      }
    }
  }
  if changed {
    let bytes = serde_json::to_vec(&revisions)?;
    if bytes.len() as u64 > MAX_BYTES {
      return Err(ErrorKind::InvalidData.into());
    }
    dir.replace_contents(FILE, |file| file.write_all(&bytes))?;
  }
  chats.retain_mut(|chat| {
    if chat.style != GROUP_STYLE {
      return true;
    }
    let Some(revision) = revisions.get(&chat.id) else {
      return false;
    };
    chat.id = selection_id(Sha256::new().chain_update(&chat.id).chain_update(revision));
    true
  });
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::messages::fixture::sample_store;
  use crate::messages::settings_chats;
  use std::os::unix::fs::PermissionsExt;

  #[test]
  fn an_interrupted_replacement_preserves_every_previous_selection() {
    let store = sample_store();
    let original = settings_chats(&store.path).expect("current selections");
    let dir = locked_directory(&store.path).expect("directory");
    let path = dir.path().join(FILE);
    let permissions = std::fs::metadata(&path).unwrap().permissions();
    assert_eq!(permissions.mode() & 0o777, 0o600);
    let error = dir.replace_contents(FILE, |file| {
      file.write_all(b"{\"incomplete")?;
      Err(ErrorKind::StorageFull.into())
    });
    assert_eq!(error.unwrap_err().kind(), ErrorKind::StorageFull);
    drop(dir);
    let current = settings_chats(&store.path).expect("readable after interruption");
    assert_eq!(
      current.iter().map(|item| &item.id).collect::<Vec<_>>(),
      original.iter().map(|item| &item.id).collect::<Vec<_>>()
    );
  }
}
