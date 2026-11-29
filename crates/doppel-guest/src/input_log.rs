//! A record of what came from the viewers for the person in control, one line each: when, what kind of input,
//! where, what the point was taken for (a window's title bar, one of its buttons, its client area) and how it
//! ended (`outcome`: a word of this file's own, never the error's text, which names windows and keys).
//! For input that did nothing and could not be made to do nothing again (the second test together, 2026-11-27:
//! a console's minimize button). Never what was typed or which keys: it may be a password.
//! The file is `viewer-input.log` beside the sessions' folders, so it is still there when the session is gone.
//! Only when the environment variable `DOPPELDESK_INPUT_LOG` is set (to anything but 0 or nothing) where the
//! MCP server was started: otherwise nothing is described and no file is touched.

use std::io::Write;
use std::path::{Path, PathBuf};

use doppel_proto::Action;

/// Started over when it has grown past this.
const MAX: u64 = 256 * 1024;

/// Whether the variable's value asks for the record.
fn asked(value: Option<&str>) -> bool {
    value.is_some_and(|v| !v.is_empty() && v != "0")
}

/// Whether the record is kept in this run of the guest (read once).
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| asked(std::env::var("DOPPELDESK_INPUT_LOG").ok().as_deref()))
}

/// One input, without anything a person typed.
pub fn describe(a: &Action) -> String {
    match a {
        Action::Click { x, y, button, double, second } => {
            format!("click {x},{y} {button:?}{}{}", if *double { " double" } else { "" }, if *second { " second" } else { "" })
        }
        Action::Drag { from_x, from_y, to_x, to_y, button } => format!("drag {from_x},{from_y} -> {to_x},{to_y} {button:?}"),
        Action::DragLive { from_x, from_y, to_x, to_y, part } => format!("drag {from_x},{from_y} -> {to_x},{to_y} {part:?}"),
        Action::Hover { x, y } => format!("hover {x},{y}"),
        Action::Scroll { x, y, dy } => format!("scroll {x},{y} {dy}"),
        Action::TypeText { text } => format!("type ({} characters)", text.chars().count()),
        Action::Key { .. } => "key".to_string(),
        Action::Window { hwnd, op, .. } => format!("window {} {hwnd:?}", op.name()),
        _ => "other".to_string(),
    }
}

/// How an input ended, in a word of this file's own. The error itself is not recorded: it quotes window titles
/// ("... is blocked by the window ...") and the keys of a chord that could not be read.
pub fn outcome(error: Option<&str>) -> &'static str {
    match error {
        None => "done",
        Some(e) if e.starts_with("no window at ") || e.starts_with(crate::windows_list::NOTHING_DONE) => "missed",
        Some(e) if e.starts_with("nothing was ") => "blocked",
        Some(e) if e.starts_with("not closed") => "not closed",
        Some(_) => "failed",
    }
}

/// Where the record is kept for the session folder `dir` (`...\doppeldesk\hidden\<pid>\mailbox`): in the
/// `doppeldesk` folder above. None for a folder laid out another way (the Sandbox's): nothing is recorded there.
fn place(dir: &Path) -> Option<PathBuf> {
    let top = dir.ancestors().nth(3)?;
    (top.file_name()? == "doppeldesk").then(|| top.join("viewer-input.log"))
}

/// Add a line. Nothing depends on it: a line that cannot be written is left out.
pub fn line(dir: &Path, what: &str) {
    if !on() {
        return;
    }
    let Some(path) = place(dir) else { return };
    let over = std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX);
    let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(!over).write(true).truncate(over).open(&path) else { return };
    let _ = writeln!(f, "{} {what}", doppel_proto::now_ms());
}

#[cfg(test)]
mod tests {
    use super::{asked, describe, outcome, place};
    use doppel_proto::{Action, Button};
    use std::path::Path;

    #[test]
    fn nothing_that_was_typed_is_recorded() {
        let typed = describe(&Action::TypeText { text: "hunter2 비밀".into() });
        assert_eq!(typed, "type (10 characters)");
        assert_eq!(describe(&Action::Key { keys: "ctrl+shift+p".into() }), "key");
        let title = describe(&Action::Window { window: "Secret plan".into(), hwnd: Some(7), owner: None, op: doppel_proto::WindowOp::Restore, rect: None });
        assert!(!title.contains("Secret") && title.contains("restore"), "{title}");
        assert_eq!(describe(&Action::Click { x: 3, y: 4, button: Button::Left, double: false, second: true }), "click 3,4 Left second");
    }

    #[test]
    fn an_errors_words_are_not_recorded() {
        let blocked = "nothing was clicked: \"Secret plan\" is blocked by the window \"Password\" in front of it (a modal dialog)";
        let chord = "unknown key \"hunter2\" in \"ctrl+hunter2\"";
        let gone = format!("{}that window is gone (see list_windows)", crate::windows_list::NOTHING_DONE);
        let ends = [outcome(None), outcome(Some(blocked)), outcome(Some(chord)), outcome(Some(&gone)), outcome(Some("no window at 3,4")), outcome(Some("not closed: \"Secret plan\" has no close button"))];
        assert_eq!(ends, ["done", "blocked", "failed", "missed", "missed", "not closed"]);
        assert!(ends.iter().all(|e| !e.contains("Secret") && !e.contains("hunter2") && !e.contains("Password")));
    }

    #[test]
    fn the_record_is_kept_only_when_asked_for() {
        assert!(!asked(None) && !asked(Some("")) && !asked(Some("0")));
        assert!(asked(Some("1")) && asked(Some("yes")));
    }

    #[test]
    fn the_record_is_kept_beside_the_sessions_and_nowhere_else() {
        let dir = Path::new(r"C:\Users\x\AppData\Local\doppeldesk\hidden\123\mailbox");
        assert_eq!(place(dir).as_deref(), Some(Path::new(r"C:\Users\x\AppData\Local\doppeldesk\viewer-input.log")));
        assert_eq!(place(Path::new(r"C:\agent\mailbox")), None);
        assert_eq!(place(Path::new(r"C:\a\b\c\mailbox")), None);
    }
}
