//! Input on the hidden desktop (Windows Home backend). SendInput and SetCursorPos act on the user's own desktop,
//! so nothing here calls them: every action is a window message to the control under the point or with focus.
//! What follows from that (measured in the spike, see README):
//!   - Chromium/Electron and most controls take coordinates from the message, so clicks work.
//!   - Standard Win32 buttons get BM_CLICK, which does not depend on the cursor.
//!   - Apps that take the button state from the real mouse (GetKeyState(VK_LBUTTON)) do not see clicks or drags:
//!     Tk (measured 2026-12-04). Godot 4 takes a click from the message, but a drag's moves carry no button there.
//!   - GetCursorPos fails on this desktop, so a pointer position an app reads for itself is garbage (Tk, Godot).
//!   - Some programs read the keyboard themselves and ignore key messages (Blender).

use std::sync::Mutex;

use doppel_proto::{Button, Key, parse_chord};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardState, MAPVK_VK_TO_VSC, MapVirtualKeyW, SetKeyboardState};
use windows::Win32::UI::WindowsAndMessaging::{
    CWP_FLAGS, CWP_SKIPINVISIBLE, CWP_SKIPTRANSPARENT, ChildWindowFromPointEx, EnumChildWindows, GA_ROOT, GUITHREADINFO,
    GetAncestor, GetClassNameW, GWL_EXSTYLE, GWL_STYLE, GetGUIThreadInfo, GetWindowLongW, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, PostMessageW, WS_EX_TRANSPARENT, WS_TABSTOP,
    SMTO_ABORTIFHUNG, SendMessageTimeoutW,
};

const WM_KEYDOWN: u32 = 0x100;
const WM_KEYUP: u32 = 0x101;
const WM_CHAR: u32 = 0x102;
const WM_SYSKEYDOWN: u32 = 0x104;
const WM_SYSKEYUP: u32 = 0x105;
const WM_MOUSEMOVE: u32 = 0x200;
const WM_MOUSEWHEEL: u32 = 0x20A;
const BM_CLICK: u32 = 0xF5;
const WM_GETDLGCODE: u32 = 0x87;
const WM_GETTEXT: u32 = 0x0D;
const WM_GETTEXTLENGTH: u32 = 0x0E;
const DLGC_WANTTAB: usize = 0x2;
const DLGC_WANTALLKEYS: usize = 0x4;
const VK_CONTROL: u16 = 0x11;
const VK_MENU: u16 = 0x12; // alt

/// Posted mouse messages wait in the app's queue, while typed text is sent and handled at once; without a pause a
/// character typed right after a click can arrive in the middle of it and get lost (seen in the viewer test).
const SETTLE: std::time::Duration = std::time::Duration::from_millis(30);

/// How many moves a drag makes here. Few: an app that reads its queue at once gets them all, as it gets one merged
/// move from a real mouse, and one that takes a move a frame (Godot 4.7, see `drag`) must catch up on each.
const DRAG_MOVES: i32 = 5;

/// How long a left drag waits before its release (`drag`): its moves so far, one a frame, at 20 frames a second.
const RELEASE_AFTER: std::time::Duration = std::time::Duration::from_millis(300);

/// The control the last click went to, so typing right after a click lands there.
static LAST_CLICK: Mutex<usize> = Mutex::new(0);

/// When the last key without a modifier was posted. Typed text is sent, not posted, and a sent message is handled
/// before posted ones still waiting: text typed right after such a key waits until `CHORD_WAIT` has passed since
/// it (`owed`), or its first letters land before the key (found 2026-11-27: enter, then text, and "한" came
/// before the line break, once in 20 runs). Key after key needs no such wait: both are posted, in order.
static KEYED: Mutex<Option<std::time::Instant>> = Mutex::new(None);

/// How long the keyboard state set for a chord with a modifier is left in place, and how long after a key
/// without one text waits before it is sent.
const CHORD_WAIT: std::time::Duration = std::time::Duration::from_millis(150);

/// What text still has to wait, `since` that long after the last key without a modifier.
fn owed(since: Option<std::time::Duration>) -> std::time::Duration {
    since.map_or(std::time::Duration::ZERO, |s| CHORD_WAIT.saturating_sub(s))
}

fn hwnd(v: usize) -> HWND {
    HWND(v as *mut _)
}

fn post(h: HWND, msg: u32, w: usize, l: isize) -> Result<(), String> {
    unsafe { PostMessageW(Some(h), msg, WPARAM(w), LPARAM(l)) }.map_err(|e| format!("PostMessage: {e}"))
}

/// Synchronous, so text arrives in order and the call returns once the app has handled it. Err when the app is
/// hung or did not take it within 2 s.
fn send(h: HWND, msg: u32, w: usize, l: isize) -> Result<(), String> {
    let r = unsafe { SendMessageTimeoutW(h, msg, WPARAM(w), LPARAM(l), SMTO_ABORTIFHUNG, 2000, None) };
    if r.0 == 0 { Err(format!("the app did not take the input ({})", windows::core::Error::from_thread())) } else { Ok(()) }
}

/// A point as a mouse message carries it: 16 bits each. One beyond that stays at the edge of what they hold
/// (cut to 16 bits, a point far to the left arrived as one to the right).
fn make_lparam(x: i32, y: i32) -> isize {
    let fit = |v: i32| v.clamp(i16::MIN as i32, i16::MAX as i32) as i16 as u16 as u32;
    (fit(y) << 16 | fit(x)) as i32 as isize
}

/// Deepest visible child under screen point (x, y) that takes mouse input, and the point in its client coordinates.
/// Click-through windows (WS_EX_TRANSPARENT overlays) are passed over, and a disabled child hands its mouse input to
/// its parent, as the real hit test does.
fn at_point(x: i32, y: i32) -> Option<(HWND, POINT)> {
    hit(x, y).map(|(h, p, _)| (h, p))
}

/// The disabled child under (x, y), if one is there: its clicks go to its parent, so it (and anything inside it)
/// does nothing itself.
fn disabled_at(x: i32, y: i32) -> Option<HWND> {
    hit(x, y).and_then(|(_, _, d)| d)
}

/// Walk down from the top-level window at (x, y) the way the real hit test does: not into a disabled child (nor
/// CWP_SKIPDISABLED, which can pick an enabled sibling lying under it), so the click stays with that child's
/// parent, and an enabled button inside a disabled panel gets nothing. Returns the target, the point in its client
/// coordinates, and the disabled child stopped at.
fn hit(x: i32, y: i32) -> Option<(HWND, POINT, Option<HWND>)> {
    let top = top_at(x, y)?;
    let mut h = top;
    loop {
        let mut p = POINT { x, y };
        let _ = unsafe { ScreenToClient(h, &mut p) };
        let c = unsafe { ChildWindowFromPointEx(h, p, CWP_SKIPINVISIBLE | CWP_SKIPTRANSPARENT) };
        if c.is_invalid() || c == h {
            return Some((h, p, None));
        }
        if unsafe { !windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(c).as_bool() } {
            return Some((h, p, Some(c)));
        }
        h = c;
    }
}

/// What a click at (x, y) on a disabled control or a greyed-out menu item did, for the reply: nothing.
pub fn disabled_note(x: i32, y: i32) -> Option<String> {
    if let Some(n) = greyed_menu_item_at(x, y) {
        return Some(n);
    }
    let h = disabled_at(x, y)?;
    let mut buf = [0u16; 128];
    let n = unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowTextW(h, &mut buf) }.max(0) as usize;
    let name = String::from_utf16_lossy(&buf[..n]);
    let name = if name.is_empty() { String::new() } else { format!(" \"{name}\"") };
    Some(format!("the control there{name} is disabled (greyed out): Windows gives the click to its window, so the control itself did nothing"))
}

/// A greyed-out item of an open Win32 menu at (x, y): the menu takes the click and runs nothing. Menu items have no
/// window of their own, so the menu is asked (MN_GETHMENU, MenuItemFromPoint).
fn greyed_menu_item_at(x: i32, y: i32) -> Option<String> {
    use windows::Win32::UI::WindowsAndMessaging::{GetMenuState, HMENU, MF_BYPOSITION, MF_DISABLED, MF_GRAYED, MenuItemFromPoint};
    const MN_GETHMENU: u32 = 0x01E1;
    let (h, _) = at_point_with(x, y, CWP_SKIPINVISIBLE | CWP_SKIPTRANSPARENT)?;
    if !is_menu_window(h) {
        return None;
    }
    let mut out = 0usize;
    let ok = unsafe { SendMessageTimeoutW(h, MN_GETHMENU, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 1000, Some(&mut out)) };
    if ok.0 == 0 || out == 0 {
        return None;
    }
    let menu = HMENU(out as *mut _);
    let i = unsafe { MenuItemFromPoint(Some(h), menu, POINT { x, y }) };
    if i < 0 {
        return None;
    }
    let st = unsafe { GetMenuState(menu, i as u32, MF_BYPOSITION) };
    (st != u32::MAX && st & (MF_GRAYED.0 | MF_DISABLED.0) != 0)
        .then(|| "that menu item is greyed out: the menu took the click and ran nothing".to_string())
}

fn at_point_with(x: i32, y: i32, flags: CWP_FLAGS) -> Option<(HWND, POINT)> {
    let top = top_at(x, y)?;
    let mut h = top;
    loop {
        let mut p = POINT { x, y };
        let _ = unsafe { ScreenToClient(h, &mut p) };
        let c = unsafe { ChildWindowFromPointEx(h, p, flags) };
        if c.is_invalid() || c == h {
            return Some((h, p));
        }
        h = c;
    }
}

/// The front-most top-level window at (x, y) that takes mouse input (not a click-through overlay, not minimized).
fn top_at(x: i32, y: i32) -> Option<HWND> {
    crate::windows_list::visible(false).into_iter().find(|&h| unsafe {
        let mut r = RECT::default();
        // Click-through needs both: WS_EX_TRANSPARENT alone does not make the real hit test pass a window over.
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        let click_through = ex & WS_EX_TRANSPARENT.0 != 0 && ex & windows::Win32::UI::WindowsAndMessaging::WS_EX_LAYERED.0 != 0;
        !click_through
            && !IsIconic(h).as_bool()
            && GetWindowRect(h, &mut r).is_ok()
            && x >= r.left
            && x < r.right
            && y >= r.top
            && y < r.bottom
    })
}

/// A standard Win32 button control (class "Button", or a WinForms "WindowsForms10.BUTTON..." one).
pub fn is_button(h: HWND) -> bool {
    class_name(h).to_ascii_lowercase().contains("button")
}

/// An open Win32 menu window (class "#32768": context menus, classic menu bar drop-downs).
pub fn is_menu_window(h: HWND) -> bool {
    class_name(h) == "#32768"
}

/// Click a button control without the pointer and without waiting for what its click does.
pub fn post_button_click(h: HWND) -> Result<(), String> {
    post(h, BM_CLICK, 0, 0)
}

/// Whether `h` is inside a dialog box (the "#32770" class: Save As, Open, message boxes), where Enter must go
/// through the dialog's own message loop to press its default button.
fn in_dialog(h: HWND) -> bool {
    class_name(unsafe { GetAncestor(h, GA_ROOT) }) == "#32770"
}

/// Whether `h` is one control of several that Tab moves between: another visible child of its top-level window
/// is a tab stop (WS_TABSTOP: dialog boxes, WinForms, MFC). A browser, a console or a WPF window takes its keys in
/// one window, and what Tab does there is its own.
fn in_form(h: HWND) -> bool {
    let root = unsafe { GetAncestor(h, GA_ROOT) };
    if root.is_invalid() || root == h {
        return false;
    }
    unsafe extern "system" fn other_stop(c: HWND, l: LPARAM) -> windows::core::BOOL {
        let (me, found) = unsafe { &mut *(l.0 as *mut (HWND, bool)) };
        let stop = unsafe { GetWindowLongW(c, GWL_STYLE) } as u32 & WS_TABSTOP.0 != 0;
        *found = c != *me && stop && unsafe { IsWindowVisible(c) }.as_bool();
        (!*found).into()
    }
    let mut seen = (h, false);
    unsafe {
        let _ = EnumChildWindows(Some(root), Some(other_stop), LPARAM(&mut seen as *mut _ as isize));
    }
    seen.1
}

/// Whether the box says it takes Tab as its own key, as a box of several lines or an editor does (WM_GETDLGCODE:
/// DLGC_WANTTAB or DLGC_WANTALLKEYS). Only a hint: what the box answers here may not be what it does with the key.
fn wants_tab(h: HWND) -> bool {
    let mut code = 0usize;
    let r = unsafe { SendMessageTimeoutW(h, WM_GETDLGCODE, WPARAM(0x09), LPARAM(0), SMTO_ABORTIFHUNG, 200, Some(&mut code)) };
    r.0 != 0 && code & (DLGC_WANTTAB | DLGC_WANTALLKEYS) != 0
}

/// How many tab characters the box's text holds, the only thing read of it: the text itself (a password, perhaps)
/// is not kept, shown or written anywhere. A Tab that went into the box makes one more; a form that rewrites the box
/// as it is left (upper case, trimmed) does not. A password box gives no text to another program: none, ever. None
/// when the box does not answer at once.
fn tabs_in(h: HWND) -> Option<usize> {
    let mut n = 0usize;
    let r = unsafe { SendMessageTimeoutW(h, WM_GETTEXTLENGTH, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 200, Some(&mut n)) };
    // A length the program makes up (near isize::MAX) is not a buffer to make: over 1M chars reads as no answer,
    // which stops at the Tab (the safe side).
    if r.0 == 0 || n > 1 << 20 {
        return None;
    }
    let mut buf = vec![0u16; n + 1];
    let mut got = 0usize;
    let r = unsafe {
        SendMessageTimeoutW(h, WM_GETTEXT, WPARAM(buf.len()), LPARAM(buf.as_mut_ptr() as isize), SMTO_ABORTIFHUNG, 200, Some(&mut got))
    };
    let tabs = buf[..got.min(n)].iter().filter(|&&u| u == 0x09).count();
    buf.fill(0);
    (r.0 != 0).then_some(tabs)
}

/// The box a Tab is posted to, as it was just before: once the Tab is handled it may be gone or busy. Its thread,
/// and its tab characters (`tabs_in`) when it says it takes Tab (`wants_tab`), else None.
struct TabFrom {
    h: HWND,
    tid: u32,
    tabs: Option<usize>,
}

impl TabFrom {
    fn of(h: HWND) -> Self {
        TabFrom { h, tid: unsafe { GetWindowThreadProcessId(h, None) }, tabs: if wants_tab(h) { tabs_in(h) } else { None } }
    }
}

/// The window with the keyboard focus in thread `tid`, on this desktop; None when it has none (no last click or
/// front window in its place, as focus_target takes).
fn focus_in(tid: u32) -> Option<HWND> {
    let mut gti = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    let ok = tid != 0 && unsafe { GetGUIThreadInfo(tid, &mut gti) }.is_ok();
    (ok && !gti.hwndFocus.is_invalid() && on_this_desktop(gti.hwndFocus)).then_some(gti.hwndFocus)
}

/// How long the text after a Tab posted in a form waits to see where the Tab went (`after_tab`). A form that checks
/// the box as it is left moves the focus only after that (300 ms in the check).
const TAB_WAIT: std::time::Duration = std::time::Duration::from_millis(2000);

/// Where the text after a Tab posted to the box `b` goes: the box the focus moved to, or the same box when the Tab
/// went into it (a box that says it takes Tab, with one more tab character in it, and the focus in it). Neither
/// within TAB_WAIT: an error, and the rest is not typed, since it could go into the box before the Tab, a password
/// into the user box.
fn after_tab(b: &TabFrom) -> Result<HWND, String> {
    let start = std::time::Instant::now();
    loop {
        if let Some(now) = focus_in(b.tid).filter(|&f| f != b.h) {
            return Ok(now);
        }
        // The Tab went into the box (one more tab character): the text goes where the focus is now, which the app
        // may have moved on as it took the Tab, since the look above. With no focus (taken away, to be given later)
        // it waits as for a Tab that moved it: the box is never taken for the focus unseen.
        if let Some(before) = b.tabs
            && tabs_in(b.h).is_some_and(|t| t > before)
            && let Some(now) = focus_in(b.tid)
        {
            return Ok(now);
        }
        if start.elapsed() >= TAB_WAIT {
            return Err("stopped at a Tab: in 2 s the focus did not leave the box, and the box did not show that it \
                        took the Tab. The Tab may have gone into the box all the same (a box or grid that keeps it), or \
                        the window kept the focus there (a check of the box failed). The text before the Tab was \
                        typed; the text after it was not, since it could have gone into the same box. Look \
                        (screenshot), then go on with key tab or type_text where the rest belongs"
                .into());
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn class_name(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut buf) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..n])
}

/// Where keys go (for the effect check too): see focus_target.
pub fn typing_target() -> Option<HWND> {
    focus_target().ok()
}

/// Where keys go: the focus of the front window's thread, else the last clicked control, else the front window.
fn focus_target() -> Result<HWND, String> {
    let top = crate::windows_list::foreground().ok_or("no window on the agent desktop to type into")?;
    let tid = unsafe { GetWindowThreadProcessId(top, None) };
    // 0: the window closed after it was picked. GetGUIThreadInfo(0) would describe the user's foreground thread.
    if tid == 0 {
        return Err("the window to type into closed; look again".into());
    }
    let mut gti = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    if unsafe { GetGUIThreadInfo(tid, &mut gti) }.is_ok() && !gti.hwndFocus.is_invalid() && on_this_desktop(gti.hwndFocus) {
        return Ok(gti.hwndFocus);
    }
    let last = hwnd(*LAST_CLICK.lock().unwrap());
    if unsafe { IsWindow(Some(last)) }.as_bool() && unsafe { GetAncestor(last, GA_ROOT) } == top {
        return Ok(last);
    }
    Ok(top)
}

/// Whether `h` belongs to a top-level window of this (the hidden) desktop, never one of the user's.
fn on_this_desktop(h: HWND) -> bool {
    let root = unsafe { GetAncestor(h, GA_ROOT) };
    crate::windows_list::visible(false).contains(&root)
}

/// What the last press was taken for (`frame_part`), for the record of the viewers' input; none: isize::MIN.
static PART: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(isize::MIN);

pub fn forget_part() {
    PART.store(isize::MIN, std::sync::atomic::Ordering::Relaxed);
}

/// "-" when nothing was pressed since `forget_part`, else the number WM_NCHITTEST gives that part.
pub fn last_part() -> String {
    match PART.load(std::sync::atomic::Ordering::Relaxed) {
        isize::MIN => "-".to_string(),
        n => n.to_string(),
    }
}

/// What the top-level window `target` says the screen point (x, y) is of it (WM_NCHITTEST: its title bar, one
/// of its buttons, a border, its client area). The client area (1) for a child control, which has no frame, and
/// for a window that does not answer.
fn frame_part(target: HWND, x: i32, y: i32) -> isize {
    let Some(part) = frame_part_asked(target, x, y) else { return 1 };
    // The first one of an input counts: where the press began. Only what a window was asked is recorded.
    let _ = PART.compare_exchange(isize::MIN, part, std::sync::atomic::Ordering::Relaxed, std::sync::atomic::Ordering::Relaxed);
    part
}

/// None: no window was asked (a child control) or it did not answer.
fn frame_part_asked(target: HWND, x: i32, y: i32) -> Option<isize> {
    const WM_NCHITTEST: u32 = 0x84;
    if unsafe { GetAncestor(target, GA_ROOT) } != target {
        return None;
    }
    let mut out = 0usize;
    let r = unsafe { SendMessageTimeoutW(target, WM_NCHITTEST, WPARAM(0), LPARAM(make_lparam(x, y)), SMTO_ABORTIFHUNG, 500, Some(&mut out)) };
    if r.0 == 0 {
        return None;
    }
    let (mut p, mut client) = (POINT { x, y }, RECT::default());
    let in_client = unsafe {
        ScreenToClient(target, &mut p).as_bool()
            && windows::Win32::UI::WindowsAndMessaging::GetClientRect(target, &mut client).is_ok()
            && p.x >= 0
            && p.y >= 0
            && p.x < client.right
            && p.y < client.bottom
    };
    Some(crate::window_ctl::frame_part(target, out as isize, x, y, in_client))
}

/// The control under screen point (x, y) on this desktop.
pub fn window_at(x: i32, y: i32) -> Option<HWND> {
    at_point(x, y).map(|(h, _)| h)
}

/// Ok carries a note for the reply when the click went past a disabled control to its window.
pub fn click(x: i32, y: i32, button: Button, double: bool, second: bool) -> Result<Option<String>, String> {
    let (target, p) = at_point(x, y).ok_or_else(|| format!("no window at {x},{y}"))?;
    let note = disabled_note(x, y);
    if let Some(why) = crate::windows_list::click_blocked(target) {
        return Err(why);
    }
    *LAST_CLICK.lock().unwrap() = target.0 as usize;
    // Raise the window in the hidden desktop's Z order, as a real click would (no activation: that is user-wide).
    let root = unsafe { GetAncestor(target, GA_ROOT) };
    crate::window_ctl::raise(root);
    // The window's own frame (title bar and its buttons) takes no mouse message here: it is told what the click
    // means.
    if button == Button::Left
        && let Some(done) = crate::window_ctl::frame_click(root, frame_part(target, x, y), double || second)
    {
        done?;
        std::thread::sleep(SETTLE);
        return Ok(note);
    }
    if button == Button::Left && class_name(target).eq_ignore_ascii_case("button") {
        for _ in 0..if double { 2 } else { 1 } {
            post(target, BM_CLICK, 0, 0)?;
        }
        std::thread::sleep(SETTLE);
        return Ok(note);
    }
    let (down, mk) = match button {
        Button::Left => (0x201, 0x1),
        Button::Right => (0x204, 0x2),
        Button::Middle => (0x207, 0x10),
    };
    // An open Win32 menu ("#32768") holds the mouse in screen-capture mode and reads screen coordinates; client
    // ones land outside it, which closed the menu without running the item (2026-11-25).
    let l = if is_menu_window(target) { make_lparam(x, y) } else { make_lparam(p.x, p.y) };
    post(target, WM_MOUSEMOVE, 0, l)?;
    // `second`: the first click of this double click was sent before (a person's, from a viewer): only its second
    // press. Three presses in a row would be a triple click to a browser or an editor.
    if !second {
        post(target, down, mk, l)?;
        post(target, down + 1, 0, l)?;
    }
    if double || second {
        post(target, down + 2, mk, l)?; // a real double click's second press arrives as *BUTTONDBLCLK
        post(target, down + 1, 0, l)?;
    }
    std::thread::sleep(SETTLE);
    Ok(note)
}

/// A drag that is passed on while it is made (`Action::DragLive`): where its press was, and the window it holds
/// by its frame, or the control it began on for a drag anywhere else, which is made whole when it ends.
type Pulled = ((i32, i32), Result<crate::window_ctl::Pull, usize>);
static PULL: Mutex<Option<Pulled>> = Mutex::new(None);

/// The window a drag just began to hold, for the answer to the viewer that sent it (`ControlAck::held`).
static HELD: Mutex<Option<doppel_proto::Held>> = Mutex::new(None);

pub fn take_held() -> Option<doppel_proto::Held> {
    HELD.lock().unwrap().take()
}

/// What is under the point a viewer asked about last, for the answer to it (`ControlAck::over`).
static OVER: Mutex<Option<doppel_proto::Over>> = Mutex::new(None);

pub fn take_over() -> Option<doppel_proto::Over> {
    OVER.lock().unwrap().take()
}

/// A viewer asks what is under (x, y) (`Action::Hover`), for the shape of its pointer there: what a press there
/// would be taken for (`frame_part`, which a drag begins with), nothing (0) where there is no window or one
/// that a modal dialog blocks. The window is only asked; nothing is pressed, moved or raised.
pub fn hover(x: i32, y: i32) {
    let part = at_point(x, y).filter(|(target, _)| crate::windows_list::click_blocked(*target).is_none()).map_or(0, |(target, _)| {
        let part = frame_part_asked(target, x, y).unwrap_or(1);
        // A maximized window is not sized by a drag, whatever its own frame says of its edge.
        let sizes = (10..=17).contains(&part);
        if sizes && unsafe { windows::Win32::UI::WindowsAndMessaging::IsZoomed(target).as_bool() } { 1 } else { part }
    });
    *OVER.lock().unwrap() = Some(doppel_proto::Over { at: [x, y], part });
}

/// No drag is being made any more: other input came, or the control it was made under ended.
pub fn forget_pull() {
    *PULL.lock().unwrap() = None;
}

/// One part of a left drag a person makes at a viewer (`Action::DragLive`). Begun on a window's title bar or
/// border, the window follows each part (`window_ctl::Pull`): one step when the drag is over looked like the
/// window had not moved, then jumped (said in the second test together, 2026-11-28). Begun anywhere else, the
/// drag is made at its end, as `drag` makes it: a control gets its press and moves at once there.
/// A part of a drag that was not begun (its begin found no window, other input came between) does nothing.
pub fn drag_live(from: (i32, i32), to: (i32, i32), part: doppel_proto::DragPart) -> Result<(), String> {
    use doppel_proto::DragPart;
    let mut pull = PULL.lock().unwrap();
    if part == DragPart::Begin {
        *pull = None;
        let (target, _) = at_point(from.0, from.1).ok_or_else(|| format!("no window at {},{}", from.0, from.1))?;
        // As in `drag`: a window that a modal dialog blocks is not dragged by its frame either.
        if let Some(why) = crate::windows_list::click_blocked(target) {
            return Err(why.replacen("nothing was clicked", "nothing was dragged", 1));
        }
        *LAST_CLICK.lock().unwrap() = target.0 as usize;
        let held = crate::window_ctl::Pull::begin(target, frame_part(target, from.0, from.1), from).ok_or(target.0 as usize);
        // Told with where its press was: the viewer draws it only for the drag that began there.
        *HELD.lock().unwrap() = held.as_ref().ok().and_then(|held| held.held()).map(|held| doppel_proto::Held { from: [from.0, from.1], ..held });
        *pull = Some((from, held));
    }
    let Some((_, held)) = pull.as_mut().filter(|(began, _)| *began == from) else {
        *pull = None;
        return Err(format!("{}no drag from {},{} is being made", crate::windows_list::NOTHING_DONE, from.0, from.1));
    };
    // The numbers are a viewer's: far apart, their difference is none an i32 holds.
    let stepped = match held {
        Ok(window) => Ok(window.to(to.0.saturating_sub(from.0), to.1.saturating_sub(from.1))),
        Err(began_on) => Err(*began_on),
    };
    if part == DragPart::End || matches!(stepped, Ok(Err(_))) {
        *pull = None;
    }
    drop(pull);
    match stepped {
        Ok(done) => done,
        // Made now, on what it began on: another window that has come over that point meanwhile is not dragged
        // in its place.
        Err(began_on) if part == DragPart::End => match at_point(from.0, from.1) {
            Some((target, _)) if target.0 as usize == began_on => drag(from, to, Button::Left),
            _ => Err(format!("{}what the drag from {},{} began on is no longer there", crate::windows_list::NOTHING_DONE, from.0, from.1)),
        },
        Err(_) => Ok(()),
    }
}

/// Press on the control under the start point, then moves and the release all to that control, in its client
/// coordinates (which may leave it), as a real drag does once the control holds the mouse capture. Pointer drags
/// work this way (sliders, canvases, selection); OLE drag and drop between windows reads the real mouse and does not.
/// A drag that begins on a window's title bar or border moves or sizes the window (`window_ctl::frame_drag`).
pub fn drag(from: (i32, i32), to: (i32, i32), button: Button) -> Result<(), String> {
    let (target, p0) = at_point(from.0, from.1).ok_or_else(|| format!("no window at {},{}", from.0, from.1))?;
    // As for a click: a window that a modal dialog blocks takes no input, and its frame must not be dragged or
    // pressed either (the guest does that itself, so nothing else would stop it).
    if let Some(why) = crate::windows_list::click_blocked(target) {
        return Err(why.replacen("nothing was clicked", "nothing was dragged", 1));
    }
    *LAST_CLICK.lock().unwrap() = target.0 as usize;
    // Begun on the window's title bar or border: the window is moved or sized. Begun and ended on one of its
    // buttons: a click on that button (a person's press rarely ends on the pixel it began on, and a viewer
    // sends a drag for a few pixels; found in the test together, 2026-11-27: the buttons of a maximized
    // console, small in the viewer, did nothing).
    let part = frame_part(target, from.0, from.1);
    let pressed = part == frame_part(target, to.0, to.1) && crate::window_ctl::is_frame_button(part);
    if button == Button::Left
        && let Some(done) = if pressed { crate::window_ctl::frame_click(target, part, false) } else { crate::window_ctl::frame_drag(target, part, from, to.0.saturating_sub(from.0), to.1.saturating_sub(from.1)) }
    {
        done?;
        std::thread::sleep(SETTLE);
        return Ok(());
    }
    let (down, mk) = match button {
        Button::Left => (0x201, 0x1),
        Button::Right => (0x204, 0x2),
        Button::Middle => (0x207, 0x10),
    };
    let (ox, oy) = (from.0 - p0.x, from.1 - p0.y); // screen position of the control's client origin
    post(target, WM_MOUSEMOVE, 0, make_lparam(p0.x, p0.y))?;
    post(target, down, mk, make_lparam(p0.x, p0.y))?;
    // The moves follow one another with no pause. An app that asks for WM_MOUSELEAVE soon gets one here, where the
    // real cursor is not over it, and Blender answers it with GetCursorPos, which fails on this desktop and puts its
    // pointer at 0,0 (GHOST_SystemWin32.cc, WM_MOUSELEAVE); that message comes after what is in the queue then.
    let end = make_lparam(to.0.saturating_sub(ox), to.1.saturating_sub(oy));
    for i in 1..=DRAG_MOVES {
        let (x, y) = (crate::input::along(from.0, to.0, i, DRAG_MOVES), crate::input::along(from.1, to.1, i, DRAG_MOVES));
        post(target, WM_MOUSEMOVE, mk, make_lparam(x.saturating_sub(ox), y.saturating_sub(oy)))?;
    }
    // A left drag is released only after a pause, at the end point again. Godot 4.7 takes one WM_MOUSEMOVE a frame
    // and every button message at once (display_server_windows.cpp, process_events), so a release posted with the
    // moves overtakes them and a slider stays where it was pressed; the pause lets it catch up, and the move before
    // the release puts back a pointer that a WM_MOUSELEAVE moved meanwhile (Blender's box select). A middle or right
    // drag is released with no pause: Blender orbits and pans by each step, and that pointer jump during a pause
    // turns the view far off (found 2026-12-04: slider 3/3 and box select with the pause, orbit 180 degrees).
    if button == Button::Left {
        std::thread::sleep(RELEASE_AFTER);
        post(target, WM_MOUSEMOVE, mk, end)?;
    }
    post(target, down + 1, 0, end)?;
    std::thread::sleep(SETTLE);
    Ok(())
}

pub fn scroll(x: i32, y: i32, dy: i32) -> Result<(), String> {
    let (target, p) = at_point(x, y).ok_or_else(|| format!("no window at {x},{y}"))?;
    if dy == 0 {
        return Ok(()); // no turns: no move either, as before
    }
    let delta: i16 = if dy > 0 { -120 } else { 120 };
    // The wheel comes after a move to the same point, as with a real mouse: an app that lost track of the pointer
    // (Blender, after the WM_MOUSELEAVE in `drag`) scrolls where it is told, not at 0,0 (found 2026-12-04: the wheel
    // alone did not zoom Blender's 3D view). One move for all the turns, which follow it at once. Blender's next
    // WM_MOUSELEAVE comes after what is queued when it takes that move, so a turn posted after that would go to 0,0;
    // measured, none did (2026-12-05: 60 of 60 calls of 10, 20 and 40 turns zoomed by every turn). A move a turn would
    // be a frame each for Godot 4.7 to catch up on before a drag. A menu window reads screen coordinates, as in
    // `click`.
    let at = if is_menu_window(target) { make_lparam(x, y) } else { make_lparam(p.x, p.y) };
    post(target, WM_MOUSEMOVE, 0, at)?;
    for _ in 0..dy.unsigned_abs().min(100) {
        post(target, WM_MOUSEWHEEL, (delta as u16 as usize) << 16, make_lparam(x, y))?; // wheel lParam is in screen pixels
    }
    Ok(())
}

fn key_lparam(k: Key, up: bool, alt: bool) -> isize {
    let scan = unsafe { MapVirtualKeyW(k.vk as u32, MAPVK_VK_TO_VSC) };
    let mut l = 1 | (scan & 0xFF) << 16;
    if k.extended {
        l |= 1 << 24;
    }
    if alt {
        l |= 1 << 29;
    }
    if up {
        l |= 3 << 30;
    }
    l as i32 as isize
}

/// Typed text goes in as WM_CHAR (one per UTF-16 unit); Enter and Tab as the key down / char / up a real key makes,
/// sent, except Enter in a dialog and Tab in a form, which are posted (below).
pub fn type_text(text: &str) -> Result<(), String> {
    let mut target = focus_target()?;
    std::thread::sleep(owed(KEYED.lock().unwrap().take().map(|at| at.elapsed())));
    for c in text.chars() {
        match c {
            '\r' => {}
            // In a form of several controls (a dialog box, WinForms, MFC) the message loop moves the focus on Tab
            // (IsDialogMessage and the like). Sent straight to the box, the Tab was dropped there and all the text
            // after it went into that box: a password typed after a user name, in plain sight (found 2026-12-04, a
            // WinForms login window). Posted, it goes through that loop like a real key, and the text after it goes
            // where the Tab sent it (after_tab).
            '\t' if in_form(target) => {
                let from = TabFrom::of(target);
                let k = Key { vk: 0x09, extended: false };
                post(target, WM_KEYDOWN, 0x09, key_lparam(k, false, false))?;
                post(target, WM_KEYUP, 0x09, key_lparam(k, true, false))?;
                target = after_tab(&from)?;
            }
            // In a dialog, Enter sent straight to the edit control skips the dialog manager and presses nothing; posted,
            // it goes through the dialog's message loop like a real key. Wait for it before typing on.
            '\n' if in_dialog(target) => {
                let k = Key { vk: 0x0D, extended: false };
                post(target, WM_KEYDOWN, 0x0D, key_lparam(k, false, false))?;
                post(target, WM_KEYUP, 0x0D, key_lparam(k, true, false))?;
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            '\n' | '\t' => {
                let k = Key { vk: if c == '\n' { 0x0D } else { 0x09 }, extended: false };
                send(target, WM_KEYDOWN, k.vk as usize, key_lparam(k, false, false))?;
                send(target, WM_CHAR, if c == '\n' { 0x0D } else { 0x09 }, key_lparam(k, false, false))?;
                send(target, WM_KEYUP, k.vk as usize, key_lparam(k, true, false))?;
                // A box that takes Tab itself may move the focus on it there and then (an app's own handler).
                if c == '\t' {
                    target = focus_target()?;
                }
            }
            _ => {
                let mut units = [0u16; 2];
                for &u in c.encode_utf16(&mut units).iter() {
                    send(target, WM_CHAR, u as usize, 1)?;
                }
            }
        }
    }
    Ok(())
}

/// How long the keyboard state set for a chord is left in place after its messages were posted. With a modifier
/// in it (shift, ctrl, alt, win) the app must read that state while it handles them: 150 ms. A key by itself
/// (an arrow, backspace, enter) needs none of it; with the long wait a person's key repeat at a viewer ran
/// seconds behind (measured 2026-11-27: 18 keys in 2.2 s took 3.7 s).
fn key_wait(mut vks: impl Iterator<Item = u32>) -> std::time::Duration {
    let modifier = |vk: u32| matches!(vk, 0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0..=0xA5);
    if vks.any(modifier) { CHORD_WAIT } else { std::time::Duration::from_millis(10) }
}

/// Posted key messages do not change the keyboard state apps read for modifiers (GetKeyState), so for the length
/// of the chord this thread shares the target's input state and sets the modifiers in it.
pub fn key(chord: &str) -> Result<(), String> {
    let keys = parse_chord(chord)?;
    let target = focus_target()?;
    let has = |vk| keys.iter().any(|k| k.vk == vk);
    let sys = has(VK_MENU) && !has(VK_CONTROL); // alt chords travel as WM_SYSKEY*, as from a real keyboard
    let (down, up) = if sys { (WM_SYSKEYDOWN, WM_SYSKEYUP) } else { (WM_KEYDOWN, WM_KEYUP) };
    unsafe {
        let (me, them) = (GetCurrentThreadId(), GetWindowThreadProcessId(target, None));
        if them == 0 {
            return Err("the window to send keys to closed; look again".into());
        }
        let attached = me != them && AttachThreadInput(me, them, true).as_bool();
        let mut saved = [0u8; 256];
        let _ = GetKeyboardState(&mut saved);
        let mut state = saved;
        for k in &keys {
            state[k.vk as usize] |= 0x80;
            // The generic modifier and its left variant: apps check either.
            match k.vk {
                0x10 => state[0xA0] |= 0x80,
                0x11 => state[0xA2] |= 0x80,
                0x12 => state[0xA4] |= 0x80,
                _ => {}
            }
        }
        let _ = SetKeyboardState(&state);
        let mut result = Ok(());
        for &k in &keys {
            result = result.and(post(target, down, k.vk as usize, key_lparam(k, false, sys)));
        }
        for &k in keys.iter().rev() {
            result = result.and(post(target, up, k.vk as usize, key_lparam(k, true, sys)));
        }
        let wait = key_wait(keys.iter().map(|k| k.vk as u32));
        std::thread::sleep(wait);
        // After the long wait the app has handled the keys; after the short one text must not follow at once.
        *KEYED.lock().unwrap() = (wait < CHORD_WAIT).then(std::time::Instant::now);
        let _ = SetKeyboardState(&saved);
        if attached {
            let _ = AttachThreadInput(me, them, false);
        }
        result
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_point_too_far_for_a_mouse_message_stays_at_its_edge() {
        assert_eq!(super::make_lparam(10, 20), (20 << 16) | 10);
        assert_eq!(super::make_lparam(-1, 0) & 0xFFFF, 0xFFFF);
        assert_eq!(super::make_lparam(i32::MIN, 0) & 0xFFFF, 0x8000); // -32768, not 0
        assert_eq!((super::make_lparam(0, i32::MAX) >> 16) & 0xFFFF, 0x7FFF);
    }
    #[test]
    fn a_key_by_itself_does_not_wait_like_a_chord() {
        let ms = |vks: &[u32]| super::key_wait(vks.iter().copied()).as_millis();
        assert_eq!((ms(&[0x25]), ms(&[0x08]), ms(&[0x0D])), (10, 10, 10)); // left, backspace, enter
        assert_eq!((ms(&[0x11, 0x41]), ms(&[0x10, 0x27]), ms(&[0x12, 0x73]), ms(&[0xA2, 0x43])), (150, 150, 150, 150));
    }

    #[test]
    fn text_right_after_a_plain_key_waits_out_the_rest() {
        let ms = |since: Option<u64>| super::owed(since.map(std::time::Duration::from_millis)).as_millis();
        assert_eq!((ms(None), ms(Some(0)), ms(Some(40)), ms(Some(150)), ms(Some(9000))), (0, 150, 110, 0, 0));
    }
}
