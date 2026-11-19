//! `doppel skill`: the agent skill that teaches the look-act-check loop and the backends' limits, built into the
//! binary so it always matches this version's tools.

use std::path::PathBuf;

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
                None => PathBuf::from(std::env::var_os("USERPROFILE").ok_or("USERPROFILE is not set")?).join(".claude").join("skills"),
            };
            let target = dir.join("doppeldesk").join("SKILL.md");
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

#[cfg(test)]
mod tests {
    use super::SKILL_MD;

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
}
