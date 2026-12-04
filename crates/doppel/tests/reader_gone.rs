//! `doppel licenses` prints a text longer than a pipe holds (148 KB; Rust asks Windows for 64 KiB). A reader that
//! stops early closes the pipe; the exe ends as usual, with no panic and nothing in the crash log. `doppel skill`
//! writes the same way (`print_all`), but its 17 KB fit in the pipe: a test of it could pass with print! back.

use std::process::{Command, Stdio};

#[test]
fn licenses_end_quietly_when_the_reader_stops() {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let logs = std::env::temp_dir().join(format!("dd-reader-gone-{}-{stamp}", std::process::id()));
    // Made new, never one that was there: only what this test made is removed after it.
    std::fs::create_dir(&logs).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_doppel"))
        .arg("licenses")
        // The crash log goes under LOCALAPPDATA: here, not the person's.
        .env("LOCALAPPDATA", &logs)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take()); // the reader is gone before a byte is read
    let out = child.wait_with_output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    let crash = std::fs::read_dir(logs.join("doppeldesk")).map(|d| d.count()).unwrap_or(0);
    let _ = std::fs::remove_dir_all(&logs);
    assert!(out.status.success() && !said.contains("panicked") && crash == 0, "{:?} {said} ({crash} files)", out.status);
}
