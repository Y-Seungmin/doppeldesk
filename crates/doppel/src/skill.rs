//! `doppel skill`: the agent skill that teaches the look-act-check loop and the backends' limits, built into the
//! binary so it always matches this version's tools.

use std::path::{Path, PathBuf};

pub const SKILL_MD: &str = include_str!("../../../skills/doppeldesk/SKILL.md");

/// `doppel skill` prints it; `doppel skill install [--dir DIR]` writes DIR/doppeldesk/SKILL.md (default: the
/// Claude Code skills folder, ~/.claude/skills).
pub fn run(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        None => {
            print!("{SKILL_MD}");
            Ok(())
        }
        Some("install") => {
            let dir = match args.get(1).map(String::as_str) {
                Some("--dir") => PathBuf::from(args.get(2).ok_or("--dir needs a folder")?),
                Some(other) => return Err(format!("unknown option {other:?}")),
                None => default_dir()?,
            };
            let target = target(&dir);
            let before = std::fs::read_to_string(&target).ok();
            if before.as_deref() == Some(SKILL_MD) {
                println!("already up to date: {}", target.display());
                return Ok(());
            }
            std::fs::create_dir_all(target.parent().unwrap_or(&dir)).map_err(|e| e.to_string())?;
            std::fs::write(&target, SKILL_MD).map_err(|e| format!("{}: {e}", target.display()))?;
            println!("{} {}", if before.is_some() { "updated" } else { "installed" }, target.display());
            Ok(())
        }
        Some(other) => Err(format!("unknown subcommand {other:?}; use `doppel skill` or `doppel skill install [--dir DIR]`")),
    }
}

/// The Claude Code skills folder, ~/.claude/skills: where `doppel skill install` and the tray put the skill.
pub fn default_dir() -> Result<PathBuf, String> {
    Ok(PathBuf::from(std::env::var_os("USERPROFILE").ok_or("USERPROFILE is not set")?).join(".claude").join("skills"))
}

pub(crate) fn target(dir: &Path) -> PathBuf {
    dir.join("doppeldesk").join("SKILL.md")
}

/// Put the skill in DIR/doppeldesk/SKILL.md only when nothing is there by that name (the tray's line, the user's
/// decision 2026-11-30): a skill that is there, of any version, is left alone, and so is anything else of that name, a
/// symbolic link (also one that points nowhere) or a folder. The folders on the way are taken as the person has them:
/// a link or junction among them is followed (their own layout). Returns the file it made. A write that fails leaves what
/// it wrote: not removed by its name (by then that name may be another file's); the tray then says it is not this
/// version's, and `doppel skill install` writes over it.
pub fn install_new(dir: &Path) -> Result<PathBuf, String> {
    let target = target(dir);
    std::fs::create_dir_all(target.parent().unwrap_or(dir)).map_err(|e| e.to_string())?;
    // Made new or not at all: CREATE_NEW fails on whatever has that name, a link that points nowhere too, and makes
    // nothing where a link points (measured 2026-11-30: os error 80).
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&target).map_err(|e| format!("{}: {e}", target.display()))?;
    std::io::Write::write_all(&mut file, SKILL_MD.as_bytes()).map_err(|e| format!("{}: {e}", target.display()))?;
    Ok(target)
}

/// Whether the skill is in DIR as this version has it (the tray's menu says so).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Installed {
    No,
    Same,
    /// There, but not this version's text (an older or newer version, changed by hand, or no file that can be read).
    Differs,
}

/// Not there only when nothing has that name: a symbolic link that points nowhere, a folder or what cannot be looked
/// at is there (and is not the same).
pub fn installed(dir: &Path) -> Installed {
    if std::fs::symlink_metadata(target(dir)).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        return Installed::No;
    }
    // Read up to a little more than this version's skill: a bigger file is not this one, whatever it holds.
    let limit = SKILL_MD.len() as u64 + 1;
    match doppel_proto::read_capped(&target(dir), limit) {
        Ok(raw) if raw == SKILL_MD.as_bytes() => Installed::Same,
        _ => Installed::Differs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The skill must name only tools the server really has, with the arguments it really takes.
    #[test]
    fn skill_matches_the_tools() {
        assert!(SKILL_MD.starts_with("---\nname: doppeldesk\ndescription: ") || SKILL_MD.starts_with("---\r\nname: doppeldesk\r\ndescription: "));
        for tool in ["session_start", "session_stop", "screenshot", "click", "type_text", "key", "scroll", "drag", "launch",
                     "list_windows", "ui_tree", "set_value", "wait_for", "batch", "clipboard_get", "clipboard_set"] {
            assert!(SKILL_MD.contains(&format!("`{tool}`")), "{tool} is not explained in SKILL.md");
        }
        for arg in ["find: \"Save\"", "scale: 0.5", "network: false", "backend: \"hidden\"", "dy", "--user-data-dir", "--inprivate", "ref: \"@4.12\"", "DOPPEL_BACKEND", "title_gone", "timeout_ms", "steps: ["] {
            assert!(SKILL_MD.contains(arg), "{arg} is missing from SKILL.md");
        }
    }

    #[test]
    fn the_tray_installs_the_skill_only_where_nothing_is() {
        let dir = std::env::temp_dir().join(format!("doppel-skill-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // None there: installed.
        assert_eq!(installed(&dir), Installed::No);
        assert_eq!(install_new(&dir).unwrap(), target(&dir));
        assert_eq!(installed(&dir), Installed::Same);
        // This version's there: left as it is.
        assert!(install_new(&dir).is_err());
        assert_eq!(installed(&dir), Installed::Same);
        // Another version, or changed by hand: not written.
        std::fs::write(target(&dir), "older").unwrap();
        assert_eq!(installed(&dir), Installed::Differs);
        assert!(install_new(&dir).is_err());
        assert_eq!(std::fs::read_to_string(target(&dir)).unwrap(), "older");
        std::fs::write(target(&dir), format!("{SKILL_MD}more")).unwrap();
        assert_eq!(installed(&dir), Installed::Differs, "longer than this version's: not read whole, and not the same");
        // A symbolic link that points nowhere is there: not written, and nothing made where it points. (Making a
        // link needs Developer Mode or an elevated process; without it, this part is not tried.)
        std::fs::remove_file(target(&dir)).unwrap();
        let elsewhere = dir.join("elsewhere.md");
        match std::os::windows::fs::symlink_file(&elsewhere, target(&dir)) {
            Ok(()) => {
                assert_eq!(installed(&dir), Installed::Differs);
                assert!(install_new(&dir).is_err());
                assert!(!elsewhere.exists(), "nothing made where the link points");
            }
            Err(e) => eprintln!("no symbolic link made here ({e}): that part is not tried"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
