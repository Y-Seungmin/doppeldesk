//! The `window` action: restore, minimize, maximize, raise, close or move a top-level window, the way its title bar
//! buttons do (WM_SYSCOMMAND / WM_CLOSE, so the app sees its usual resize events), then read the window back.
//! A minimized window shows UI Automation only its title bar, so restoring it comes before anything else.
//! Nothing is activated: activation is user-wide, and on the hidden desktop it must not reach the user's windows.

use std::time::{Duration, Instant};

use doppel_proto::WindowOp;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowLongW, GetWindowRect, GetWindowTextW, HWND_TOP, IsIconic, IsWindow, IsWindowVisible, IsZoomed,
    PostMessageW, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos, WS_EX_TOPMOST,
};

const WM_CLOSE: u32 = 0x0010;
const WM_SYSCOMMAND: u32 = 0x0112;
const SC_MINIMIZE: usize = 0xF020;
const SC_MAXIMIZE: usize = 0xF030;
const SC_RESTORE: usize = 0xF120;
/// How long the app gets to act on the request before the read-back decides.
const SETTLE: Duration = Duration::from_millis(1500);

fn title(h: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(h, &mut buf) }.max(0);
    String::from_utf16_lossy(&buf[..n as usize])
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

pub fn act(window: &str, op: WindowOp, want: Option<[i32; 4]>) -> Result<String, String> {
    // An empty title matches every window: never close or move whichever happens to be in front.
    if window.trim().is_empty() {
        return Err("name the window: part of its title (see list_windows)".into());
    }
    let h = crate::windows_list::find(window)?;
    let name = title(h);
    let shown = |h: HWND| format!("\"{name}\" is now {} at [{}]", state(h), rect(h).map(|v| v.to_string()).join(","));
    let unchanged = |h: HWND, what: &str| {
        format!(
            "\"{name}\" did not {what}: it is still {} at [{}] (the app refused it, or a dialog of its own is in the way; see list_windows)",
            state(h),
            rect(h).map(|v| v.to_string()).join(",")
        )
    };
    unsafe {
        match op {
            WindowOp::Restore => {
                if state(h) == "normal" {
                    return Ok(format!("\"{name}\" was already normal at [{}]", rect(h).map(|v| v.to_string()).join(",")));
                }
                syscommand(h, SC_RESTORE)?;
                // A window minimized from maximized comes back maximized: one more restore makes it normal.
                if wait(|| !IsIconic(h).as_bool()) && IsZoomed(h).as_bool() {
                    syscommand(h, SC_RESTORE)?;
                }
                if wait(|| state(h) == "normal") { Ok(shown(h)) } else { Err(unchanged(h, "restore")) }
            }
            WindowOp::Minimize => {
                syscommand(h, SC_MINIMIZE)?;
                if wait(|| IsIconic(h).as_bool()) { Ok(shown(h)) } else { Err(unchanged(h, "minimize")) }
            }
            WindowOp::Maximize => {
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
                // normal window whatever it does.
                let on_top = topmost(h);
                let front = || {
                    crate::windows_list::visible(false).into_iter().find(|&w| !IsIconic(w).as_bool() && topmost(w) == on_top) == Some(h)
                };
                if wait(front) { Ok(format!("{} (in front)", shown(h))) } else { Err(unchanged(h, "come to the front")) }
            }
            WindowOp::Close => {
                // Its close button does nothing while a modal dialog of its own holds the input; neither may this.
                if !IsWindowEnabled(h).as_bool() {
                    return Err(crate::windows_list::click_blocked(h)
                        .map(|why| why.replacen("nothing was clicked", "not closed", 1))
                        .unwrap_or_else(|| format!("not closed: \"{name}\" is disabled (a modal window holds the input)")));
                }
                PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)).map_err(|e| format!("PostMessage: {e}"))?;
                // The window itself must be gone or hidden; a title it dropped is not a close.
                if wait(|| !IsWindow(Some(h)).as_bool() || !IsWindowVisible(h).as_bool()) {
                    Ok(if IsWindow(Some(h)).as_bool() {
                        format!("\"{name}\" closed its window (hidden; the program may still run, e.g. in the tray)")
                    } else {
                        format!("\"{name}\" closed")
                    })
                } else {
                    Err(format!(
                        "\"{name}\" is still open: it may be asking something first (save changes?); look with list_windows or ui_tree"
                    ))
                }
            }
            WindowOp::Move => {
                let [x, y, w, hgt] = want.ok_or("move needs x, y, w and h")?;
                if w < 50 || hgt < 30 {
                    return Err("move needs w of at least 50 and h of at least 30".into());
                }
                if state(h) != "normal" {
                    syscommand(h, SC_RESTORE)?;
                    wait(|| state(h) == "normal");
                }
                SetWindowPos(h, None, x, y, w, hgt, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS)
                    .map_err(|e| format!("SetWindowPos: {e}"))?;
                if wait(|| near(rect(h), [x, y, w, hgt])) {
                    Ok(shown(h))
                } else {
                    Err(format!(
                        "\"{name}\" did not take [{x},{y},{w},{hgt}]: it is at [{}] (it may keep a minimum or fixed size)",
                        rect(h).map(|v| v.to_string()).join(",")
                    ))
                }
            }
        }
    }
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
