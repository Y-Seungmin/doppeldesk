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

/// What a left click on a part of a window's frame (`part`: what WM_NCHITTEST says of the point) asks of the
/// window: Some(command) for its minimize, maximize and close buttons and for a double click on its title bar,
/// Some(None) for the title bar otherwise (nothing but coming to the front), None for a part that is not the
/// frame's to answer (the client area, a border). On the hidden desktop the frame gets no click of its own:
/// mouse messages go to client areas, and the buttons of a standard title bar did nothing (found in the test
/// together, 2026-11-27: a console could not be minimized).
/// A button the window does not have working (greyed out: no minimize or maximize box) does nothing.
fn frame_command(part: isize, zoomed: bool, can_minimize: bool, can_maximize: bool, double: bool) -> Option<Option<usize>> {
    let toggle = if zoomed { SC_RESTORE } else { SC_MAXIMIZE };
    match part {
        HTMINBUTTON => Some(can_minimize.then_some(SC_MINIMIZE)),
        HTMAXBUTTON => Some(can_maximize.then_some(toggle)),
        HTCLOSE => Some(Some(SC_CLOSE)),
        HTCAPTION => Some((double && can_maximize).then_some(toggle)),
        _ => None,
    }
}

const HTCAPTION: isize = 2;
const HTMINBUTTON: isize = 8;
const HTMAXBUTTON: isize = 9;
const HTCLOSE: isize = 20;

/// Which title bar button is drawn at (x, y), if one is: the buttons are in a strip `w` wide and `h` high whose
/// top right corner is the window's (the part of it that shows: `right`, `top`). Three of them (minimize,
/// maximize, close) are each 46 of the strip's 148 parts wide, from the right (Windows 11's sizes; the rest, at
/// the left, is title bar: measured at 125%, a strip of 185 pixels with the buttons 58 apart). The close button
/// alone has the strip to itself.
fn button_drawn(right: i32, top: i32, w: i32, h: i32, three: bool, x: i32, y: i32) -> Option<isize> {
    let [right, top, w, h, x, y] = [right, top, w, h, x, y].map(i64::from);
    if w <= 0 || h <= 0 || x >= right || x < right - w || y < top || y >= top + h {
        return None;
    }
    if !three {
        return Some(HTCLOSE);
    }
    match (right - 1 - x) * 148 / (w * 46) {
        0 => Some(HTCLOSE),
        1 => Some(HTMAXBUTTON),
        2 => Some(HTMINBUTTON),
        _ => None,
    }
}

/// What the point (x, y) on the frame of `h` is, given what the window itself `said` (WM_NCHITTEST). Windows
/// draws the buttons of a standard title bar wider than the window's own answer places them: measured at 125%
/// on a console and a WinForms window, the left 32 pixels of the maximize button answered "minimize", the left
/// of the close button "maximize", and the left of the minimize button "title bar" (found in the test together,
/// 2026-11-27: the restore button minimized). So on a standard frame the button is the one drawn there: the
/// strip DWM reports (DWMWA_CAPTION_BUTTON_BOUNDS: its size; its place is in the window's own DPI, so it is put
/// at the top right corner of the frame that shows, DWMWA_EXTENDED_FRAME_BOUNDS). A window that draws its own
/// title bar (a browser) answers for it itself: there the point is in its client area, and `said` stands.
pub fn frame_part(h: HWND, said: isize, x: i32, y: i32, in_client: bool) -> isize {
    use windows::Win32::Graphics::Dwm::{DWMWA_CAPTION_BUTTON_BOUNDS, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
    if in_client || !(said == HTCAPTION || is_frame_button(said)) {
        return said;
    }
    let (mut strip, mut shows) = (RECT::default(), RECT::default());
    let got = unsafe {
        DwmGetWindowAttribute(h, DWMWA_CAPTION_BUTTON_BOUNDS, &mut strip as *mut _ as _, size_of::<RECT>() as u32).is_ok()
            && DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut shows as *mut _ as _, size_of::<RECT>() as u32).is_ok()
    };
    if !got || strip.right <= strip.left || strip.bottom <= strip.top {
        return said;
    }
    let style = unsafe { GetWindowLongW(h, GWL_STYLE) } as u32;
    let three = style & (WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0) != 0;
    button_drawn(shows.right, shows.top, strip.right - strip.left, strip.bottom - strip.top, three, x, y).unwrap_or(HTCAPTION)
}

/// Whether `part` is one of a title bar's buttons (minimize, maximize, close).
pub fn is_frame_button(part: isize) -> bool {
    matches!(part, HTMINBUTTON | HTMAXBUTTON | HTCLOSE)
}

/// A left click on the frame of the top-level window `h` (`frame_command`). None: not the frame's, click the
/// client area as usual.
pub fn frame_click(h: HWND, part: isize, double: bool) -> Option<Result<(), String>> {
    let (zoomed, style) = unsafe { (IsZoomed(h).as_bool(), GetWindowLongW(h, GWL_STYLE) as u32) };
    let command = frame_command(part, zoomed, style & WS_MINIMIZEBOX.0 != 0, style & WS_MAXIMIZEBOX.0 != 0, double)?;
    // The close button drawn greyed out (or of a window a modal dialog blocks) closes nothing for a person;
    // SC_CLOSE posted all the same would close it. The same refusal as `window close`.
    if command == Some(SC_CLOSE)
        && let Some(why) = close_refused(h, &crate::windows_list::title_of(h))
    {
        return Some(Err(why));
    }
    Some(command.map_or(Ok(()), |sc| syscommand(h, sc)))
}

/// Where a window at `at` (x, y, w, h) is after its frame's `part` was dragged by (dx, dy): the title bar moves
/// it, a border or corner sizes it (never below 120 x 40). None for a part that is not dragged this way.
fn dragged(at: [i32; 4], part: isize, dx: i32, dy: i32) -> Option<[i32; 4]> {
    // Which of its edges go with the pointer: left, top, right, bottom.
    let (l, t, r, b) = match part {
        2 => (1, 1, 1, 1),  // HTCAPTION
        10 => (1, 0, 0, 0), // HTLEFT
        11 => (0, 0, 1, 0), // HTRIGHT
        12 => (0, 1, 0, 0), // HTTOP
        13 => (1, 1, 0, 0), // HTTOPLEFT
        14 => (0, 1, 1, 0), // HTTOPRIGHT
        15 => (0, 0, 0, 1), // HTBOTTOM
        16 => (1, 0, 0, 1), // HTBOTTOMLEFT
        17 => (0, 0, 1, 1), // HTBOTTOMRIGHT
        _ => return None,
    };
    let [x, y, w, h] = at.map(i64::from);
    let (dx, dy) = (dx as i64, dy as i64);
    let (mut left, mut top, mut right, mut bottom) = (x + l * dx, y + t * dy, x + w + r * dx, y + h + b * dy);
    // The edge that was dragged stops where the window would get too small; the other one stays.
    if right - left < 120 {
        if l == 1 && r == 0 { left = right - 120 } else { right = left + 120 }
    }
    if bottom - top < 40 {
        if t == 1 && b == 0 { top = bottom - 40 } else { bottom = top + 40 }
    }
    let fit = |v: i64| v.clamp(i32::MIN as i64, i32::MAX as i64) as i32;
    Some([fit(left), fit(top), fit(right - left), fit(bottom - top)])
}

/// A left drag that began on the frame of the top-level window `h` (`dragged`), by (dx, dy): the window is
/// moved or sized to where the drag ends, in one step (Windows' own moving reads the real mouse, which is the
/// user's). A maximized window stays as it is. None: not the frame's, drag in the client area as usual.
pub fn frame_drag(h: HWND, part: isize, dx: i32, dy: i32) -> Option<Result<(), String>> {
    let [x, y, w, hgt] = dragged(rect(h), part, dx, dy)?;
    raise(h);
    if state(h) != "normal" {
        return Some(Ok(()));
    }
    let moved = unsafe { SetWindowPos(h, None, x, y, w, hgt, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS) };
    Some(moved.map_err(|e| format!("SetWindowPos: {e}")))
}

/// The windows in front of `h` that it has to pass to be in front of its own kind, front to back: shown, not
/// minimized, of the same always-on-top kind (tooltips and overlays stay above a normal window whatever it
/// does), and not its own (owned windows stay above their owner).
fn in_the_way(h: HWND) -> Vec<HWND> {
    let on_top = topmost(h);
    let before = crate::windows_list::visible(false).into_iter().take_while(|&w| w != h);
    before.filter(|&w| unsafe { !IsIconic(w).as_bool() } && topmost(w) == on_top && !owned_by(w, h)).collect()
}

/// Put `h` in front of the windows of its kind in this desktop's Z order, as a click on it would. Nothing is
/// activated (activation is user-wide), and nothing waits for a program that hangs (the read-back decides).
/// Windows is asked for the top first. It moves a window there only for a process that may set the foreground
/// window (SetWindowPos's documentation), which no process is on a desktop without input, and says the call
/// worked all the same: a browser stayed behind the consoles (found in the test together, 2026-11-27; measured:
/// with or without SWP_ASYNCWINDOWPOS or SWP_NOSENDCHANGING, BringWindowToTop and activating all left it where
/// it was). Moving a window back needs no such leave, so what is in front of it is put right behind it,
/// back-most first: those windows keep their order.
pub fn raise(h: HWND) {
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
    unsafe {
        let _ = SetWindowPos(h, Some(HWND_TOP), 0, 0, 0, 0, flags);
        for w in in_the_way(h).into_iter().rev() {
            let _ = SetWindowPos(w, Some(h), 0, 0, 0, 0, flags);
        }
    }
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

pub fn act(window: &str, hwnd: Option<u64>, owner: Option<(u32, u64)>, op: WindowOp, want: Option<[i32; 4]>) -> Result<String, String> {
    let h = match hwnd {
        // Named by handle: that very window, if this desktop still has it under that title.
        Some(n) => crate::windows_list::by_handle(n, window, owner)?,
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
                    // Still minimized: it is in front of nothing, whatever the Z order says.
                    if !wait(|| !IsIconic(h).as_bool()) {
                        return Err(unchanged(h, "restore"));
                    }
                }
                raise(h);
                // In front of every window of its own kind.
                if wait(|| in_the_way(h).is_empty()) { Ok(format!("{} (in front)", shown(h))) } else { Err(unchanged(h, "come to the front")) }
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
    use super::{button_drawn, dragged, frame_command, near, SC_CLOSE, SC_MAXIMIZE, SC_MINIMIZE, SC_RESTORE};

    #[test]
    fn a_title_bar_button_is_the_one_drawn_at_the_point() {
        // A console at 125%: the frame that shows ends at 1358, the strip is 185 x 37.
        let at = |x, y| button_drawn(1358, 128, 185, 37, true, x, y);
        assert_eq!((at(1357, 128), at(1300, 164)), (Some(20), Some(20)));
        assert_eq!((at(1299, 140), at(1243, 140)), (Some(9), Some(9)));
        // Where the window itself answered "minimize" (1225..1268): the maximize button is drawn from 1243 on.
        assert_eq!((at(1250, 140), at(1242, 140), at(1185, 140)), (Some(9), Some(8), Some(8)));
        // Beside the buttons: the rest of the strip and left of it, right of it, above, below.
        assert_eq!((at(1184, 140), at(1172, 140), at(1358, 140), at(1300, 127), at(1300, 165)), (None, None, None, None, None));
        // The close button alone; no strip at all.
        assert_eq!(button_drawn(1358, 128, 60, 37, false, 1300, 140), Some(20));
        assert_eq!(button_drawn(1358, 128, 0, 37, true, 1300, 140), None);
        // Numbers no window has do not overflow.
        assert_eq!(button_drawn(i32::MAX, i32::MIN, i32::MAX, i32::MAX, true, 0, 0), None);
        assert_eq!(button_drawn(i32::MIN, i32::MAX, i32::MAX, i32::MAX, true, 0, 0), None);
        assert_eq!(button_drawn(i32::MAX, i32::MIN, i32::MAX, i32::MAX, true, 5, i32::MIN), None);
        assert_eq!(button_drawn(i32::MAX, i32::MIN, i32::MAX, i32::MAX, true, i32::MAX - 5, i32::MIN), Some(20));
    }

    #[test]
    fn a_click_on_the_frame_is_its_buttons_command() {
        let (caption, min, max, close, client, border) = (2, 8, 9, 20, 1, 10);
        assert_eq!(frame_command(min, false, true, true, false), Some(Some(SC_MINIMIZE)));
        assert_eq!(frame_command(max, false, true, true, false), Some(Some(SC_MAXIMIZE)));
        assert_eq!(frame_command(max, true, true, true, false), Some(Some(SC_RESTORE)));
        assert_eq!(frame_command(close, false, true, true, true), Some(Some(SC_CLOSE)));
        // A button that is greyed out takes the click and does nothing.
        assert_eq!((frame_command(min, false, false, true, false), frame_command(max, false, true, false, false)), (Some(None), Some(None)));
        // The title bar: a click only brings the window forward, a double click maximizes or restores it,
        // when it can be maximized at all.
        assert_eq!(frame_command(caption, false, true, true, false), Some(None));
        assert_eq!(frame_command(caption, false, true, true, true), Some(Some(SC_MAXIMIZE)));
        assert_eq!(frame_command(caption, true, true, true, true), Some(Some(SC_RESTORE)));
        assert_eq!(frame_command(caption, false, true, false, true), Some(None));
        assert!(super::is_frame_button(min) && super::is_frame_button(max) && super::is_frame_button(close));
        assert!(!super::is_frame_button(caption) && !super::is_frame_button(client) && !super::is_frame_button(border));
        // Not the frame's: the client area, a border, nowhere, an error.
        for part in [client, border, 0, -1, -2] {
            assert_eq!(frame_command(part, false, true, true, true), None, "{part}");
        }
    }

    #[test]
    fn a_drag_on_the_frame_moves_or_sizes_the_window() {
        let at = [100, 100, 800, 600];
        assert_eq!(dragged(at, 2, 30, -40), Some([130, 60, 800, 600])); // the title bar: moved, same size
        assert_eq!(dragged(at, 11, 50, 99), Some([100, 100, 850, 600])); // right border: only wider
        assert_eq!(dragged(at, 10, 50, 99), Some([150, 100, 750, 600])); // left border: its right edge stays
        assert_eq!(dragged(at, 13, -10, -20), Some([90, 80, 810, 620])); // top-left corner
        assert_eq!(dragged(at, 17, -10, -20), Some([100, 100, 790, 580])); // bottom-right corner
        // Never smaller than a window can be handled: the dragged edge stops, the other one stays.
        assert_eq!(dragged(at, 10, 5000, 0), Some([780, 100, 120, 600]));
        assert_eq!(dragged(at, 11, -5000, 0), Some([100, 100, 120, 600]));
        assert_eq!(dragged(at, 12, 0, 5000), Some([100, 660, 800, 40]));
        assert_eq!(dragged(at, 15, 0, -5000), Some([100, 100, 800, 40]));
        assert!(dragged(at, 2, i32::MAX, i32::MIN).is_some());
        // The client area and the buttons are not dragged this way.
        for part in [1, 8, 9, 20, 0, -1] {
            assert_eq!(dragged(at, part, 10, 10), None, "{part}");
        }
    }

    #[test]
    fn rect_read_back_allows_two_pixels() {
        assert!(near([10, 10, 800, 600], [11, 9, 802, 600]));
        assert!(!near([10, 10, 800, 600], [10, 10, 790, 600]));
        assert!(!near([i32::MIN, 0, 800, 600], [0, 0, 800, 600]));
        assert!(!near([i32::MAX, 0, 800, 600], [i32::MIN, 0, 800, 600]));
    }
}
