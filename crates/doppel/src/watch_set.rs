//! What the person chose for `doppel watch`, kept in the registry next to the tray's values
//! (HKCU\Software\doppeldesk): whether the camera follows the agent, and what is drawn behind the agent's
//! windows.

use crate::tray::{OWN_KEY, read_value, write_value};
use crate::watch_draw::Rgb;
use std::path::PathBuf;
use windows::Win32::System::Registry::{REG_DWORD, REG_SZ};
use windows::core::{PCWSTR, w};

const CAMERA_VALUE: PCWSTR = w!("WatchCamera");
const BACKDROP_VALUE: PCWSTR = w!("WatchBackdrop");

/// The pictures of Windows offered as a backdrop: files under `C:\Windows\Web\Wallpaper`. Only these names are
/// taken from the registry for a built-in picture: never a path.
pub const BUILTIN: [&str; 3] = [r"ThemeA\img20.jpg", r"ThemeB\img24.jpg", r"ThemeC\img28.jpg"];

/// The colour offered first for a plain backdrop.
pub const PLAIN: Rgb = (0x2f, 0x3a, 0x4a);

/// The longest path of a picked picture that is kept (UTF-16 units): with its word before it, it fits what is
/// read of a value of the registry.
pub const PATH_MAX: usize = 1000;

/// What is drawn behind the agent's windows. The agent desktop itself has no wallpaper: this is this window's
/// own drawing, and no screenshot of the agent has it.
#[derive(Clone, Debug, PartialEq)]
pub enum Backdrop {
    /// doppeldesk's own picture (Pel, drawn in lines): what shows until the person chooses.
    Pel,
    /// The wallpaper of this Windows desktop.
    Auto,
    /// One of `BUILTIN`, by its place in the list.
    Builtin(usize),
    /// A picture the person picked.
    File(PathBuf),
    Colour(Rgb),
    /// Nothing: the agent desktop as it is.
    None,
}

/// A backdrop as the registry holds it: `pel`, `auto`, `builtin:<file>`, `file:<path>`, `color:#rrggbb`, `none`.
pub fn written(b: &Backdrop) -> String {
    match b {
        Backdrop::Pel => "pel".into(),
        Backdrop::Auto => "auto".into(),
        Backdrop::Builtin(i) => format!("builtin:{}", BUILTIN.get(*i).copied().unwrap_or(BUILTIN[0])),
        Backdrop::File(p) => format!("file:{}", p.display()),
        Backdrop::Colour((r, g, b)) => format!("color:#{r:02x}{g:02x}{b:02x}"),
        Backdrop::None => "none".into(),
    }
}

/// What a value of the registry means. Anything that is not one of the forms above is `Auto`: a value from
/// another version, or one somebody edited.
pub fn parse(s: &str) -> Backdrop {
    let s = s.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    if s == "none" {
        return Backdrop::None;
    }
    if s == "pel" {
        return Backdrop::Pel;
    }
    if let Some(name) = s.strip_prefix("builtin:") {
        return BUILTIN.iter().position(|b| b.eq_ignore_ascii_case(name)).map_or(Backdrop::Auto, Backdrop::Builtin);
    }
    if let Some(path) = s.strip_prefix("file:").filter(|p| !p.is_empty() && p.encode_utf16().count() <= PATH_MAX) {
        return Backdrop::File(PathBuf::from(path));
    }
    if let Some(hex) = s.strip_prefix("color:#").filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit())) {
        let part = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0);
        return Backdrop::Colour((part(0), part(2), part(4)));
    }
    Backdrop::Auto
}

/// Where a built-in picture is.
pub fn builtin_path(i: usize) -> Option<PathBuf> {
    let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    BUILTIN.get(i).map(|name| root.join(r"Web\Wallpaper").join(name))
}

/// Whether the camera follows the agent by itself: yes until the person turns it off.
pub fn camera() -> bool {
    read_value(OWN_KEY, CAMERA_VALUE).is_none_or(|d| d.first().copied().unwrap_or(1) != 0)
}

pub fn set_camera(on: bool) {
    write_value(OWN_KEY, CAMERA_VALUE, REG_DWORD, Some(&(on as u32).to_le_bytes()));
}

/// The backdrop the person chose; doppeldesk's own until they did.
pub fn backdrop() -> Backdrop {
    let Some(raw) = read_value(OWN_KEY, BACKDROP_VALUE) else { return Backdrop::Pel };
    let wide: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).take_while(|u| *u != 0).collect();
    parse(&String::from_utf16_lossy(&wide))
}

pub fn set_backdrop(b: &Backdrop) {
    let wide: Vec<u8> = written(b).encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    write_value(OWN_KEY, BACKDROP_VALUE, REG_SZ, Some(&wide));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_backdrop_is_written_and_read_back() {
        for b in [Backdrop::Pel, Backdrop::Auto, Backdrop::Builtin(0), Backdrop::Builtin(2), Backdrop::File(PathBuf::from(r"D:\사진\바다 1.png")), Backdrop::Colour((0x2f, 0x3a, 0x4a)), Backdrop::None] {
            assert_eq!(parse(&written(&b)), b, "{}", written(&b));
        }
        assert_eq!(written(&Backdrop::Builtin(0)), r"builtin:ThemeA\img20.jpg");
        assert_eq!(written(&Backdrop::Pel), "pel");
        assert_eq!(written(&Backdrop::Colour((1, 0xab, 0xff))), "color:#01abff");
        // As RegQueryValueEx gives a string: with its ending zero.
        assert_eq!(parse("none\0"), Backdrop::None);
        assert_eq!(parse(r"BUILTIN:themeb\IMG24.jpg"), Backdrop::Auto, "the word is as written; the name may differ in case");
        assert_eq!(parse(r"builtin:themeb\IMG24.jpg"), Backdrop::Builtin(1));
        // The picture of Windows that was offered before (it is its wallpaper, as a rule) is the wallpaper.
        assert_eq!(parse(r"builtin:Windows\img19.jpg"), Backdrop::Auto);
    }

    #[test]
    fn what_is_not_a_backdrop_is_the_wallpaper() {
        for s in [
            "",
            "wallpaper",
            "builtin:",
            r"builtin:..\..\System32\config\SAM",
            r"builtin:C:\secret.jpg",
            "file:",
            "color:#12345",
            "color:#1234567",
            "color:#zzzzzz",
            "color:2f3a4a",
            "none ever",
        ] {
            assert_eq!(parse(s), Backdrop::Auto, "{s:?}");
        }
        assert_eq!(parse(&format!("file:{}", "a".repeat(PATH_MAX + 1))), Backdrop::Auto, "a path longer than is kept");
        assert_eq!(parse(&format!("file:{}", "가".repeat(PATH_MAX))), Backdrop::File(PathBuf::from("가".repeat(PATH_MAX))));
        // A built-in picture is one of the list, under the Windows folder.
        assert!(builtin_path(0).is_some_and(|p| p.ends_with(r"Web\Wallpaper\ThemeA\img20.jpg")));
        assert_eq!(builtin_path(BUILTIN.len()), None);
    }
}
