//! `doppel licenses` prints a text longer than a pipe holds (148 KB; Rust asks Windows for 64 KiB). A reader that
//! stops early closes the pipe; the exe ends as usual, with no panic and nothing in the crash log. `doppel skill`
//! writes the same way (`print_all`), but its 17 KB fit in the pipe: a test of it could pass with print! back.

use std::process::{Command, Stdio};

#[test]
fn licenses_end_quietly_when_the_reader_stops() {
    // The crash log goes under LOCALAPPDATA: a folder that is not there, in cargo's own folder for tests, not the
    // person's. Nothing is made or removed here; the crash log would make it.
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let logs = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("reader-gone-{stamp}"));
    assert!(!logs.exists());
    let mut child = Command::new(env!("CARGO_BIN_EXE_doppel"))
        .arg("licenses")
        .env("LOCALAPPDATA", &logs)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take()); // the reader is gone before a byte is read
    let out = child.wait_with_output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && !said.contains("panicked") && !logs.exists(), "{:?} {said}", out.status);
}
