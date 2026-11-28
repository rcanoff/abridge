//! Runs a fixed JXA script through `/usr/bin/osascript` with a timeout. The script is the `-e` argument; user input
//! travels only as `input` on stdin. Providers map the outcome to their own errors.

use std::io::{ErrorKind, Read, Write};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const EXIT_POLL_STEP: Duration = Duration::from_millis(50);

pub(crate) struct Finished {
  pub success: bool,
  pub stdout: String,
  pub stderr: String,
}

#[derive(Debug)]
pub(crate) enum RunError {
  /// osascript did not start, or its stdin could not be written before it exited.
  Spawn(std::io::Error),
  /// Killed at the deadline. An Apple event it sent may still be applied.
  TimedOut,
  /// Waiting on the child failed.
  Wait(std::io::Error),
}

pub(crate) fn run_jxa(script: &str, input: String, timeout: Duration) -> Result<Finished, RunError> {
  let mut child = Command::new("/usr/bin/osascript")
    .args(["-l", "JavaScript", "-e", script])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .map_err(RunError::Spawn)?;
  let mut stdin = child
    .stdin
    .take()
    .ok_or_else(|| RunError::Spawn(std::io::Error::other("osascript stdin was not available")))?;
  let stdout = child.stdout.take();
  let stderr = child.stderr.take();
  // The input can be larger than the pipe buffer. Write it off this thread, and drain both outputs at the same
  // time, so neither side blocks the other.
  let writer = thread::spawn(move || {
    let result = stdin.write_all(input.as_bytes()).and_then(|_| stdin.flush());
    drop(stdin);
    result
  });
  let stdout_thread = thread::spawn(move || read_pipe(stdout));
  let stderr_thread = thread::spawn(move || read_pipe(stderr));
  let deadline = Instant::now() + timeout;
  let status = loop {
    match child.try_wait() {
      Ok(Some(status)) => break status,
      Ok(None) if Instant::now() >= deadline => {
        let _ = child.kill();
        let _ = child.wait();
        let _ = writer.join();
        let _ = stdout_thread.join();
        let _ = stderr_thread.join();
        return Err(RunError::TimedOut);
      }
      Ok(None) => thread::sleep(EXIT_POLL_STEP),
      Err(err) => {
        let _ = child.kill();
        let _ = writer.join();
        let _ = stdout_thread.join();
        let _ = stderr_thread.join();
        return Err(RunError::Wait(err));
      }
    }
  };
  // BrokenPipe means the script exited before reading a trailing byte. The exit status is the outcome; a write
  // error before that is not.
  if let Err(err) = writer
    .join()
    .unwrap_or_else(|_| Err(std::io::Error::other("stdin writer panicked")))
    && err.kind() != ErrorKind::BrokenPipe
  {
    let _ = stdout_thread.join();
    let _ = stderr_thread.join();
    return Err(RunError::Spawn(err));
  }
  Ok(Finished {
    success: status.success(),
    stdout: stdout_thread.join().unwrap_or_default(),
    stderr: stderr_thread.join().unwrap_or_default(),
  })
}

fn read_pipe(pipe: Option<impl Read>) -> String {
  let mut output = String::new();
  if let Some(mut pipe) = pipe {
    let _ = pipe.read_to_string(&mut output);
  }
  output
}

/// stderr trimmed to at most 500 characters, or a generic message when empty.
pub(crate) fn bounded_message(stderr: &str) -> String {
  let trimmed = stderr.trim();
  if trimmed.is_empty() {
    "osascript failed".to_string()
  } else {
    trimmed.chars().take(500).collect()
  }
}
