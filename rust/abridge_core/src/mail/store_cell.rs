//! One account's encrypted cache: a writer connection for the sync engine and write-through updates, and a reader
//! connection so tool reads never wait behind a sync batch (SQLCipher WAL). The server is the source of truth, so a
//! cache the key cannot open, or a corrupted one, is deleted and rebuilt instead of failing the server.
//!
//! Every method blocks; call it from a blocking thread. Lock order is writer, then reader.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

use abridge_mail_store::{DatabaseKey, Store, StoreError};

use super::error::MailError;

/// Why a cache call could not run.
#[derive(Debug)]
pub(crate) enum CacheError {
  /// The writer has not opened the cache yet (or is rebuilding it).
  Unavailable,
  Store(StoreError),
}

impl From<StoreError> for CacheError {
  fn from(error: StoreError) -> Self {
    Self::Store(error)
  }
}

impl CacheError {
  pub(crate) fn to_mail(&self) -> MailError {
    match self {
      Self::Unavailable => MailError::store_unavailable(),
      Self::Store(error) => MailError::store(error),
    }
  }

  /// Whether the cache file itself is unusable and should be rebuilt.
  pub(crate) fn needs_rebuild(&self) -> bool {
    matches!(self, Self::Store(error) if needs_rebuild(error))
  }
}

impl std::fmt::Display for CacheError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&self.to_mail().message)
  }
}

pub(crate) type CacheResult<T> = Result<T, CacheError>;

pub(crate) struct StoreCell {
  path: PathBuf,
  key: DatabaseKey,
  /// The account's own addresses, given to every writer the cell opens so threading never joins through them.
  owner: Vec<String>,
  writer: Mutex<Option<Store>>,
  reader: Mutex<Option<Store>>,
  ready: AtomicBool,
}

impl StoreCell {
  pub(crate) fn new(path: PathBuf, key: DatabaseKey, owner: Vec<String>) -> Self {
    Self {
      path,
      key,
      owner,
      writer: Mutex::new(None),
      reader: Mutex::new(None),
      ready: AtomicBool::new(false),
    }
  }

  /// Opens a writer connection and records the owner's addresses in it.
  fn open_writer(&self) -> Result<Store, StoreError> {
    let mut store = Store::open(&self.path, &self.key)?;
    store.set_owner_addresses(&self.owner)?;
    Ok(store)
  }

  /// Opens the writer, rebuilding an unreadable cache. Returns whether it was rebuilt.
  pub(crate) fn open(&self) -> CacheResult<bool> {
    let mut writer = lock(&self.writer);
    if writer.is_some() {
      return Ok(false);
    }
    let (store, rebuilt) = match self.open_writer() {
      Ok(store) => (store, false),
      Err(error) if needs_rebuild(&error) => {
        tracing::warn!(
          code = error.code(),
          "mail cache unreadable; rebuilding it from the server"
        );
        drop(lock(&self.reader).take());
        Store::destroy(&self.path)?;
        (self.open_writer()?, true)
      }
      Err(error) => return Err(error.into()),
    };
    *writer = Some(store);
    self.ready.store(true, Ordering::Release);
    Ok(rebuilt)
  }

  /// Deletes the cache files and opens an empty cache.
  pub(crate) fn rebuild(&self) -> CacheResult<()> {
    let mut writer = lock(&self.writer);
    let mut reader = lock(&self.reader);
    self.ready.store(false, Ordering::Release);
    writer.take();
    reader.take();
    Store::destroy(&self.path)?;
    *writer = Some(self.open_writer()?);
    self.ready.store(true, Ordering::Release);
    tracing::warn!("mail cache rebuilt; the next sync refills it from the server");
    Ok(())
  }

  /// Runs `f` on the writer connection.
  pub(crate) fn write<T>(&self, f: impl FnOnce(&mut Store) -> Result<T, StoreError>) -> CacheResult<T> {
    let mut writer = lock(&self.writer);
    let store = writer.as_mut().ok_or(CacheError::Unavailable)?;
    Ok(f(store)?)
  }

  /// Runs `f` on the reader connection, opening it once the writer has opened the cache.
  pub(crate) fn read<T>(&self, f: impl FnOnce(&Store) -> Result<T, StoreError>) -> CacheResult<T> {
    if !self.ready.load(Ordering::Acquire) {
      return Err(CacheError::Unavailable);
    }
    let mut reader = lock(&self.reader);
    if reader.is_none() {
      *reader = Some(Store::open(&self.path, &self.key)?);
    }
    let store = reader.as_ref().ok_or(CacheError::Unavailable)?;
    Ok(f(store)?)
  }

  /// Closes both connections (shutdown).
  pub(crate) fn close(&self) {
    self.ready.store(false, Ordering::Release);
    lock(&self.writer).take();
    lock(&self.reader).take();
  }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
  mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn needs_rebuild(error: &StoreError) -> bool {
  match error {
    StoreError::KeyRejected | StoreError::SchemaMismatch { .. } => true,
    StoreError::Database(rusqlite::Error::SqliteFailure(failure, _)) => matches!(
      failure.code,
      rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase
    ),
    _ => false,
  }
}
