//! Where the caret of the window in front is, for a window viewer while a person has control: it draws what the
//! person's IME is composing there. The composition stays in the viewer (only what is committed is typed), so
//! only the caret's place is told, never any text.

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{AccessibleObjectFromWindow, IAccessible};
use windows::Win32::UI::HiDpi::{GetWindowDpiAwarenessContext, SetThreadDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GUITHREADINFO, GetAncestor, GetGUIThreadInfo, GetWindowRect, GetWindowThreadProcessId, OBJID_CARET};
use windows::core::Interface;

/// The caret of the window in front, in screen pixels (left, top, right, bottom), or None when it does not say
/// where it is. First the system caret of that window's thread (Win32 edit boxes, rich edits): asked of the
/// thread, since on the hidden desktop there is no foreground window to ask of. Else the caret its focus tells
/// MSAA (Chromium and Electron draw their own caret and tell it there). A WPF box tells neither (measured
/// 2026-11-30, docs/design/ime-caret.md): the viewer then puts the composition elsewhere.
pub fn find() -> Option<[i32; 4]> {
    let top = crate::windows_list::foreground()?;
    // 0: the window closed after it was picked; GetGUIThreadInfo(0) would be the user's foreground thread.
    let tid = unsafe { GetWindowThreadProcessId(top, None) };
    if tid == 0 {
        return None;
    }
    let mut gti = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    unsafe { GetGUIThreadInfo(tid, &mut gti) }.ok()?;
    if !gti.hwndCaret.is_invalid()
        && let Some(r) = on_screen(gti.hwndCaret, gti.rcCaret).filter(|r| caret_like(*r))
    {
        return Some(r);
    }
    msaa(if gti.hwndFocus.is_invalid() { top } else { gti.hwndFocus }).filter(|r| caret_like(*r))
}

/// What a caret can be: a thin upright bar, of some height. Anything else (nothing, a rectangle of zeros, a
/// whole window) is no caret.
fn caret_like(r: [i32; 4]) -> bool {
    let (w, h) = (r[2] as i64 - r[0] as i64, r[3] as i64 - r[1] as i64);
    (0..=64).contains(&w) && (1..=1000).contains(&h)
}

/// A caret rectangle in the client area of `h` (in the window's own units) in screen pixels. A window that does not
/// know DPI is drawn larger by the system, and its caret is in its own units: it is taken to the screen in those
/// (ClientToScreen in the window's DPI context), then to the physical pixels the pictures are in by the window's
/// top-level rectangle as the window sees it and as the screen has it. (LogicalToPhysicalPointForPerMonitorDPI
/// would do that last step, but fails for every point on the hidden desktop: measured 2026-11-30.)
fn on_screen(h: HWND, r: RECT) -> Option<[i32; 4]> {
    let (mut a, mut z) = (POINT { x: r.left, y: r.top }, POINT { x: r.right, y: r.bottom });
    let top = unsafe { GetAncestor(h, GA_ROOT) };
    let (mut physical, mut logical) = (RECT::default(), RECT::default());
    unsafe {
        GetWindowRect(top, &mut physical).ok()?;
        let was = SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(h));
        let ok = ClientToScreen(h, &mut a).as_bool() && ClientToScreen(h, &mut z).as_bool() && GetWindowRect(top, &mut logical).is_ok();
        if !was.is_invalid() {
            SetThreadDpiAwarenessContext(was);
        }
        if !ok {
            return None;
        }
    }
    let (a, z) = (scaled(a, logical, physical)?, scaled(z, logical, physical)?);
    Some([a.0, a.1, z.0, z.1])
}

/// A point of the screen in a window's own units (`logical`: the window's rectangle in those) in physical pixels
/// (`physical`: the same rectangle in them), to the nearest pixel.
fn scaled(p: POINT, logical: RECT, physical: RECT) -> Option<(i32, i32)> {
    let one = |v: i32, l0: i32, l1: i32, p0: i32, p1: i32| -> Option<i32> {
        let (lw, pw) = (l1 as i64 - l0 as i64, p1 as i64 - p0 as i64);
        (lw > 0 && pw > 0).then(|| (p0 as i64 + ((v as i64 - l0 as i64) * pw * 2 + lw).div_euclid(lw * 2)).clamp(i32::MIN as i64, i32::MAX as i64) as i32)
    };
    Some((one(p.x, logical.left, logical.right, physical.left, physical.right)?, one(p.y, logical.top, logical.bottom, physical.top, physical.bottom)?))
}

/// The caret `h` tells MSAA (OBJID_CARET), in screen pixels. A call into the window's program, so asked only
/// while a person has control, and not more often than `live` asks.
fn msaa(h: HWND) -> Option<[i32; 4]> {
    let mut p: *mut core::ffi::c_void = std::ptr::null_mut();
    unsafe { AccessibleObjectFromWindow(h, OBJID_CARET.0 as u32, &IAccessible::IID, &mut p) }.ok()?;
    if p.is_null() {
        return None;
    }
    let acc = unsafe { IAccessible::from_raw(p) };
    let (mut l, mut t, mut w, mut ht) = (0, 0, 0, 0);
    unsafe { acc.accLocation(&mut l, &mut t, &mut w, &mut ht, &VARIANT::from(0i32)) }.ok()?;
    Some([l, t, l.saturating_add(w), t.saturating_add(ht)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_thin_upright_bar_is_a_caret() {
        assert!(caret_like([178, 116, 179, 146]), "a Win32 edit's");
        assert!(caret_like([173, 129, 173, 168]), "none wide (VS Code's)");
        assert!(!caret_like([0, 0, 0, 0]), "MSAA's when there is none");
        assert!(!caret_like([5, 5, 6, 5]), "no height");
        assert!(!caret_like([0, 0, 800, 600]), "a window");
        assert!(!caret_like([10, 20, 9, 40]), "turned round");
    }

    #[test]
    fn a_point_in_a_window_s_own_units_is_scaled_to_the_screen_by_its_rectangle() {
        // A window that does not know DPI, at 125 %: (86, 114) of its units, its rectangle 40..940 x 40..640 of
        // them and 50..1175 x 50..800 of the screen's (measured: its caret after "abc" at 107, the text box at 60).
        let (logical, physical) = (RECT { left: 40, top: 40, right: 940, bottom: 640 }, RECT { left: 50, top: 50, right: 1175, bottom: 800 });
        assert_eq!(scaled(POINT { x: 86, y: 114 }, logical, physical), Some((108, 143)));
        // One that knows DPI: the same.
        assert_eq!(scaled(POINT { x: 319, y: 264 }, physical, physical), Some((319, 264)));
        // Left of the window (a caret scrolled out of its box) stays left of it.
        assert_eq!(scaled(POINT { x: 30, y: 40 }, logical, physical), Some((38, 50)));
        // A window with no size: none.
        assert_eq!(scaled(POINT { x: 1, y: 1 }, RECT { left: 5, top: 5, right: 5, bottom: 9 }, physical), None);
    }
}
