//! The `window` action: restore, minimize, maximize, raise, close or move a top-level window, the way its title bar
//! buttons do (WM_SYSCOMMAND / WM_CLOSE, so the app sees its usual resize events), then read the window back.
//! A minimized window shows UI Automation only its title bar, so restoring it comes before anything else.
//! Nothing is activated: activation is user-wide, and on the hidden desktop it must not reach the user's windows.

use std::time::{Duration, Instant};

use doppel_proto::WindowOp;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::WindowsAndMessaging::{
    CS_NOCLOSE, GCL_STYLE, GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetClassLongPtrW, GetMenuState, GetSystemMenu, GetWindow, GetWindowLongW,
    GetWindowRect, HWND_TOP, IsIconic, IsWindow, IsWindowVisible, IsZoomed, MF_BYCOMMAND, MF_DISABLED,
    MF_GRAYED, PostMessageW, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
    WS_CAPTION, WS_EX_TOPMOST, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SYSMENU,
};

const WM_SYSCOMMAND: u32 = 0x0112;
const SC_MINIMIZE: usize = 0xF020;
const SC_MAXIMIZE: usize = 0xF030;
const SC_RESTORE: usize = 0xF120;
const SC_CLOSE: usize = 0xF060;
/// How long the app gets to act on the request before the read-back decides.
const SETTLE: Duration = Duration::from_millis(1500);

fn title(h: HWND) -> String {
    crate::windows_list::title_of(h)
}

fn rect(h: HWND) -> [i32; 4] {
    let mut r = RECT::default();
    let _ = unsafe { GetWindowRect(h, &mut r) };
    [r.left, r.top, r.right - r.left, r.bottom - r.top]
}

fn state(h: HWND) -> &'static str {
    unsafe {
        if IsIconic(h).as_bool() {
            "minimized"
        } else if IsZoomed(h).as_bool() {
            "maximized"
        } else {
            "normal"
        }
    }
}

fn topmost(h: HWND) -> bool {
    unsafe { GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 }
}

fn syscommand(h: HWND, sc: usize) -> Result<(), String> {
    unsafe { PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(sc), LPARAM(0)) }.map_err(|e| format!("PostMessage: {e}"))
}

fn wait(mut done: impl FnMut() -> bool) -> bool {
    let t0 = Instant::now();
    loop {
        if done() {
            return true;
        }
        if t0.elapsed() > SETTLE {
            return done();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn near(a: [i32; 4], b: [i32; 4]) -> bool {
    a.iter().zip(b.iter()).all(|(&x, &y)| (x as i64 - y as i64).abs() <= 2)
}

/// Back to normal (not minimized, not maximized). A window minimized from maximized comes back maximized from one
/// SC_RESTORE, so a second one follows. False when it did not get there (or closed instead).
unsafe fn restore_normal(h: HWND) -> Result<bool, String> {
    unsafe {
        if IsIconic(h).as_bool() {
            syscommand(h, SC_RESTORE)?;
            wait(|| !IsIconic(h).as_bool() || !IsWindow(Some(h)).as_bool());
        }
        if IsWindow(Some(h)).as_bool() && IsZoomed(h).as_bool() {
            syscommand(h, SC_RESTORE)?;
        }
        Ok(wait(|| state(h) == "normal" || !IsWindow(Some(h)).as_bool()) && IsWindow(Some(h)).as_bool())
    }
}

/// Whether `w` is owned by `h`, directly or through other owned windows: owned windows stay above their owner.
fn owned_by(w: HWND, h: HWND) -> bool {
    let mut o = w;
    for _ in 0..16 {
        o = unsafe { GetWindow(o, GW_OWNER) }.unwrap_or_default();
        if o.is_invalid() {
            return false;
        }
        if o == h {
            return true;
        }
    }
    false
}

/// Why the window's own close button would not close it now, if it would not: a modal dialog of its own holds the
/// input, its class has no close (CS_NOCLOSE), or the app greyed out Close in its window menu.
fn close_refused(h: HWND, name: &str) -> Option<String> {
    unsafe {
        if !IsWindowEnabled(h).as_bool() {
            return Some(
                crate::windows_list::click_blocked(h)
                    .map(|why| why.replacen("nothing was clicked", "not closed", 1))
                    .unwrap_or_else(|| format!("not closed: \"{name}\" is disabled (a modal window holds the input)")),
            );
        }
        // No window menu (WS_SYSMENU) or no title bar (WS_CAPTION) means no close button either.
        let no_close = GetClassLongPtrW(h, GCL_STYLE) as u32 & CS_NOCLOSE.0 != 0
            || GetWindowLongW(h, GWL_STYLE) as u32 & WS_SYSMENU.0 == 0
            || GetWindowLongW(h, GWL_STYLE) as u32 & WS_CAPTION.0 != WS_CAPTION.0; // no title bar to hold the button
        let menu = GetSystemMenu(h, false);
        let greyed = !menu.is_invalid() && {
            // Not there at all (removed from the window menu) also turns the close button off.
            let st = GetMenuState(menu, SC_CLOSE as u32, MF_BYCOMMAND);
            st == u32::MAX || st & (MF_GRAYED.0 | MF_DISABLED.0) != 0
        };
        (no_close || greyed).then(|| {
            format!(
                "not closed: \"{name}\" has no close button or has it turned off; close it the app's own way (its own \
                 button or menu, or the key alt+f4 if it takes it)"
            )
        })
    }
}

pub fn act(window: &str, hwnd: Option<u64>, op: WindowOp, want: Option<[i32; 4]>) -> Result<String, String> {
    let h = match hwnd {
        // Named by handle: that very window, if this desktop still has it under that title.
        Some(n) => crate::windows_list::by_handle(n, window)?,
        // An empty title matches every window: never close or move whichever happens to be in front.
        None if window.trim().is_empty() => return Err("name the window: part of its title (see list_windows)".into()),
        None => crate::windows_list::find(window)?,
    };
    let name = title(h);
    let shown = |h: HWND| format!("\"{name}\" is now {} at [{}]", state(h), rect(h).map(|v| v.to_string()).join(","));
    let unchanged = |h: HWND, what: &str| {
        format!(
            "\"{name}\" did not {what}: it is still {} at [{}] (the app refused it, or a dialog of its own is in the way; see list_windows)",
            state(h),
            rect(h).map(|v| v.to_string()).join(",")
        )
    };
    let out = unsafe {
        match op {
            // Named by handle, it is the button of a minimized window that was pressed (in a viewer): a window
            // that is not minimized any more is left as it is, and one that is comes back as it was before
            // (maximized, if it was), as from a taskbar.
            WindowOp::Restore if hwnd.is_some() => {
                if !IsIconic(h).as_bool() {
                    return Err(format!("{}\"{name}\" is not minimized", crate::windows_list::NOTHING_DONE));
                }
                syscommand(h, SC_RESTORE)?;
                let back = || !IsIconic(h).as_bool() || !IsWindow(Some(h)).as_bool();
                if wait(back) { Ok(shown(h)) } else { Err(unchanged(h, "restore")) }
            }
            WindowOp::Restore => {
                if state(h) == "normal" {
                    return Ok(format!("\"{name}\" was already normal at [{}]", rect(h).map(|v| v.to_string()).join(",")));
                }
                if restore_normal(h)? { Ok(shown(h)) } else { Err(unchanged(h, "restore")) }
            }
            WindowOp::Minimize => {
                if GetWindowLongW(h, GWL_STYLE) as u32 & WS_MINIMIZEBOX.0 == 0 {
                    return Err(format!("not minimized: \"{name}\" has no minimize button"));
                }
                syscommand(h, SC_MINIMIZE)?;
                if wait(|| IsIconic(h).as_bool()) { Ok(shown(h)) } else { Err(unchanged(h, "minimize")) }
            }
            WindowOp::Maximize => {
                if GetWindowLongW(h, GWL_STYLE) as u32 & WS_MAXIMIZEBOX.0 == 0 {
                    return Err(format!("not maximized: \"{name}\" has no maximize button"));
                }
                syscommand(h, SC_MAXIMIZE)?;
                if wait(|| IsZoomed(h).as_bool()) { Ok(shown(h)) } else { Err(unchanged(h, "maximize")) }
            }
            WindowOp::Front => {
                if IsIconic(h).as_bool() {
                    syscommand(h, SC_RESTORE)?;
                    wait(|| !IsIconic(h).as_bool());
                }
                // Async: a window whose program hangs must not hang the guest; the read-back below decides.
                let _ = SetWindowPos(h, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
                // In front of every window of its own kind: always-on-top ones (tooltips, overlays) stay above a
                // normal window whatever it does, and its own tool windows stay above it.
                let on_top = topmost(h);
                let front = || {
                    crate::windows_list::visible(false)
                        .into_iter()
                        .find(|&w| !IsIconic(w).as_bool() && topmost(w) == on_top && !owned_by(w, h))
                        == Some(h)
                };
                if wait(front) { Ok(format!("{} (in front)", shown(h))) } else { Err(unchanged(h, "come to the front")) }
            }
            WindowOp::Close => {
                if let Some(why) = close_refused(h, &name) {
                    return Err(why);
                }
                // What its close button sends (an app may handle it apart from WM_CLOSE, e.g. hide to the tray).
                syscommand(h, SC_CLOSE)?;
                // The window itself must be gone or hidden; a title it dropped is not a close.
                return if wait(|| !IsWindow(Some(h)).as_bool() || !IsWindowVisible(h).as_bool()) {
                    Ok(if IsWindow(Some(h)).as_bool() {
                        format!("\"{name}\" closed its window (hidden; the program may still run, e.g. in the tray)")
                    } else {
                        format!("\"{name}\" closed")
                    })
                } else {
                    Err(format!(
                        "\"{name}\" is still open: it may be asking something first (save changes?); look with list_windows or ui_tree"
                    ))
                };
            }
            WindowOp::Move => {
                let [x, y, w, hgt] = want.ok_or("move needs x, y, w and h")?;
                if w < 50 || hgt < 30 {
                    return Err("move needs w of at least 50 and h of at least 30".into());
                }
                if state(h) != "normal" && !restore_normal(h)? {
                    return Err(unchanged(h, "restore before the move"));
                }
                SetWindowPos(h, None, x, y, w, hgt, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS)
                    .map_err(|e| format!("SetWindowPos: {e}"))?;
                if wait(|| state(h) == "normal" && near(rect(h), [x, y, w, hgt])) {
                    Ok(shown(h))
                } else {
                    Err(format!(
                        "\"{name}\" did not take [{x},{y},{w},{hgt}]: it is {} at [{}] (it may keep a minimum or fixed size)",
                        state(h),
                        rect(h).map(|v| v.to_string()).join(",")
                    ))
                }
            }
        }
    };
    // A window that closed itself instead (some do on restore) has no state or place to report.
    if !unsafe { IsWindow(Some(h)) }.as_bool() {
        return Err(format!("\"{name}\" is gone: the window closed instead of doing \"{}\"", op.name()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::near;

    #[test]
    fn rect_read_back_allows_two_pixels() {
        assert!(near([10, 10, 800, 600], [11, 9, 802, 600]));
        assert!(!near([10, 10, 800, 600], [10, 10, 790, 600]));
        assert!(!near([i32::MIN, 0, 800, 600], [0, 0, 800, 600]));
        assert!(!near([i32::MAX, 0, 800, 600], [i32::MIN, 0, 800, 600]));
    }
}
