//! The `window` action: restore, minimize, maximize, raise, close or move a top-level window, the way its title bar
//! buttons do (WM_SYSCOMMAND / WM_CLOSE, so the app sees its usual resize events), then read the window back.
//! A minimized window shows UI Automation only its title bar, so restoring it comes before anything else.
//! Nothing is activated: activation is user-wide, and on the hidden desktop it must not reach the user's windows.

use std::time::{Duration, Instant};

use doppel_proto::WindowOp;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::WindowsAndMessaging::{
    CS_NOCLOSE, GCL_STYLE, GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetClassLongPtrW, GetMenuState, GetSystemMenu, GetSystemMetrics, GetWindow,
    GetWindowLongW, GetWindowRect, HWND_TOP, IsIconic, IsWindow, IsWindowVisible, IsZoomed, MF_BYCOMMAND, MF_DISABLED,
    MF_GRAYED, MINMAXINFO, PostMessageW, SM_CXMAXTRACK, SM_CXMINTRACK, SM_CYMAXTRACK, SM_CYMINTRACK, SMTO_ABORTIFHUNG, SWP_ASYNCWINDOWPOS,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SendMessageTimeoutW, SetWindowPos, WS_CAPTION, WS_EX_TOPMOST, WS_MAXIMIZEBOX,
    WS_MINIMIZEBOX, WS_SYSMENU,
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

/// The least and the most the borders of `h` may size it to (width, height, width, height), in screen pixels: what
/// the window itself says (WM_GETMINMAXINFO, as Windows asks it while a person sizes it). A window asked to be
/// smaller than its least keeps its size and takes only the new place: dragged by its left border past that, it
/// was pushed along instead of stopping (measured 2026-11-28: a form with a least width, 280 pixels off).
/// Windows' own limits for a window that does not answer.
fn track(h: HWND) -> [i32; 4] {
    const WM_GETMINMAXINFO: u32 = 0x24;
    let metric = |m| unsafe { GetSystemMetrics(m) };
    let most = POINT { x: metric(SM_CXMAXTRACK), y: metric(SM_CYMAXTRACK) };
    let mut said = MINMAXINFO { ptMinTrackSize: POINT { x: metric(SM_CXMINTRACK), y: metric(SM_CYMINTRACK) }, ptMaxTrackSize: most, ptMaxSize: most, ..Default::default() };
    let heard = unsafe { SendMessageTimeoutW(h, WM_GETMINMAXINFO, WPARAM(0), LPARAM(&mut said as *mut _ as isize), SMTO_ABORTIFHUNG, 200, None) }.0 != 0;
    // A window that is drawn scaled (it does not know the screen's DPI) answers in its own, smaller pixels.
    let (own, screen) = unsafe { (windows::Win32::UI::HiDpi::GetDpiForWindow(h), windows::Win32::UI::HiDpi::GetDpiForSystem()) };
    let k = if heard && own > 0 { screen as f64 / own as f64 } else { 1.0 };
    in_screen_pixels([said.ptMinTrackSize.x, said.ptMinTrackSize.y, said.ptMaxTrackSize.x, said.ptMaxTrackSize.y], k)
}

/// A window's limits (`track`) as it said them, times `k`: the least rounded up (one pixel under it and the
/// window is pushed along again), and none where it named no sensible most.
fn in_screen_pixels(said: [i32; 4], k: f64) -> [i32; 4] {
    let scaled = |v: i32, up: bool| {
        let v = v as f64 * k;
        (if up { v.ceil() } else { v.floor() }).clamp(1.0, i32::MAX as f64) as i32
    };
    let most = |v: i32| if v > 0 { scaled(v, false) } else { i32::MAX };
    [scaled(said[0], true), scaled(said[1], true), most(said[2]), most(said[3])]
}

/// No limits: for a part that only moves the window.
const ANY_SIZE: [i32; 4] = [1, 1, i32::MAX, i32::MAX];

/// How long a step of a drag waits for the window to have taken its new place. The request is posted to the
/// window (it must not hold up the guest when its program hangs), so without the wait the picture for the
/// viewers showed the window where it was, and the steps of a drag piled up at a window slow to lay itself
/// out, which then went on moving after the release.
const PULL_WAIT: Duration = Duration::from_millis(100);

/// A window held by a part of its frame for a drag: where it was when the drag began, and how far its borders
/// may size it. Each step puts it where the whole drag so far takes it from there, so a step left out or made
/// twice changes nothing, and the pointer stays on the spot of the frame it pressed.
pub struct Pull {
    h: usize,
    part: isize,
    /// Where the pointer pressed, on the screen.
    grab: (i32, i32),
    /// It was maximized when the drag began, and has not been seen back at its own size since.
    zoomed: bool,
    start: [i32; 4],
    limits: [i32; 4],
    /// Where it was asked to be last. The request is posted: the window may not be there yet.
    asked: Option<[i32; 4]>,
}

/// Whether a step has nothing to ask: the window was asked for that place last, or was never asked and is there.
/// Not "it is there now": a window slow to take the place before is still where it was, and a step back to
/// that place left out would leave it at the place before when it gets there (review of 284213f).
fn nothing_to_ask(asked: Option<[i32; 4]>, was: [i32; 4], want: [i32; 4]) -> bool {
    asked.map_or(want == was, |asked| asked == want)
}

impl Pull {
    /// A drag begins on `part` of the frame of the top-level window `h`, which comes to the front, once. None:
    /// not a part a window is dragged by (`dragged`); drag in the client area as usual.
    pub fn begin(h: HWND, part: isize, grab: (i32, i32)) -> Option<Pull> {
        doppel_proto::dragged([0; 4], part, 0, 0, ANY_SIZE)?;
        // (Before the raise: what the window was when it was pressed.)
        let zoomed = state(h) == "maximized";
        raise(h);
        Some(Pull { h: h.0 as usize, part, grab, zoomed, start: rect(h), limits: if part == HTCAPTION { ANY_SIZE } else { track(h) }, asked: None })
    }

    /// A maximized window pulled by its title bar comes off the screen's edges, as under a person's mouse: it
    /// goes back to the size it had, under the pointer (`unzoomed`), and the drag goes on from there. Whether
    /// the drag may go on: not while the pointer has hardly moved (a press that slips is no drag). A window
    /// that does not go back in time is an error, which ends the drag: moved on later from where it was
    /// maximized, it would be made as large as the screen again (review of f8db829). The error does not say
    /// that nothing was done: the window was asked to go back, which cannot be taken back, and may yet do so.
    fn unzoom(&mut self, h: HWND, dx: i32, dy: i32) -> Result<bool, String> {
        use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
        use windows::Win32::UI::WindowsAndMessaging::{GetWindowPlacement, SM_CXDRAG, SM_CYDRAG, WINDOWPLACEMENT};
        if self.part != HTCAPTION || !self.zoomed {
            return Ok(true);
        }
        let is = state(h);
        if is == "minimized" {
            return Ok(false);
        }
        if is != "maximized" {
            // It went back by itself meanwhile: the drag goes on from where it is now, at the size it has now
            // (from the maximized rectangle it would be made as large as the screen; review of e9633b7).
            self.start = carried_on(rect(h), dx, dy);
            (self.zoomed, self.asked) = (false, None);
            return Ok(true);
        }
        let (slip_x, slip_y) = unsafe { (GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG)) };
        let mut placed = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        if slipped(dx, dy, slip_x, slip_y) {
            return Ok(false);
        }
        if let Err(e) = unsafe { GetWindowPlacement(h, &mut placed) } {
            return Err(format!("not moved: the maximized window's own size could not be read ({e})"));
        }
        // The top of the screen it is on: a maximized window with a sizing border has it above that.
        let mut screen = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let top = unsafe { GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut screen) }.as_bool().then_some(screen.rcMonitor.top);
        let (zoomed, normal) = (rect(h), placed.rcNormalPosition);
        syscommand(h, SC_RESTORE)?;
        let gone = || !unsafe { IsWindow(Some(h)) }.as_bool();
        let back = wait(|| gone() || state(h) == "normal");
        if gone() {
            return Err("the maximized window closed when it was asked to go back to its own size".to_string());
        }
        if !back || state(h) != "normal" {
            return Err("not moved: the maximized window was asked to go back to its own size and has not done so yet (it may still, where it was before it was maximized); look again before dragging it".to_string());
        }
        self.start = unzoomed(self.grab, zoomed, (normal.right - normal.left, normal.bottom - normal.top), top.unwrap_or(zoomed[1]));
        (self.zoomed, self.asked) = (false, None);
        Ok(true)
    }

    /// What a viewer needs to draw where the window is going before the picture shows it there: none for a
    /// window that stays as it is (maximized).
    pub fn held(&self) -> Option<doppel_proto::Held> {
        use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
        let h = HWND(self.h as *mut _);
        if state(h) != "normal" {
            return None;
        }
        // The frame that shows is inside the window's rectangle: its sizing borders are not drawn.
        let mut shows = RECT::default();
        let got = unsafe { DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut shows as *mut _ as _, size_of::<RECT>() as u32) }.is_ok();
        let [x, y, w, hgt] = self.start;
        let inset = if got { [shows.left - x, shows.top - y, x + w - shows.right, y + hgt - shows.bottom].map(|v| v.clamp(0, 64)) } else { [0; 4] };
        Some(doppel_proto::Held { start: self.start, part: self.part, limits: self.limits, inset, from: [0; 2] })
    }

    /// The pointer is (dx, dy) from where the drag began: the window is moved or sized to there (Windows' own
    /// moving reads the real mouse, which is the user's). A maximized window stays as it is, but for one pulled
    /// by its title bar (`unzoom`).
    /// A window that a modal dialog has come to block meanwhile is not moved on, as it is not begun on.
    pub fn to(&mut self, dx: i32, dy: i32) -> Result<(), String> {
        let h = HWND(self.h as *mut _);
        if !unsafe { IsWindow(Some(h)) }.as_bool() {
            return Err(format!("{}the window that was dragged is gone", crate::windows_list::NOTHING_DONE));
        }
        if let Some(why) = crate::windows_list::click_blocked(h) {
            return Err(why.replacen("nothing was clicked", "nothing more was dragged", 1));
        }
        if !self.unzoom(h, dx, dy)? {
            return Ok(());
        }
        // (Again: going back from maximized took a while, and a dialog may have come up in it.)
        if let Some(why) = crate::windows_list::click_blocked(h) {
            return Err(why.replacen("nothing was clicked", "nothing more was dragged", 1));
        }
        let (was, Some(want)) = (rect(h), doppel_proto::dragged(self.start, self.part, dx, dy, self.limits)) else { return Ok(()) };
        if state(h) != "normal" || nothing_to_ask(self.asked, was, want) {
            return Ok(());
        }
        let [x, y, w, hgt] = want;
        unsafe { SetWindowPos(h, None, x, y, w, hgt, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS) }.map_err(|e| format!("SetWindowPos: {e}"))?;
        self.asked = Some(want);
        let asked = Instant::now();
        while rect(h) == was && asked.elapsed() < PULL_WAIT {
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    }
}

/// A left drag that began on the frame of the top-level window `h` and ended (dx, dy) from there, in one step.
/// None: not the frame's, drag in the client area as usual.
pub fn frame_drag(h: HWND, part: isize, from: (i32, i32), dx: i32, dy: i32) -> Option<Result<(), String>> {
    Pull::begin(h, part, from).map(|mut held| held.to(dx, dy))
}

/// Where a maximized window (`zoomed`: x, y, width, height) is when a pointer that pressed its title bar at
/// `grab` pulls it off: at its `normal` size, the pointer as far along its width as it was along the maximized
/// one, and its top where the maximized one's showed: at the top of its screen (`screen_top`) when its sizing
/// border lay above that, else where it was.
fn unzoomed(grab: (i32, i32), zoomed: [i32; 4], normal: (i32, i32), screen_top: i32) -> [i32; 4] {
    let [x, y, w, _] = zoomed;
    let along = (grab.0 as i64 - x as i64) * normal.0 as i64 / w.max(1) as i64;
    [(grab.0 as i64 - along).clamp(i32::MIN as i64, i32::MAX as i64) as i32, y.max(screen_top), normal.0, normal.1]
}

/// The start of a drag that is (dx, dy) along, for a window that is at `now`: the drag so far leaves it there.
fn carried_on(now: [i32; 4], dx: i32, dy: i32) -> [i32; 4] {
    [now[0].saturating_sub(dx), now[1].saturating_sub(dy), now[2], now[3]]
}

/// Whether a press that is (dx, dy) from where it began has only slipped: no further than the system's drag
/// distances. (The numbers are a viewer's or an agent's: any i32.)
fn slipped(dx: i32, dy: i32, slip_x: i32, slip_y: i32) -> bool {
    dx.unsigned_abs() <= slip_x.max(0) as u32 && dy.unsigned_abs() <= slip_y.max(0) as u32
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

/// How long a raise that is waited for may take (`raise_settled`).
const RAISE_WAIT: Duration = Duration::from_millis(500);
/// A raise that was waited for and did not end in time is still being made (a program that hangs holds it).
static RAISING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `raise`, over when it returns: true when `h` is in front of the windows of its kind.
/// `raise` asks every window to move without waiting for it; a busy program acts on that late, after a later
/// raise has put it in front again, and goes behind the window it was just raised over (measured 2026-11-29: a
/// browser behind a console, 3 clicks in 40 did not bring it to the front). Here each window is asked and
/// waited for (no SWP_ASYNCWINDOWPOS: the call returns when that window has acted), so nothing is left for a
/// window to act on later, and the next raise or input begins on what this one made.
/// A window already in front is asked nothing. The asking is done by one thread at a time and waited for
/// `RAISE_WAIT` at most: a program that hangs holds that thread, not the guest; until it lets go, raises are
/// made as `raise` makes them (what such a program does late is as it was before).
pub fn raise_settled(h: HWND) -> bool {
    use std::sync::atomic::Ordering;
    // Gone or hidden meanwhile: nothing to raise, and nothing to ask the others for.
    if !crate::windows_list::visible(false).contains(&h) {
        return false;
    }
    if in_the_way(h).is_empty() {
        return true;
    }
    if RAISING.swap(true, Ordering::SeqCst) {
        raise(h);
        return false;
    }
    let (window, (done, wait)) = (h.0 as usize, std::sync::mpsc::channel());
    // Set when the wait is over: the thread asks nothing more then (what it is asking at that moment, of a
    // program that hangs, cannot be taken back).
    let over = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let given_up = over.clone();
    let asking = move || {
        let h = HWND(window as _);
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        // Asked only while the raise is still waited for and the window is still there to be raised: looked
        // at right before each request.
        // (Whether it is still waited for is the last thing looked at.)
        let wanted = || crate::windows_list::visible(false).contains(&h) && !given_up.load(Ordering::SeqCst);
        if wanted() {
            unsafe {
                let _ = SetWindowPos(h, Some(HWND_TOP), 0, 0, 0, 0, flags);
            }
        }
        // The windows in front are looked up anew for each request (one may have gone, come, or become
        // always-on-top while the one before was waited for): the back-most that was not asked yet, each once.
        let mut asked: Vec<HWND> = Vec::new();
        while let Some(w) = in_the_way(h).into_iter().rev().find(|w| !asked.contains(w)) {
            asked.push(w);
            // Still of the raised window's kind (one that became always-on-top a moment ago would lose that
            // by going behind a window that is not), then whether the raise is still wanted.
            if topmost(w) != topmost(h) {
                continue;
            }
            if !wanted() {
                break;
            }
            unsafe {
                let _ = SetWindowPos(w, Some(h), 0, 0, 0, 0, flags);
            }
        }
        RAISING.store(false, Ordering::SeqCst);
        let _ = done.send(());
    };
    // No thread to be had: as `raise` makes it, not waited for.
    if std::thread::Builder::new().spawn(asking).is_err() {
        RAISING.store(false, Ordering::SeqCst);
        raise(h);
        return false;
    }
    let ended = wait.recv_timeout(RAISE_WAIT).is_ok();
    over.store(true, Ordering::SeqCst);
    ended && crate::windows_list::visible(false).contains(&h) && in_the_way(h).is_empty()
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
                raise_settled(h);
                // In front of every window of its own kind.
                // (Not minimized again meanwhile: that is in front of nothing.)
                if wait(|| in_the_way(h).is_empty()) && !IsIconic(h).as_bool() { Ok(format!("{} (in front)", shown(h))) } else { Err(unchanged(h, "come to the front")) }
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
    use super::{button_drawn, frame_command, near, SC_CLOSE, SC_MAXIMIZE, SC_MINIMIZE, SC_RESTORE};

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
    fn a_maximized_window_pulled_by_its_title_bar_comes_off_under_the_pointer() {
        // Maximized on a 1920 wide screen (its border of 8 outside it), pressed in the middle of its title bar:
        // the window of 800 x 600 has the pointer in the middle of its width, its top at the screen's.
        assert_eq!(super::unzoomed((960, 10), [-8, -8, 1936, 1216], (800, 600), 0), [560, 0, 800, 600]);
        // Pressed near the right end: as near the right end of the smaller one.
        assert_eq!(super::unzoomed((1800, 10), [-8, -8, 1936, 1216], (800, 600), 0), [1053, 0, 800, 600]);
        // A maximized window without a border outside the screen keeps its top; one on a screen below, that screen's.
        assert_eq!(super::unzoomed((960, 2), [0, 0, 1920, 1200], (800, 600), 0)[1], 0);
        assert_eq!(super::unzoomed((960, 1210), [-8, 1192, 1936, 1216], (800, 600), 1200)[1], 1200);
        // A viewer's or an agent's numbers: none overflows, and only a small move is a slip.
        assert_eq!(super::unzoomed((i32::MAX, 0), [i32::MIN, 0, 1, 1], (800, 600), 0)[0], i32::MIN);
        assert!(super::slipped(4, -4, 4, 4) && !super::slipped(5, 0, 4, 4) && !super::slipped(i32::MIN, 0, 4, 4) && !super::slipped(0, i32::MIN, 4, 4));
    }

    #[test]
    fn a_window_that_went_back_by_itself_is_dragged_on_from_where_it_is() {
        let start = super::carried_on([300, 200, 800, 600], 40, -10);
        assert_eq!(doppel_proto::dragged(start, 2, 40, -10, [1, 1, i32::MAX, i32::MAX]), Some([300, 200, 800, 600]));
        assert_eq!(doppel_proto::dragged(start, 2, 50, 0, [1, 1, i32::MAX, i32::MAX]), Some([310, 210, 800, 600]));
        assert_eq!(super::carried_on([i32::MIN, 0, 1, 1], 5, 0)[0], i32::MIN);
    }

    #[test]
    fn a_drag_on_the_frame_moves_or_sizes_the_window() {
        let at = [100, 100, 800, 600];
        let dragged = |at, part, dx, dy| doppel_proto::dragged(at, part, dx, dy, [120, 40, 1000, 700]);
        assert_eq!(dragged(at, 2, 30, -40), Some([130, 60, 800, 600])); // the title bar: moved, same size
        assert_eq!(dragged(at, 11, 50, 99), Some([100, 100, 850, 600])); // right border: only wider
        assert_eq!(dragged(at, 10, 50, 99), Some([150, 100, 750, 600])); // left border: its right edge stays
        assert_eq!(dragged(at, 13, -10, -20), Some([90, 80, 810, 620])); // top-left corner
        assert_eq!(dragged(at, 17, -10, -20), Some([100, 100, 790, 580])); // bottom-right corner
        // Never smaller than the window's least: the dragged edge stops, the other one stays.
        assert_eq!(dragged(at, 10, 5000, 0), Some([780, 100, 120, 600]));
        assert_eq!(dragged(at, 11, -5000, 0), Some([100, 100, 120, 600]));
        assert_eq!(dragged(at, 12, 0, 5000), Some([100, 660, 800, 40]));
        assert_eq!(dragged(at, 15, 0, -5000), Some([100, 100, 800, 40]));
        // Nor bigger than its most.
        assert_eq!(dragged(at, 10, -5000, 0), Some([-100, 100, 1000, 600]));
        assert_eq!(dragged(at, 17, 5000, 5000), Some([100, 100, 1000, 700]));
        // Moving does not size: a window that is outside its own limits keeps its size.
        assert_eq!(doppel_proto::dragged([0, 0, 50, 20], 2, 7, 7, [120, 40, 1000, 700]), Some([7, 7, 50, 20]));
        assert_eq!(doppel_proto::dragged([0, 0, 50, 20], 15, 0, 100, [120, 40, 1000, 700]), Some([0, 0, 50, 120]), "only the side that is sized");
        assert!(dragged(at, 2, i32::MAX, i32::MIN).is_some());
        // The client area and the buttons are not dragged this way.
        for part in [1, 8, 9, 20, 0, -1] {
            assert_eq!(dragged(at, part, 10, 10), None, "{part}");
        }
    }

    #[test]
    fn a_step_is_left_out_only_when_it_was_asked_last() {
        use super::nothing_to_ask;
        let (a, b) = ([0, 0, 10, 10], [50, 0, 10, 10]);
        assert!(nothing_to_ask(None, a, a) && !nothing_to_ask(None, a, b));
        assert!(nothing_to_ask(Some(b), a, b), "asked already: on its way");
        // Asked to b, still at a, and now wanted back at a: asked, or it ends at b.
        assert!(!nothing_to_ask(Some(b), a, a));
    }

    #[test]
    fn a_windows_limits_are_in_screen_pixels() {
        use super::in_screen_pixels;
        assert_eq!(in_screen_pixels([320, 240, 2000, 1500], 1.0), [320, 240, 2000, 1500]);
        // A window drawn scaled answers in its own pixels; its least is never rounded to under what it enforces.
        assert_eq!(in_screen_pixels([320, 240, 2000, 1500], 1.25), [400, 300, 2500, 1875]);
        assert_eq!(in_screen_pixels([301, 1, 301, 1], 1.5), [452, 2, 451, 1]);
        // No sensible most: none. No sensible least: a pixel.
        assert_eq!(in_screen_pixels([0, -5, 0, -1], 1.0), [1, 1, i32::MAX, i32::MAX]);
    }

    #[test]
    fn rect_read_back_allows_two_pixels() {
        assert!(near([10, 10, 800, 600], [11, 9, 802, 600]));
        assert!(!near([10, 10, 800, 600], [10, 10, 790, 600]));
        assert!(!near([i32::MIN, 0, 800, 600], [0, 0, 800, 600]));
        assert!(!near([i32::MAX, 0, 800, 600], [i32::MIN, 0, 800, 600]));
    }
}
