#![cfg(feature = "cli")]

use std::process::Command;

use tempfile::tempdir;

#[test]
fn missing_card_does_not_fall_back_to_stdin() {
  let home = tempdir().unwrap();
  let output = Command::new(env!("CARGO_BIN_EXE_abridge-connect"))
    .env("HOME", home.path())
    .env_remove("ABRIDGE_INVITATION")
    .args(["pair", "--from-env", "grok"])
    .output()
    .unwrap();
  assert!(!output.status.success());
  assert!(output.stdout.is_empty());
  assert!(String::from_utf8_lossy(&output.stderr).contains("ABRIDGE_INVITATION"));
  assert!(!home.path().join(".abridge-connect/grok.key").exists());
}

#[test]
fn invalid_card_never_reaches_logs_or_storage() {
  let home = tempdir().unwrap();
  for value in ["private-test-marker".to_owned(), "private-test-marker".repeat(1024)] {
    let output = Command::new(env!("CARGO_BIN_EXE_abridge-connect"))
      .env("HOME", home.path())
      .env("ABRIDGE_INVITATION", value)
      .args(["pair", "--from-env", "grok"])
      .output()
      .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("invalid invitation"));
    assert!(!error.contains("private-test-marker"));
    let profiles = home.path().join(".abridge-connect");
    assert!(profiles.read_dir().unwrap().next().is_none());
  }
}

#[test]
fn stdio_never_pairs_from_a_saved_card() {
  let home = tempdir().unwrap();
  let output = Command::new(env!("CARGO_BIN_EXE_abridge-connect"))
    .env("HOME", home.path())
    .env("ABRIDGE_INVITATION", "private-test-marker")
    .args(["stdio", "grok"])
    .output()
    .unwrap();
  assert!(!output.status.success());
  assert!(output.stdout.is_empty());
  let error = String::from_utf8_lossy(&output.stderr);
  assert!(error.contains("profile"));
  assert!(!error.contains("private-test-marker"));
}
