//! Where the caret of the window in front is, for a window viewer while a person has control: it draws what the
//! person's IME is composing there. The composition stays in the viewer (only what is committed is typed), so
//! only the caret's place is told, never any text.

use std::sync::{Condvar, Mutex, MutexGuard, Once};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{AccessibleObjectFromWindow, IAccessible};
use windows::Win32::UI::HiDpi::{GetWindowDpiAwarenessContext, SetThreadDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GUITHREADINFO, GetAncestor, GetGUIThreadInfo, GetWindowRect, GetWindowThreadProcessId, IsChild, OBJID_CARET};
use windows::core::Interface;

/// How long a caret that was found is good for, from when it was asked for. While a person has control it is
/// asked for every 100 ms and found at once; one asked for longer ago than this was looked for in a program that
/// did not answer (or still does not), and the caret may have moved since.
const FRESH: Duration = Duration::from_millis(400);

/// What a look found: in which epoch and when it was asked for, the window typing went to then (`target_of`), and
/// the caret.
#[derive(Clone, Copy)]
struct Found {
    epoch: u64,
    asked: Instant,
    target: Option<isize>,
    caret: Option<[i32; 4]>,
}

/// The asks for the caret and what was found, between the viewer loop and the thread that looks (`ask`).
struct Looks {
    /// When it was asked for and in which epoch, while that is not answered yet (being looked into, or about to
    /// be).
    asked: Option<(Instant, u64)>,
    /// Counts the times nobody had control any more (`forget`).
    epoch: u64,
    found: Option<Found>,
}

impl Looks {
    /// Asked for at `now`: true when the looking thread is to be woken. Not while the last ask is still being
    /// looked into: asks do not pile up behind a program that does not answer.
    fn ask(&mut self, now: Instant) -> bool {
        self.asked.is_none() && self.asked.replace((now, self.epoch)).is_none()
    }

    /// What a look that was asked for in `epoch` at `asked` found.
    fn answered(&mut self, epoch: u64, asked: Instant, target: Option<isize>, caret: Option<[i32; 4]>) {
        self.asked = None;
        self.found = Some(Found { epoch, asked, target, caret });
    }

    /// The caret found, if it is one for now (`now`, typing going to `target`): of a look asked for since anybody
    /// last had control, not longer ago than FRESH, for the window typing goes to now. The one place that judges
    /// a found caret.
    fn found(&self, now: Instant, target: Option<isize>) -> Option<[i32; 4]> {
        let f = self.found?;
        let fresh = now.saturating_duration_since(f.asked) <= FRESH;
        (f.epoch == self.epoch && fresh && target.is_some() && f.target == target).then_some(f.caret).flatten()
    }

    fn forget(&mut self) {
        self.epoch += 1;
        self.found = None;
    }
}

static LOOKS: Mutex<Looks> = Mutex::new(Looks { asked: None, epoch: 0, found: None });
static WAKE: Condvar = Condvar::new();

fn looks() -> MutexGuard<'static, Looks> {
    LOOKS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Have the caret looked for on a thread of its own (one, made at the first ask): MSAA is a call into the window's
/// program, which may answer late or never, and the viewer loop that asks serves the terminal viewer too. A
/// program that does not answer holds up that thread only; it is not asked again until it has answered.
pub fn ask() {
    static LOOKER: Once = Once::new();
    LOOKER.call_once(|| {
        std::thread::spawn(|| {
            unsafe {
                let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); // MSAA
            }
            loop {
                let (epoch, asked) = {
                    let mut l = looks();
                    loop {
                        match l.asked {
                            Some((t, epoch)) => break (epoch, t),
                            None => l = WAKE.wait(l).unwrap_or_else(|e| e.into_inner()),
                        }
                    }
                };
                // The target once, before the lock: the caret is looked for in it and recorded with it.
                let input = input().map(|(top, gti)| (target_of(top, gti), gti));
                let caret = input.and_then(|(target, gti)| find(HWND(target as *mut _), gti));
                looks().answered(epoch, asked, input.map(|(target, _)| target), caret);
            }
        });
    });
    if looks().ask(Instant::now()) {
        WAKE.notify_one();
    }
}

/// The caret last found, if it is one for now (`Looks::found`).
pub fn found() -> Option<[i32; 4]> {
    let target = input().map(|(top, gti)| target_of(top, gti));
    looks().found(Instant::now(), target)
}

/// Nobody has control any more: what was found is let go of, and so is what a look asked for before finds.
pub fn forget() {
    looks().forget();
}

/// Where typing goes on the agent desktop: the window in front, and its thread's state (focus, caret). Asked of
/// the thread, since on the hidden desktop there is no foreground window to ask of. Nothing here waits on the
/// window's program.
fn input() -> Option<(HWND, GUITHREADINFO)> {
    let top = crate::windows_list::foreground()?;
    // 0: the window closed after it was picked; GetGUIThreadInfo(0) would be the user's foreground thread.
    let tid = unsafe { GetWindowThreadProcessId(top, None) };
    if tid == 0 {
        return None;
    }
    let mut gti = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    unsafe { GetGUIThreadInfo(tid, &mut gti) }.ok()?;
    Some((top, gti))
}

/// The window typing goes to: the focus, or the window in front where its thread has none. On the hidden desktop the
/// one keys are sent to (`hidden_input::typing_target`): there, with no focus, it is the control clicked last.
fn target_of(top: HWND, gti: GUITHREADINFO) -> isize {
    if crate::HIDDEN.load(std::sync::atomic::Ordering::Relaxed)
        && let Some(h) = crate::hidden_input::typing_target()
    {
        return h.0 as isize;
    }
    (if gti.hwndFocus.is_invalid() { top } else { gti.hwndFocus }).0 as isize
}

/// The caret in `focus`, where typing goes (`target_of` of `input`; `gti`: the state of the front window's thread),
/// in screen pixels (left, top, right, bottom), or None when it does not say where it is. First the system caret of
/// that thread (Win32 edit boxes, rich edits), when it is in `focus` (in it, or in a window inside it; one left in
/// another child is not where typing goes); else the caret `focus` tells MSAA (Chromium and Electron draw their own caret and tell it there). A WPF box tells neither
/// (measured 2026-11-30, docs/design/ime-caret.md): the viewer then puts the composition elsewhere.
fn find(focus: HWND, gti: GUITHREADINFO) -> Option<[i32; 4]> {
    if !gti.hwndCaret.is_invalid()
        && (gti.hwndCaret == focus || unsafe { IsChild(focus, gti.hwndCaret) }.as_bool())
        && let Some(r) = on_screen(gti.hwndCaret, gti.rcCaret).filter(|r| caret_like(*r))
    {
        return Some(r);
    }
    msaa(focus).filter(|r| caret_like(*r))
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
    fn a_caret_found_is_kept_only_for_now_and_asks_do_not_pile_up() {
        let t = Instant::now();
        let ms = |n| t + Duration::from_millis(n);
        let mut l = Looks { asked: None, epoch: 0, found: None };
        // One look at a time: asked again while it looks, the thread is not woken again.
        assert!(l.ask(t) && !l.ask(ms(100)) && !l.ask(ms(200)));
        assert_eq!(l.asked, Some((t, 0)), "the ask that is being looked into, with its epoch");
        l.answered(0, t, Some(7), Some([1, 2, 3, 4]));
        assert_eq!(l.found(ms(10), Some(7)), Some([1, 2, 3, 4]));
        // Typing goes to another window now (or to none): not its caret.
        assert_eq!(l.found(ms(10), Some(8)), None);
        assert_eq!(l.found(ms(10), None), None);
        // The next look does not answer (a program that is stuck): what the last one found goes stale.
        assert!(l.ask(ms(100)));
        assert_eq!(l.found(ms(400), Some(7)), Some([1, 2, 3, 4]));
        assert_eq!(l.found(ms(401), Some(7)), None);
        // It answers late at last: asked for too long ago, not kept for now.
        l.answered(0, ms(100), Some(7), Some([5, 6, 7, 8]));
        assert_eq!(l.found(ms(2000), Some(7)), None);
        // Control was handed back after it was asked for (before the look began, or while it went on): what it
        // finds is not kept, though it is fresh.
        assert!(l.ask(ms(3000)));
        l.forget();
        let (asked, epoch) = l.asked.unwrap();
        assert_eq!(epoch, 0, "the ask's epoch, not the one when the look begins");
        l.answered(epoch, asked, Some(7), Some([9, 9, 9, 19]));
        assert_eq!(l.found(ms(3010), Some(7)), None);
        assert!(l.ask(ms(3100)));
        l.answered(1, ms(3100), Some(7), Some([9, 9, 9, 19]));
        assert_eq!(l.found(ms(3110), Some(7)), Some([9, 9, 9, 19]));
    }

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
