//! `doppel skill`: the agent skill that teaches the look-act-check loop and the backends' limits, built into the
//! binary so it always matches this version's tools.

use std::path::{Path, PathBuf};

pub const SKILL_MD: &str = include_str!("../../../skills/doppeldesk/SKILL.md");

/// `doppel skill` prints it; `doppel skill install [--dir DIR]` writes DIR/doppeldesk/SKILL.md (default: the
/// Claude Code skills folder, ~/.claude/skills). One that is there and is not this version's (an earlier version, or
/// changed by hand) is kept beside it first (`keep`): nothing of the person's is written over.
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
            let state = installed(&dir);
            if state == Installed::Same {
                println!("already up to date: {}", target.display());
                return Ok(());
            }
            std::fs::create_dir_all(target.parent().unwrap_or(&dir)).map_err(|e| e.to_string())?;
            // A folder of that name is not moved: the write below fails on it, as before.
            let kept = if state == Installed::Differs && !target.is_dir() { Some(keep(&target, &now())?) } else { None };
            let then = kept.as_ref().map(|k| format!("; the one that was there is kept as {}", k.display())).unwrap_or_default();
            std::fs::write(&target, SKILL_MD).map_err(|e| format!("{}: {e}{then}", target.display()))?;
            println!("{} {}{then}", if state == Installed::No { "installed" } else { "updated" }, target.display());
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

/// Move what is at `target` (a file, or a link: not what it points to) aside, beside it, to a name nothing has:
/// SKILL.md.bak, or SKILL.md.bak-<local time> when that is taken. A name that is taken is never written over (a move
/// without MOVEFILE_REPLACE_EXISTING fails on it). Returns the name it now has; Err (nothing moved) when neither name
/// could be used. `stamp`: the local time (`now`).
fn keep(target: &Path, stamp: &str) -> Result<PathBuf, String> {
    use windows::Win32::Storage::FileSystem::{MOVE_FILE_FLAGS, MoveFileExW};
    use windows::core::HSTRING;
    let mut why = String::new();
    for name in ["SKILL.md.bak".to_string(), format!("SKILL.md.bak-{stamp}")] {
        let to = target.with_file_name(name);
        match unsafe { MoveFileExW(&HSTRING::from(target.as_os_str()), &HSTRING::from(to.as_os_str()), MOVE_FILE_FLAGS(0)) } {
            Ok(()) => return Ok(to),
            Err(e) => why = format!("{}: {}", to.display(), e.message()),
        }
    }
    Err(format!("{} is not this version's skill and could not be kept aside ({why}), so it was not replaced", target.display()))
}

/// The local time as yyyymmdd-hhmmss.
fn now() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:04}{:02}{:02}-{:02}{:02}{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

/// Put the skill in DIR/doppeldesk/SKILL.md only when nothing is there by that name (the tray's line, the user's
/// decision 2026-11-30): a skill that is there, of any version, is left alone, and so is anything else of that name, a
/// symbolic link (also one that points nowhere) or a folder. The folders on the way are taken as the person has them:
/// a link or junction among them is followed (their own layout). Returns the file it made. A write that fails leaves what
/// it wrote: not removed by its name (by then that name may be another file's); the tray then says it is not this
/// version's, and `doppel skill install` puts this version's in its place (keeping that one beside it).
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

    #[test]
    fn skill_install_keeps_the_one_that_was_there() {
        let dir = std::env::temp_dir().join(format!("doppel-skill-keep-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let install = || run(&["install".into(), "--dir".into(), dir.display().to_string()]);
        let file = target(&dir);
        let names = || {
            let mut n: Vec<String> = std::fs::read_dir(file.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
            n.sort();
            n
        };
        // None there: installed, nothing kept.
        install().unwrap();
        assert_eq!(names(), ["SKILL.md"]);
        // This version's there: nothing changes.
        install().unwrap();
        assert_eq!(names(), ["SKILL.md"]);
        // Changed by hand: kept as SKILL.md.bak, this version's written.
        std::fs::write(&file, "mine").unwrap();
        install().unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), SKILL_MD);
        assert_eq!(std::fs::read_to_string(file.with_file_name("SKILL.md.bak")).unwrap(), "mine");
        // Again, with SKILL.md.bak taken: that one stays as it was, this one is kept by the time.
        std::fs::write(&file, "mine too").unwrap();
        install().unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), SKILL_MD);
        assert_eq!(std::fs::read_to_string(file.with_file_name("SKILL.md.bak")).unwrap(), "mine");
        let n = names();
        let stamped: Vec<&String> = n.iter().filter(|x| x.starts_with("SKILL.md.bak-")).collect();
        assert_eq!(stamped.len(), 1, "{n:?}");
        assert_eq!(std::fs::read_to_string(file.with_file_name(stamped[0])).unwrap(), "mine too");
        assert!(stamped[0].len() == "SKILL.md.bak-20261202-163700".len() && stamped[0][13..].chars().filter(|c| c.is_ascii_digit()).count() == 14);
        // Both names taken (two in the same second): nothing moved, not replaced, the file as it was.
        std::fs::write(&file, "third").unwrap();
        std::fs::write(file.with_file_name("SKILL.md.bak-20261202-163700"), "taken").unwrap();
        let err = keep(&file, "20261202-163700").unwrap_err();
        assert!(err.contains("could not be kept aside") && err.contains("not replaced"), "{err}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "third");
        assert_eq!(std::fs::read_to_string(file.with_file_name("SKILL.md.bak-20261202-163700")).unwrap(), "taken");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
