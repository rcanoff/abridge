use std::fs::{self, Permissions};
use std::os::unix::fs::{PermissionsExt, symlink};

use tempfile::tempdir;

use super::*;

#[test]
fn keeps_credentials_inside_a_private_directory() {
  let home = tempdir().unwrap();
  for name in ["", ".", "..", "../escape", "/tmp/key", "nested/key", "--help", "a\nb"] {
    assert!(Profile::at(home.path(), name).is_err());
  }
  let dir = home.path().join(".abridge-connect");
  let other = tempdir().unwrap();
  symlink(other.path(), &dir).unwrap();
  assert!(Profile::at(home.path(), "default").is_err());
  fs::remove_file(&dir).unwrap();
  fs::create_dir(&dir).unwrap();
  fs::set_permissions(&dir, Permissions::from_mode(0o755)).unwrap();
  assert!(Profile::at(home.path(), "default").is_err());
}

#[test]
fn never_clobbers_or_removes_another_profile() {
  let home = tempdir().unwrap();
  let profile = Profile::at(home.path(), "work").unwrap();
  profile.ensure_new().unwrap();
  let path = home.path().join(".abridge-connect/work.key");
  let identity = Identity::generate();
  let pending = profile.save(&identity, b"provisional").unwrap();
  assert!(matches!(profile.save(&identity, b"concurrent"), Err(Error::Busy)));
  fs::write(&path, b"other").unwrap();
  assert!(matches!(pending.confirm(), Err(Error::Exists)));
  assert!(matches!(profile.ensure_new(), Err(Error::Exists)));
  assert!(matches!(profile.save(&identity, b"replacement"), Err(Error::Exists)));
  assert_eq!(fs::read(path).unwrap(), b"other");
}

#[test]
fn interrupted_save_is_inert_and_recoverable_and_connections_are_exclusive() {
  let home = tempdir().unwrap();
  let profile = Profile::at(home.path(), "work").unwrap();
  let path = home.path().join(".abridge-connect/.work.pending");
  fs::write(&path, [7; 128]).unwrap();
  fs::set_permissions(&path, Permissions::from_mode(0o600)).unwrap();
  assert!(profile.load().is_err());
  let address = crate::tests::permanent();
  let identity = Identity::generate();
  profile.save(&identity, address.as_bytes()).unwrap().confirm().unwrap();
  assert!(!path.exists());
  let (loaded, _, lease) = profile.load().unwrap();
  assert_eq!(loaded.public_key(), identity.public_key());
  assert!(matches!(profile.load(), Err(Error::Busy)));
  drop(lease);
  assert_eq!(profile.load().unwrap().0.public_key(), identity.public_key());
}

#[test]
fn refuses_insecure_or_corrupt_credentials() {
  let home = tempdir().unwrap();
  let profile = Profile::at(home.path(), "work").unwrap();
  let path = home.path().join(".abridge-connect/work.key");
  let other = home.path().join("elsewhere");
  let address = crate::tests::permanent();
  let pending = profile.save(&Identity::generate(), address.as_bytes()).unwrap();
  assert!(profile.load().is_err());
  pending.confirm().unwrap();
  fs::set_permissions(&path, Permissions::from_mode(0o644)).unwrap();
  assert!(profile.load().is_err());
  fs::set_permissions(&path, Permissions::from_mode(0o600)).unwrap();
  fs::rename(&path, &other).unwrap();
  symlink(&other, &path).unwrap();
  assert!(profile.load().is_err());
  assert!(matches!(profile.ensure_new(), Err(Error::Exists)));
  fs::remove_file(&path).unwrap();
  fs::hard_link(&other, &path).unwrap();
  assert!(profile.load().is_err());
  fs::remove_file(other).unwrap();
  fs::write(&path, [1; 16]).unwrap();
  assert!(profile.load().is_err());
  fs::write(path, [1; 32 + MAX_ADDRESS + 1]).unwrap();
  assert!(profile.load().is_err());
}
