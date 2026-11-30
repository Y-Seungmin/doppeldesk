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
            println!("{}", install(&dir)?);
            Ok(())
        }
        Some(other) => Err(format!("unknown subcommand {other:?}; use `doppel skill` or `doppel skill install [--dir DIR]`")),
    }
}

/// The Claude Code skills folder, ~/.claude/skills: where `doppel skill install` and the tray put the skill.
pub fn default_dir() -> Result<PathBuf, String> {
    Ok(PathBuf::from(std::env::var_os("USERPROFILE").ok_or("USERPROFILE is not set")?).join(".claude").join("skills"))
}

fn target(dir: &Path) -> PathBuf {
    dir.join("doppeldesk").join("SKILL.md")
}

/// Write DIR/doppeldesk/SKILL.md (what `doppel skill install` does): what was done, in a line.
pub fn install(dir: &Path) -> Result<String, String> {
    let target = target(dir);
    let before = std::fs::read_to_string(&target).ok();
    if before.as_deref() == Some(SKILL_MD) {
        return Ok(format!("already up to date: {}", target.display()));
    }
    std::fs::create_dir_all(target.parent().unwrap_or(dir)).map_err(|e| e.to_string())?;
    // Written beside it, then put in its place: a write that fails (a full disk) leaves the file there as it was.
    let new = target.with_extension("md.new");
    if let Err(e) = std::fs::write(&new, SKILL_MD).and_then(|()| std::fs::rename(&new, &target)) {
        let _ = std::fs::remove_file(&new);
        return Err(format!("{}: {e}", target.display()));
    }
    Ok(format!("{} {}", if before.is_some() { "updated" } else { "installed" }, target.display()))
}

/// Whether the skill is in DIR as this version has it (the tray's menu says so).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Installed {
    No,
    Same,
    /// There, but not this version's text (an older or newer version, or changed by hand).
    Differs,
}

pub fn installed(dir: &Path) -> Installed {
    // Read up to a little more than this version's skill: a bigger file is not this one, whatever it holds.
    let limit = SKILL_MD.len() as u64 + 1;
    match doppel_proto::read_capped(&target(dir), limit) {
        Ok(raw) if raw == SKILL_MD.as_bytes() => Installed::Same,
        Ok(_) => Installed::Differs,
        Err(_) if target(dir).exists() => Installed::Differs,
        Err(_) => Installed::No,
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
    fn the_skill_is_told_missing_the_same_or_different() {
        let dir = std::env::temp_dir().join(format!("doppel-skill-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(installed(&dir), Installed::No);
        assert!(install(&dir).unwrap().starts_with("installed "));
        assert_eq!(installed(&dir), Installed::Same);
        assert!(install(&dir).unwrap().starts_with("already up to date: "));
        std::fs::write(target(&dir), "older").unwrap();
        assert_eq!(installed(&dir), Installed::Differs);
        std::fs::write(target(&dir), format!("{SKILL_MD}more")).unwrap();
        assert_eq!(installed(&dir), Installed::Differs, "longer than this version's: not read whole, and not the same");
        assert!(install(&dir).unwrap().starts_with("updated "));
        assert_eq!(installed(&dir), Installed::Same);
        assert!(!target(&dir).with_extension("md.new").exists(), "nothing left beside it");
        // A write that fails leaves the file as it was (here the file beside it cannot be made: a folder is there).
        std::fs::write(target(&dir), "changed by hand").unwrap();
        std::fs::create_dir(target(&dir).with_extension("md.new")).unwrap();
        assert!(install(&dir).is_err());
        assert_eq!(std::fs::read_to_string(target(&dir)).unwrap(), "changed by hand");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
