#![cfg(feature = "cli")]

use std::process::Command;

use tempfile::tempdir;

#[test]
fn missing_default_card_does_not_fall_back_to_stdin_or_a_named_field() {
  for default in [None, Some("")] {
    let home = tempdir().unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_abridge-connect"));
    command
      .env("HOME", home.path())
      .env_remove("ABRIDGE_INVITATION")
      .env("ABRIDGE_INVITATION_FRESH", "unused-test-marker")
      .args(["pair", "--from-env", "grok"]);
    if let Some(value) = default {
      command.env("ABRIDGE_INVITATION", value);
    }
    let output = command.output().unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("provide ABRIDGE_INVITATION"));
    assert!(!error.contains("unused-test-marker"));
    assert!(!home.path().join(".abridge-connect/grok.key").exists());
  }
}

#[test]
fn named_card_reads_only_the_requested_field() {
  for suffix in ["A", "FRESH123", "A2345678901234567890123456789012"] {
    let field = format!("ABRIDGE_INVITATION_{suffix}");
    for selected in [None, Some(""), Some("private-test-marker")] {
      let home = tempdir().unwrap();
      let mut command = Command::new(env!("CARGO_BIN_EXE_abridge-connect"));
      command
        .env("HOME", home.path())
        .env("ABRIDGE_INVITATION", "unused-test-marker")
        .env_remove(&field)
        .args(["pair", &format!("--from-env={field}"), "work"]);
      if let Some(value) = selected {
        command.env(&field, value);
      }
      let output = command.output().unwrap();
      assert!(!output.status.success());
      assert!(output.stdout.is_empty());
      let error = String::from_utf8_lossy(&output.stderr);
      if selected.is_none_or(str::is_empty) {
        assert!(error.contains("missing or empty"));
      } else {
        assert!(error.contains("invalid invitation"));
      }
      assert!(!error.contains("ABRIDGE_INVITATION"));
      assert!(!error.contains("test-marker"));
      assert!(!home.path().join(".abridge-connect/work.key").exists());
    }
  }
}

#[test]
fn named_card_rejects_non_invitation_names_without_echoing_them() {
  for field in [
    "",
    "OTHER_FIELD",
    "ABRIDGE_INVITATION",
    "ABRIDGE_INVITATION_",
    "ABRIDGE_INVITATION_lower",
    "ABRIDGE_INVITATION_Å",
    "ABRIDGE_INVITATION_X_Y",
    "ABRIDGE_INVITATION_FRESH=private-test-marker",
    "ABRIDGE_INVITATION_A23456789012345678901234567890123",
  ] {
    let home = tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_abridge-connect"))
      .env("HOME", home.path())
      .env("OTHER_FIELD", "private-test-marker")
      .args(["pair", &format!("--from-env={field}"), "work"])
      .output()
      .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("usage:"));
    assert!(!error.contains("OTHER_FIELD") && !error.contains("test-marker"));
    assert!(!home.path().join(".abridge-connect/work.key").exists());
  }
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
    .env("ABRIDGE_INVITATION_FRESH", "private-test-marker")
    .args(["stdio", "grok"])
    .output()
    .unwrap();
  assert!(!output.status.success());
  assert!(output.stdout.is_empty());
  let error = String::from_utf8_lossy(&output.stderr);
  assert!(error.contains("profile"));
  assert!(!error.contains("private-test-marker"));
}
