//! Top-level windows the agent can see: visible, titled, not cloaked (hidden UWP frames and other virtual
//! desktops are cloaked).

use serde_json::{Value, json};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GA_ROOT, GW_ENABLEDPOPUP, GetAncestor, GetForegroundWindow, GetWindow, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible,
};
use windows::core::{BOOL, PWSTR};

fn process_name(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        ok.then(|| path.rsplit('\\').next().unwrap_or(&path).to_string())
    }
}

unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let out = unsafe { &mut *(lparam.0 as *mut Vec<HWND>) };
    out.push(hwnd);
    true.into()
}

/// The front-most window titled exactly `title`, else the front-most whose title contains it (case-insensitive):
/// "Report" must not pick "Report Preview" in front of "Report".
pub fn find(title: &str) -> Result<HWND, String> {
    find_listed(&list()?, title).map(|h| HWND(h as usize as *mut _))
}

fn find_listed(wins: &[Value], title: &str) -> Result<u64, String> {
    let want = title.to_lowercase();
    let titled = |w: &&Value, exact: bool| {
        w["title"].as_str().is_some_and(|t| if exact { t.to_lowercase() == want } else { t.to_lowercase().contains(&want) })
    };
    wins.iter()
        .find(|w| titled(w, true))
        .or_else(|| wins.iter().find(|w| titled(w, false)))
        .and_then(|w| w["hwnd"].as_u64())
        .ok_or_else(|| format!("no window title contains {title:?} (see list_windows)"))
}

/// Whether a top-level window titled exactly `title` (case-insensitive) is on this desktop but not shown (hidden or
/// cloaked). `find` never sees such a window and may take one whose title only contains `title` instead.
pub fn hidden_exact(title: &str) -> bool {
    let want = title.to_lowercase();
    let mut all: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut all as *mut _ as isize)) };
    let shown = visible(false);
    all.into_iter().any(|h| !shown.contains(&h) && title_of(h).to_lowercase() == want)
}

/// Whether a window is really shown: visible and not cloaked by DWM (hidden UWP frames, other virtual desktops).
pub fn shown(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    let _ = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4) };
    unsafe { IsWindowVisible(hwnd) }.as_bool() && cloaked == 0
}

/// Visible, uncloaked top-level windows on this thread's desktop, front to back (EnumWindows gives Z order).
/// `titled` also drops untitled ones (menus, tooltips), which a screenshot still needs.
pub fn visible(titled: bool) -> Vec<HWND> {
    let mut all: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut all as *mut _ as isize)) };
    all.retain(|&hwnd| shown(hwnd) && (!titled || unsafe { GetWindowTextLengthW(hwnd) } > 0));
    all
}

/// A title as the viewers are told it (`Minimized::title`).
fn told(title: &str) -> String {
    title.chars().take(doppel_proto::MINIMIZED_TITLE).collect()
}

/// Whose window `h` is: its process's id and when that process began (0 when it cannot be asked). A process id
/// is used again as a handle is; the two together with the time are not.
fn owner(h: HWND) -> (u32, u64) {
    use windows::Win32::Foundation::FILETIME;
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return (pid, 0) };
        let (mut began, mut a, mut b, mut c) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        let ok = GetProcessTimes(p, &mut began, &mut a, &mut b, &mut c).is_ok();
        let _ = CloseHandle(p);
        (pid, if ok { (began.dwHighDateTime as u64) << 32 | began.dwLowDateTime as u64 } else { 0 })
    }
}

/// Whether the window that has a handle now is the one a viewer was told of with it: of the same process, begun
/// at the same time. Not when either beginning could not be read (0): two of those are no match, they are two
/// things not known.
fn same_owner(told: Option<(u32, u64)>, now: (u32, u64)) -> bool {
    told == Some(now) && now.1 != 0
}

/// The minimized windows, front to back, for the viewers (`Live::minimized`).
pub fn minimized() -> Vec<doppel_proto::Minimized> {
    let iconic = |h: &HWND| unsafe { IsIconic(*h).as_bool() };
    let some = visible(true).into_iter().filter(iconic).take(doppel_proto::MINIMIZED_MAX);
    some.map(|h| {
        let (pid, began) = owner(h);
        doppel_proto::Minimized { hwnd: h.0 as usize as u64, title: told(&title_of(h)), pid, began }
    })
    .collect()
}

/// How the failure of an action starts that found what it was meant for no longer there (a window named by
/// handle that is gone, has another title, or is not minimized any more). Nothing was done; from a viewer it
/// does not end the person's control (`viewer_ran`).
pub const NOTHING_DONE: &str = "nothing done: ";

/// The window named by handle and title (`Minimized`), if it is one of this desktop's shown, titled windows now
/// and still has that title. The number came in a file: Windows uses a handle again for another window once
/// this one is gone, and nothing says it is a window of this desktop at all. So it is looked for among the
/// windows listed here and never used as it came. A window of another process that got the handle and has the
/// same title is not it either: its process (id and beginning) must be the one that came with the handle
/// (`told_owner`: what the viewer was told when its button was drawn, so a list made since changes nothing).
pub fn by_handle(hwnd: u64, title: &str, told_owner: Option<(u32, u64)>) -> Result<HWND, String> {
    let all = visible(true);
    let listed: Vec<(u64, String)> = all.iter().map(|&h| (h.0 as usize as u64, told(&title_of(h)))).collect();
    let h = known(&listed, hwnd, title).map(|i| all[i])?;
    if !same_owner(told_owner, owner(h)) {
        return Err(format!("{NOTHING_DONE}the window with that handle is not the one it was told as (another program's now, or whose it is could not be read)"));
    }
    Ok(h)
}

/// `by_handle` over the windows listed (handle, title as told): which of them it is.
fn known(listed: &[(u64, String)], hwnd: u64, title: &str) -> Result<usize, String> {
    match listed.iter().position(|w| w.0 == hwnd) {
        None => Err(format!("{NOTHING_DONE}that window is gone (see list_windows)")),
        Some(i) if listed[i].1 != told(title) => {
            Err(format!("{NOTHING_DONE}the window with that handle is \"{}\" now, not \"{}\"", listed[i].1, told(title)))
        }
        Some(i) => Ok(i),
    }
}

/// The foreground window if it is on this desktop, else the front-most titled, not minimized window. On the
/// hidden desktop GetForegroundWindow can name a window of the user's own desktop, which must not be used.
pub fn foreground() -> Option<HWND> {
    let wins = visible(true);
    let fg = unsafe { GetForegroundWindow() };
    if wins.contains(&fg) {
        return Some(fg);
    }
    wins.into_iter().find(|&h| unsafe { !IsIconic(h).as_bool() })
}

/// Untitled windows of the same program in front of `h`: its open drop-down lists, context menus, combo box lists
/// and WinForms tool strip drop-downs. They are top-level windows of their own, so reading `h` alone misses them
/// (a split button's menu stayed invisible, 2026-11-25). Tooltips are left out.
pub fn popups_of(h: HWND) -> Vec<HWND> {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    let mut out = Vec::new();
    // Another titled window of the same program in front of `h`: a popup whose owner is not known belongs to that
    // one more likely than to `h` (it is where the agent just clicked), so only popups known to be h's are kept.
    let mut sibling_in_front = false;
    for w in visible(false) {
        if w == h {
            break; // the rest are behind it
        }
        unsafe {
            let mut wpid = 0u32;
            GetWindowThreadProcessId(w, Some(&mut wpid));
            if wpid != pid {
                continue;
            }
            if GetWindowTextLengthW(w) > 0 {
                sibling_in_front |= !IsIconic(w).as_bool();
                continue;
            }
            let mut r = RECT::default();
            let sized = GetWindowRect(w, &mut r).is_ok() && r.right - r.left > 4 && r.bottom - r.top > 4;
            // A click-through window (transparent and layered: a browser's link-address bubble, an overlay) is not
            // something to act on.
            let ex = windows::Win32::UI::WindowsAndMessaging::GetWindowLongW(w, windows::Win32::UI::WindowsAndMessaging::GWL_EXSTYLE) as u32;
            let click_through = ex & windows::Win32::UI::WindowsAndMessaging::WS_EX_TRANSPARENT.0 != 0
                && ex & windows::Win32::UI::WindowsAndMessaging::WS_EX_LAYERED.0 != 0;
            if sized && !IsIconic(w).as_bool() && !is_noise(w) && !click_through {
                out.push((w, popup_owner(w)));
            }
        }
    }
    out.into_iter().filter(|&(_, owner)| owner.map_or(!sibling_in_front, |o| o == h)).map(|(w, _)| w).collect()
}

/// The top-level window a popup belongs to, when Windows says: its owner window, or for an open Win32 menu
/// ("#32768", which has no owner) the window its thread reports as the menu's owner. None when neither is known
/// (a combo box list, or an owner that is a hidden helper window such as WinForms' parking window).
fn popup_owner(p: HWND) -> Option<HWND> {
    use windows::Win32::UI::WindowsAndMessaging::{GUITHREADINFO, GW_OWNER, GetGUIThreadInfo};
    unsafe {
        let owner = GetWindow(p, GW_OWNER).ok().filter(|o| !o.is_invalid()).map(|o| GetAncestor(o, GA_ROOT));
        if let Some(o) = owner.filter(|o| IsWindowVisible(*o).as_bool()) {
            return Some(o);
        }
        if crate::hidden_input::is_menu_window(p) {
            let tid = GetWindowThreadProcessId(p, None);
            let mut gti = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
            if tid != 0 && GetGUIThreadInfo(tid, &mut gti).is_ok() && !gti.hwndMenuOwner.is_invalid() {
                return Some(GetAncestor(gti.hwndMenuOwner, GA_ROOT));
            }
        }
        None
    }
}

/// Untitled windows a program has in front that are not something to act on: tooltips, menu shadows, the input
/// language indicator (seen in every WinForms app on 2026-11-25) and IME windows.
fn is_noise(h: HWND) -> bool {
    let mut buf = [0u16; 64];
    let n = unsafe { windows::Win32::UI::WindowsAndMessaging::GetClassNameW(h, &mut buf) }.max(0) as usize;
    let c = String::from_utf16_lossy(&buf[..n]).to_ascii_lowercase();
    ["tooltip", "sysshadow", "inputindicator", "input indicator", "ime"].iter().any(|k| c.contains(k))
}

/// The whole title (a fixed buffer cut long titles, and two windows alike in their first 511 characters were mixed up).
pub fn title_of(h: HWND) -> String {
    let len = unsafe { GetWindowTextLengthW(h) }.max(0) as usize;
    let mut buf = vec![0u16; len + 1];
    let n = unsafe { GetWindowTextW(h, &mut buf) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..n.min(len)])
}

/// Why a click on control `h` would do nothing, when Windows itself would drop it: the control is greyed out, or
/// its window is disabled because a modal window in front of it holds the input. None when the click can land.
/// Clicks used to report "clicked" in that case while nothing happened (and a posted BM_CLICK even got through).
pub fn click_blocked(h: HWND) -> Option<String> {
    unsafe {
        let root = GetAncestor(h, GA_ROOT);
        if root.is_invalid() {
            return None;
        }
        if !IsWindowEnabled(root).as_bool() {
            let owner = title_of(root);
            let modal = GetWindow(root, GW_ENABLEDPOPUP).ok().filter(|p| !p.is_invalid() && *p != root).map(title_of);
            return Some(match modal {
                Some(m) => format!(
                    "nothing was clicked: \"{owner}\" is blocked by the window \"{m}\" in front of it (a modal dialog); \
                     finish or close \"{m}\" first"
                ),
                None => format!("nothing was clicked: \"{owner}\" is disabled (a modal window holds the input); see list_windows"),
            });
        }
        if h != root && !IsWindowEnabled(h).as_bool() {
            return Some("nothing was clicked: that control is disabled (greyed out)".into());
        }
        // A disabled panel (or any window between the control and its top-level window) takes the input away from
        // everything inside it, enabled or not.
        let mut w = h;
        while w != root {
            match windows::Win32::UI::WindowsAndMessaging::GetParent(w) {
                Ok(p) if !p.is_invalid() && p != root => {
                    if !IsWindowEnabled(p).as_bool() {
                        return Some("nothing was clicked: that control is inside a disabled part of its window".into());
                    }
                    w = p;
                }
                _ => break,
            }
        }
        None
    }
}

pub fn list() -> Result<Vec<Value>, String> {
    let fg = foreground();
    let mut out = Vec::new();
    for hwnd in visible(true) {
        unsafe {

            let mut r = RECT::default();
            let _ = GetWindowRect(hwnd, &mut r);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            out.push(json!({
                "hwnd": hwnd.0 as usize,
                "title": title_of(hwnd),
                "pid": pid,
                "process": process_name(pid),
                "x": r.left, "y": r.top, "w": r.right - r.left, "h": r.bottom - r.top,
                "minimized": IsIconic(hwnd).as_bool(),
                "foreground": Some(hwnd) == fg,
            }));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod by_handle_tests {
    use super::{NOTHING_DONE, known, same_owner};

    #[test]
    fn an_exact_window_title_wins_then_front_to_back_order() {
        let wins = [
            serde_json::json!({"hwnd": 7, "title": "Report preview"}),
            serde_json::json!({"hwnd": 4, "title": "REPORT"}),
            serde_json::json!({"hwnd": 1, "title": "Report"}),
        ];
        assert_eq!(super::find_listed(&wins, "Report"), Ok(4));
        assert_eq!(super::find_listed(&wins, "POR"), Ok(7));
        assert_eq!(super::find_listed(&wins, "Notes").unwrap_err(), "no window title contains \"Notes\" (see list_windows)");
    }

    #[test]
    fn a_handle_is_its_window_only_for_the_process_it_was_told_with() {
        assert!(same_owner(Some((40, 1_000)), (40, 1_000)));
        assert!(!same_owner(Some((40, 1_000)), (41, 1_000)), "another process");
        assert!(!same_owner(Some((40, 1_000)), (40, 2_000)), "the same id, used again by a later process");
        assert!(!same_owner(None, (40, 1_000)), "a handle that came without whose it is");
        // A beginning that could not be read is not known: two of them are no match.
        assert!(!same_owner(Some((40, 0)), (40, 0)));
    }

    #[test]
    fn a_handle_names_a_window_only_while_this_desktop_lists_it_under_that_title() {
        let long = "A".repeat(60);
        let listed = vec![(10, "Notes".to_string()), (20, long.clone()), (30, "Other".to_string())];
        assert_eq!(known(&listed, 20, &long), Ok(1));
        // The title as it was told was cut: a longer one that starts the same is the same window, by its handle.
        assert_eq!(known(&listed, 20, &format!("{long}B")), Ok(1));
        // Not listed here: gone, or a window of another desktop, or no window at all.
        for gone in [0, 11, 0xFFFF_FFFF_FFFF] {
            assert!(known(&listed, gone, "Notes").unwrap_err().starts_with(NOTHING_DONE));
        }
        // The handle is another window's by now.
        let e = known(&listed, 30, "Notes").unwrap_err();
        assert!(e.starts_with(NOTHING_DONE) && e.contains("\"Other\" now"), "{e}");
        assert!(known(&[], 10, "Notes").is_err());
    }
}
