//! Black-box UI checks that drive the built binary as a process.
//!
//! These tests never import the library crate. They only use
//! `CARGO_BIN_EXE_aeris`, so an environment without a display still proves
//! that the executable starts, reads its configuration, reports the missing
//! display and exits on its own. Harness cases that need a frame live in
//! `src/app.rs` and use `smudge_test::Harness` directly.

use std::process::{Command, Output};
use std::time::{Duration, Instant};

/// How long the binary may run before the test gives up on it.
const BIN_TIMEOUT: Duration = Duration::from_secs(15);

/// Poll interval for the bounded wait on the child process.
const POLL: Duration = Duration::from_millis(20);

/// Spawn the built binary and wait for it to exit within the timeout.
///
/// A headless machine has no `DISPLAY` or `WAYLAND_DISPLAY`, so the window
/// setup fails and the binary logs the error and returns. The display
/// variables are removed explicitly so the result does not depend on the
/// host. A bounded timeout keeps the test from hanging if the binary waits
/// for input.
fn run_binary() -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_aeris"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("the aeris binary must be built by cargo before integration tests run");

    let deadline = Instant::now() + BIN_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                assert!(
                    Instant::now() < deadline,
                    "the binary did not exit within {} ms without a display",
                    BIN_TIMEOUT.as_millis()
                );
                std::thread::sleep(POLL);
            }
            Err(error) => panic!("waiting for the binary failed: {error}"),
        }
    }
    child
        .wait_with_output()
        .expect("collect the exited process")
}

/// The binary starts and exits on its own when no display is available.
#[test]
fn binary_starts_and_exits_gracefully_without_a_display() {
    let output = run_binary();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("Starting Aeris"),
        "the binary must log that it started, got: {stderr}"
    );
    assert!(
        stderr.contains("Window closed with an error"),
        "the window error must be logged instead of a panic, got: {stderr}"
    );
    assert!(
        stderr.contains("neither WAYLAND_DISPLAY nor WAYLAND_SOCKET nor DISPLAY is set"),
        "the missing display must be reported, got: {stderr}"
    );
    assert!(
        !stderr.contains("panicked"),
        "a missing display must not panic"
    );
}
