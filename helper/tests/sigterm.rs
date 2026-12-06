//! SIGTERM (launchctl bootout, logout) must take the clean-shutdown path:
//! the engine sends CLEAR before the process exits 0. Uses dry-run, so no USB.
#![cfg(target_os = "macos")]

use std::io::{BufRead, BufReader, Read};
use std::process::{Command, Stdio};

#[test]
fn sigterm_exits_zero_and_emits_clear() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_pico-link-helper")).args(["run", "--dry-run"]).env("PICO_LINK_MAC_LAYER", "osascript").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    // The engine announces itself on its first step, so the handler is installed by then.
    let mut seen = String::new();
    let mut line = String::new();
    while !seen.contains("HELLO") {
        line.clear();
        assert!(out.read_line(&mut line).unwrap() > 0, "exited before HELLO: {seen}");
        seen.push_str(&line);
    }
    let killed = Command::new("/bin/kill").args(["-TERM", &child.id().to_string()]).status().unwrap();
    assert!(killed.success());
    out.read_to_string(&mut seen).unwrap();
    let status = child.wait().unwrap();
    assert!(status.success(), "exit {status:?}");
    assert!(seen.contains("CLEAR reason="), "no CLEAR in: {seen}");
}
