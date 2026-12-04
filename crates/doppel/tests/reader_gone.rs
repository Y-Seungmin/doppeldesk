//! `doppel licenses` and `doppel skill` print texts longer than a pipe holds. A reader that stops early closes the
//! pipe; the exe ends as usual, with no panic and nothing in the crash log.

use std::process::{Command, Stdio};

fn ends_quietly(arg: &str) {
    let logs = std::env::temp_dir().join(format!("dd-reader-gone-{}-{arg}", std::process::id()));
    let _ = std::fs::remove_dir_all(&logs);
    std::fs::create_dir_all(&logs).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_doppel"))
        .arg(arg)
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
    assert!(out.status.success() && !said.contains("panicked") && crash == 0, "doppel {arg}: {:?} {said} ({crash} files)", out.status);
}

#[test]
fn licenses_end_quietly_when_the_reader_stops() {
    ends_quietly("licenses");
}

#[test]
fn the_skill_ends_quietly_when_the_reader_stops() {
    ends_quietly("skill");
}
