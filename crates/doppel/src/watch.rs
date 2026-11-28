//! `doppel watch`: a window that shows the agent desktop like a remote desktop: the picture in full colour (JPEG
//! frames, up to about 10 a second), a pointer that glides to where the agent acts with a ring on each click, and a
//! line at the bottom saying what it just did. It only watches; it finds sessions and beats in `view.json` the same
//! way `doppel view` does, asking for JPEG frames sized to the window.
//!
//! Ctrl+] takes control, as in `doppel view`: clicks, drags, the wheel and keys in the window go to the agent desktop
//! (for a sign-in or a robot check the agent leaves to the person), until Ctrl+] again.
//!
//! The pointer is drawn in the driving agent's colour with its name beside it (from `agent.txt`, the MCP client's
//! name): two fading afterimages follow it while it moves, and corner brackets close in on what it is about to click.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use doppel_proto::{AGENT_NAME, LastAction, Live, View, encode_view, live_file};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_OVER, AlphaBlend, BLENDFUNCTION, DT_CALCRECT, FW_SEMIBOLD, NULL_PEN, Polyline, RoundRect, SetViewportOrgEx,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BeginPaint, BitBlt, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen, CreateSolidBrush, DEFAULT_CHARSET, DIB_RGB_COLORS,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, Ellipse, EndPaint, FF_DONTCARE,
    FW_NORMAL, FillRect, GetStockObject, HALFTONE, HDC, HGDIOBJ, InvalidateRect, NULL_BRUSH, OUT_DEFAULT_PRECIS, PAINTSTRUCT,
    PS_SOLID, Polygon, SRCCOPY, SelectObject, SetBkMode, SetBrushOrgEx, SetStretchBltMode, SetTextColor, StretchDIBits, TRANSPARENT,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, GUID_VendorMicrosoftBuiltIn, GUID_WICPixelFormat32bppBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone,
    WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetMessageW,
    FLASHW_TRAY, FLASHWINFO, FlashWindowEx, IDC_ARROW, LoadCursorW, MSG, PostQuitMessage, RegisterClassW,
    SW_SHOW, SetTimer, ShowWindow, TranslateMessage,
    DestroyWindow, IsWindow, PostMessageW, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_PAINT, WM_SIZE, WM_TIMER, WNDCLASSW, WS_EX_APPWINDOW, WS_OVERLAPPEDWINDOW,
};
use windows::core::{HSTRING, w};

use crate::view::{Say, Source, asking, beating, read_hold, read_live, refresh, send_control};
use doppel_proto::{Action, Button, DragPart};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_MENU, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, WM_CAPTURECHANGED, WM_CHAR, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDBLCLK, WM_MBUTTONDOWN,
    WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDBLCLK, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSCHAR, WM_SYSKEYDOWN,
};
use windows::Win32::Graphics::Gdi::ScreenToClient;

const BAR: i32 = 34; // status line height, in window pixels
const GLIDE: Duration = Duration::from_millis(280);
const RING: Duration = Duration::from_millis(500);
const BACKGROUND: COLORREF = COLORREF(0x0020_1a16); // BGR
const BAR_BG: COLORREF = COLORREF(0x0030_2a24);
/// How far behind the pointer its two afterimages are.
const GHOSTS: [(u64, f64); 2] = [(110, 0.22), (55, 0.42)];
/// Corner brackets: they close in from LOCK_EARLY before the pointer arrives, stay for LOCK_HOLD, then fade.
const LOCK_EARLY: Duration = Duration::from_millis(120);
const LOCK_CLOSE: Duration = Duration::from_millis(220);
const LOCK_HOLD: Duration = Duration::from_millis(1100);
const LOCK_FADE: Duration = Duration::from_millis(250);

/// Display name and colour (r, g, b) for an MCP client name (`clientInfo.name`).
pub fn agent_style(client: &str) -> (String, (u8, u8, u8)) {
    let c = client.trim().to_lowercase();
    if c.contains("claude-code") || c == "claude code" {
        ("Claude Code".into(), (217, 119, 87))
    } else if c.contains("claude") {
        ("Claude".into(), (217, 119, 87))
    } else if c.contains("codex") {
        ("Codex".into(), (127, 119, 221))
    } else if c.contains("gemini") {
        ("Gemini".into(), (66, 133, 244))
    } else if c.is_empty() {
        ("에이전트".into(), (29, 158, 117))
    } else {
        const OTHERS: [(u8, u8, u8); 4] = [(29, 158, 117), (212, 83, 126), (186, 117, 23), (55, 138, 221)];
        let h = c.bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
        (client.trim().chars().take(24).collect(), OTHERS[h as usize % OTHERS.len()])
    }
}

fn rgb((r, g, b): (u8, u8, u8)) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

fn darker((r, g, b): (u8, u8, u8)) -> (u8, u8, u8) {
    ((r as f64 * 0.45) as u8, (g as f64 * 0.45) as u8, (b as f64 * 0.45) as u8)
}

struct Frame {
    w: i32,
    h: i32,
    bgra: Vec<u8>,
}

/// A control's rectangle or none, the point, and when the pointer gets there.
type Lock = (Option<[i32; 4]>, (f64, f64), Instant);

struct State {
    local: PathBuf,
    sources: Vec<Source>,
    beat: u64,
    viewer: u64,
    last_beat: Instant,
    shown: Option<(String, PathBuf, Live)>,
    frame: Option<Frame>,
    action: Option<(LastAction, Instant)>,
    /// Pointer in agent desktop pixels: where it glides from and to.
    from: Option<(f64, f64)>,
    to: Option<(f64, f64)>,
    glide_start: Instant,
    ring: Option<((f64, f64), Instant)>,
    /// What the brackets close in on, in agent desktop pixels: a control's rectangle, or just the point; and when
    /// the pointer gets there.
    lock: Option<Lock>,
    /// The driving agent's name and colour, and the session folder it was read from.
    agent: (String, (u8, u8, u8)),
    agent_dir: Option<PathBuf>,
    ctl: Ctl,
    /// The minimized windows' buttons as the last paint drew them.
    chips: std::cell::RefCell<Chips>,
    /// The picture as the last paint drew it (`seen`): a press is placed by it.
    pictured: std::cell::Cell<Option<Pictured>>,
    wic: IWICImagingFactory,
}

/// The person's control of the agent desktop from this window (Ctrl+]).
#[derive(Default)]
struct Ctl {
    on: bool,
    /// Input not sent yet, and the folder and session it was given to: it never goes anywhere else.
    pending: Vec<Action>,
    pending_for: Option<(PathBuf, u64)>,
    outstanding: Option<(u64, Instant)>,
    seq: u64,
    problem: Option<String>,
    /// A button held down: which, where on the agent desktop, where in the window (to tell a click from a drag).
    press: Option<Press>,
    /// What this window tells the guest about control with what it sends: holding, or handing back.
    say: Say,
    /// Whose turn it is in the session shown when not the agent's (the agent asked for the person, or a person is
    /// in control), and when that was last read.
    hold: Option<doppel_proto::Hold>,
    hold_read: Option<Instant>,
    /// The session (folder and id) `hold` was read for: the "done" button is only for that one.
    hold_of: Option<(PathBuf, u64)>,
    /// Wheel movement not yet sent: a precision touchpad turns in steps much smaller than one notch (120).
    wheel: i32,
    /// The first half of a character outside the BMP (an emoji): WM_CHAR brings it as two UTF-16 units.
    high: Option<u16>,
    /// The button of the click that was passed on last, until another press: only then is a double-click
    /// message the second press of a double click the agent desktop has the first click of.
    clicked: Option<(Button, Mapping)>,
    /// The picture the press that is held (or was held last) was made on: every place of that press, to its
    /// release, is a place on that picture, whatever is painted meanwhile.
    press_on: Option<Mapping>,
    /// Where the window of a drag that just ended was left (the frame that shows), and when: drawn a moment
    /// longer, until the picture shows the window there.
    left: Option<([i32; 4], Instant)>,
}

/// How long the outline of a dragged window stays after the release: about as long as the picture is behind.
const OUTLINE_STAYS: Duration = Duration::from_millis(250);

/// Where the frame of the window a drag holds is now (left, top, right, bottom on the agent desktop), by what
/// the guest told of it: drawn at once, since the picture shows the window there only a moment later (said in
/// the third test together, 2026-11-28: "like sound that is late for the video").
/// Only for the drag the guest told it of (`Held::from`): an answer that comes late is of the drag before.
fn outline(held: Option<doppel_proto::Held>, at: (i32, i32), to: (i32, i32)) -> Option<[i32; 4]> {
    held.filter(|h| h.from == [at.0, at.1])?.shows(to.0.saturating_sub(at.0), to.1.saturating_sub(at.1))
}

/// Whether a double-click message of `button` is sent as the second press of a double click: only when the
/// click before it, of the same button, was passed on (it was on the picture, and this window had control).
/// Otherwise it is a click by itself: its first press never reached the agent desktop.
/// And only on the picture that click was made on (`on`: the one on screen now): the same place of the window
/// on another picture (another part of the desktop, another size) is another place of the agent desktop,
/// which never had the first click.
fn second_press(clicked: Option<(Button, Mapping)>, button: Button, on: Option<Mapping>) -> bool {
    clicked.is_some_and(|(b, m)| b == button && Some(m) == on)
}

/// Whole notches of the wheel (at most 10 at once) out of what was turned so far; the rest is kept in `rest`.
fn wheel_notches(rest: &mut i32, delta: i32) -> i32 {
    *rest += delta;
    let n = (*rest / 120).clamp(-10, 10);
    *rest -= n * 120;
    n
}

/// The character a WM_CHAR unit completes, if any: a unit by itself, or the second half of a pair whose first
/// half was kept in `high`. Control characters are not typed text (keys bring them).
fn typed(high: &mut Option<u16>, unit: u16) -> Option<char> {
    let c = match (high.take(), unit) {
        (_, 0xD800..=0xDBFF) => {
            *high = Some(unit);
            return None;
        }
        (Some(h), 0xDC00..=0xDFFF) => char::decode_utf16([h, unit]).next()?.ok()?,
        _ => char::from_u32(unit as u32)?,
    };
    (!c.is_control()).then_some(c)
}

/// The folder of the session on screen, for the thread that waits for its files to change.
static WATCHED: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);
/// A "files changed" message is on its way to the window: not sent again until it was handled.
static CHANGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const WM_FILES_CHANGED: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 7;

/// Tell the window when a file of the session on screen changes (an answer to an input, a new frame), so it
/// does not wait for its timer to look (measured 2026-11-27: of 70 ms from a typed character to its answer, 55 ms
/// were two waits for the 33 ms timer). Only a short cut: the timer still looks, where no notice comes (a folder
/// that gives none, a session picked up later).
fn watch_files(hwnd: isize) {
    use windows::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows::Win32::Storage::FileSystem::{
        FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FindCloseChangeNotification, FindFirstChangeNotificationW,
        FindNextChangeNotification,
    };
    use windows::Win32::System::Threading::WaitForSingleObject;
    use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
    let watched = || WATCHED.lock().unwrap_or_else(|e| e.into_inner()).clone();
    loop {
        let Some(dir) = watched() else {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        };
        let what = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE;
        let Ok(h) = (unsafe { FindFirstChangeNotificationW(&HSTRING::from(dir.as_os_str()), false, what) }) else {
            std::thread::sleep(Duration::from_millis(500));
            continue;
        };
        while watched().as_ref() == Some(&dir) {
            match unsafe { WaitForSingleObject(h, 300) } {
                WAIT_OBJECT_0 => {
                    if !CHANGED.swap(true, std::sync::atomic::Ordering::SeqCst)
                        && unsafe { PostMessageW(Some(HWND(hwnd as _)), WM_FILES_CHANGED, WPARAM(0), LPARAM(0)) }.is_err()
                    {
                        let _ = unsafe { FindCloseChangeNotification(h) };
                        return; // the window is gone
                    }
                    if unsafe { FindNextChangeNotification(h) }.is_err() {
                        break;
                    }
                }
                WAIT_TIMEOUT => {}
                _ => break,
            }
        }
        let _ = unsafe { FindCloseChangeNotification(h) };
    }
}

/// A minimized window's button as it was drawn.
#[derive(Clone, Debug, PartialEq)]
struct Chip {
    at: RECT,
    hwnd: u64,
    title: String,
    /// Whose window it was told as (`Minimized`): sent back with the press.
    owner: (u32, u64),
}

/// The buttons on screen: what the last paint drew, for which session, and whether a press on one acts (drawn
/// bright: this window's control was confirmed by the guest). A press is judged by these and nothing else: the
/// list may have changed since, and the person pressed what they saw.
#[derive(Default)]
struct Chips {
    session: u64,
    live: bool,
    list: Vec<Chip>,
}

/// The buttons for the minimized windows `told`, in `chip_rects` (what the agent desktop says is not trusted
/// to be few or short).
fn chips(area: RECT, told: &[doppel_proto::Minimized]) -> Vec<Chip> {
    let rects = chip_rects(area, told.len().min(doppel_proto::MINIMIZED_MAX));
    let cut = |t: &str| -> String { t.chars().take(doppel_proto::MINIMIZED_TITLE).collect() };
    rects.into_iter().zip(told).map(|(at, m)| Chip { at, hwnd: m.hwnd, title: cut(&m.title), owner: (m.pid, m.began) }).collect()
}

/// What a press at (x, y) is to the buttons drawn. None: on none of them. Some(None): on one that does nothing
/// now (drawn dim, drawn for another session than the one on screen, or this window is not in control any
/// more). Some(Some(button)): bring that window back.
fn chip_pressed(drawn: &Chips, session: u64, in_control: bool, x: i32, y: i32) -> Option<Option<&Chip>> {
    let chip = drawn.list.iter().find(|c| x >= c.at.left && x < c.at.right && y >= c.at.top && y < c.at.bottom)?;
    Some((drawn.live && in_control && drawn.session == session).then_some(chip))
}

/// The buttons for `n` minimized windows: a row at the bottom left of the picture's area, as many as fit.
fn chip_rects(area: RECT, n: usize) -> Vec<RECT> {
    let (w, h, gap) = (200, 28, 6);
    let bottom = area.bottom - BAR - gap;
    (0..n as i32)
        .map(|i| RECT { left: area.left + gap + i * (w + gap), top: bottom - h, right: area.left + gap + i * (w + gap) + w, bottom })
        .take_while(|r| r.right <= area.right && r.top >= area.top)
        .collect()
}

/// The "done" button in the status line while the agent asks for the person: hands back without taking control.
fn done_rect(area: RECT) -> RECT {
    RECT { left: area.right - 14 - 92, top: area.bottom - BAR + 5, right: area.right - 14, bottom: area.bottom - 5 }
}

/// The agent asked for the person and nobody is in control yet.
/// Only for the session on screen: what was read for another one (the window has just switched) shows no request.
fn asked(s: &State) -> Option<&doppel_proto::Hold> {
    let here = s.shown.as_ref().map(|(_, d, l)| (d.clone(), l.session));
    s.ctl.hold.as_ref().filter(|h| !h.person && !s.ctl.on && here.is_some() && s.ctl.hold_of == here)
}

/// Whether a click on "done" answers: only when the request shown on the button (`shown`) is still the one the
/// session has now (`now`, read at the click): the same asking, since the same time, for the same thing. Anything
/// else (taken back, asked anew, a person in control, another session) is not what the person saw and pressed.
fn done_answers(shown: Option<&doppel_proto::Hold>, now: Option<&doppel_proto::Hold>) -> bool {
    shown.is_some_and(|s| !s.person) && shown == now
}

/// Button, agent desktop point, window point, double click, and for a drag that is passed on while it is made
/// (`drag_part`) the agent desktop point passed on last.
type Press = (Button, (i32, i32), (i32, i32), bool, Option<(i32, i32)>);

/// What a pointer move during a left press is of the drag that is passed on while it is made (`DragLive`): its
/// begin once the press has moved more than a few pixels (`far`: until then it may be a click), then a move for
/// every new place (`passed`: the one passed on last).
fn drag_part(passed: Option<(i32, i32)>, far: bool, to: (i32, i32)) -> Option<DragPart> {
    match passed {
        None => far.then_some(DragPart::Begin),
        Some(last) => (to != last).then_some(DragPart::Move),
    }
}

/// Add an input to those not sent yet. Typed characters in a row become one type_text. Of a drag that is passed
/// on while it is made only the latest place waits: the guest takes one batch at a time, and a window taken
/// through every place the pointer has been would fall behind it.
fn queue(pending: &mut Vec<Action>, a: Action) {
    match (&a, pending.last_mut()) {
        (Action::TypeText { text }, Some(Action::TypeText { text: last })) => last.push_str(text),
        (Action::DragLive { part: DragPart::Move | DragPart::End, .. }, Some(last @ Action::DragLive { part: DragPart::Move, .. })) => *last = a,
        _ => pending.push(a),
    }
}

/// Input for the agent desktop, sent with the next batch. Asked for control, not given it yet (the guest has not
/// answered): nothing is passed on.
fn pass(s: &mut State, a: Action) {
    if s.ctl.say.acked {
        queue(&mut s.ctl.pending, a);
    }
}

/// The mouse was taken from this window (another one came to the front) while a drag was passed on: its release
/// will not come here, so the drag ends where it was last. True when one did.
fn capture_lost(s: &mut State) -> bool {
    let Some((_, at, _, _, Some(last))) = s.ctl.press else { return false };
    s.ctl.press = None;
    s.ctl.left = outline(s.ctl.say.held, at, last).map(|r| (r, Instant::now()));
    pass(s, Action::DragLive { from_x: at.0, from_y: at.1, to_x: last.0, to_y: last.1, part: DragPart::End });
    true
}

thread_local! {
    static STATE: std::cell::RefCell<Option<State>> = const { std::cell::RefCell::new(None) };
}

pub fn run() -> Result<(), String> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
        let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?).join("doppeldesk");
        let mut sources = Vec::new();
        refresh(&mut sources, &local, true);
        let now = Instant::now();
        let viewer = doppel_proto::fresh_id();
        STATE.with_borrow_mut(|s| {
            *s = Some(State {
                local,
                sources,
                beat: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_secs()),
                viewer,
                last_beat: now - Duration::from_secs(10),
                shown: None,
                frame: None,
                action: None,
                from: None,
                to: None,
                glide_start: now,
                ring: None,
                lock: None,
                agent: agent_style(""),
                agent_dir: None,
                ctl: Ctl { seq: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_millis() as u64), say: Say::of(viewer), ..Default::default() },
                chips: Default::default(),
                pictured: Default::default(),
                wic,
            })
        });

        let instance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let class = w!("DoppeldeskWatch");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_APPWINDOW,
            class,
            &HSTRING::from("doppeldesk - 에이전트 화면"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1300,
            860,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| e.to_string())?;
        let _ = ShowWindow(hwnd, SW_SHOW);
        SetTimer(Some(hwnd), 1, 33, None);
        let raw = hwnd.0 as isize;
        WINDOW.store(raw, std::sync::atomic::Ordering::Relaxed);
        let _ = windows::Win32::System::Console::SetConsoleCtrlHandler(Some(console_ends), true);
        std::thread::spawn(move || watch_files(raw));
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

/// The window, for `console_ends` (0: none yet).
static WINDOW: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// The console this was started in is closed, or ctrl+c / ctrl+break came: the window is closed as by its own
/// button (so a control is handed back), and waited for at most a second; then the process ends as it would have.
unsafe extern "system" fn console_ends(_kind: u32) -> windows::core::BOOL {
    let hwnd = HWND(WINDOW.load(std::sync::atomic::Ordering::Relaxed) as *mut core::ffi::c_void);
    unsafe {
        if !hwnd.0.is_null() && PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok() {
            for _ in 0..100 {
                if !IsWindow(Some(hwnd)).as_bool() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
    false.into()
}

/// The person leaves control: the desktop is handed back to the agent with the next thing sent.
fn leave(ctl: &mut Ctl) {
    ctl.on = false;
    ctl.say.turn(false);
    ctl.pending.clear();
    ctl.press = None;
    ctl.problem = None;
}

/// The window is closed. A person in control hands the desktop back first, as with ctrl+]: without that the
/// guest only notices the silence, and the agent is told "their viewer went away without handing back" (the
/// second test together, 2026-11-27). The hand-back waits for the answer to a batch still out, half a second
/// at most: closing is not held up by a guest that does not answer.
fn hand_back_on_close(s: &mut State) {
    if s.ctl.on {
        leave(&mut s.ctl);
    }
    let until = Instant::now() + Duration::from_millis(500);
    // Not ended by an error: the batch before may be answered with one (a click on a blocked window), and the
    // hand-back goes out with the next tick all the same; one that could not be written is tried again.
    // Until the guest has answered it, not only until it is written: the window was gone 40 ms after the close
    // and the agent, let in "at once", was refused once in eight times (measured 2026-11-28: the guest had not
    // read the hand-back yet).
    while (s.ctl.say.release || s.ctl.outstanding.is_some()) && Instant::now() < until {
        control_tick(s);
        if s.ctl.say.release || s.ctl.outstanding.is_some() {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_CLOSE => {
                STATE.with_borrow_mut(|s| {
                    if let Some(s) = s.as_mut() {
                        hand_back_on_close(s);
                    }
                });
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_TIMER | WM_FILES_CHANGED => {
                let changed = STATE.with_borrow_mut(|s| s.as_mut().map(|s| tick(s, hwnd)).unwrap_or(false));
                // The next notice is let in only now that this one was handled: notices that keep coming cannot
                // queue up ahead of the person's keys and the painting. One that came meanwhile is not lost for
                // long: the timer looks too.
                if msg == WM_FILES_CHANGED {
                    CHANGED.store(false, std::sync::atomic::Ordering::SeqCst);
                }
                if changed {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_SIZE => {
                STATE.with_borrow_mut(|s| {
                    if let Some(s) = s.as_mut() {
                        s.last_beat = Instant::now() - Duration::from_secs(10); // ask for frames of the new size now
                    }
                });
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            WM_CAPTURECHANGED => {
                // Not while this window's own handling of a press or a release takes or lets go of the mouse
                // (the state is in use then, and that handling ends the drag itself).
                STATE.with(|s| {
                    if let Ok(mut s) = s.try_borrow_mut()
                        && let Some(s) = s.as_mut()
                        && capture_lost(s)
                    {
                        control_tick(s);
                    }
                });
                LRESULT(0)
            }
            WM_KEYDOWN | WM_SYSKEYDOWN | WM_CHAR | WM_SYSCHAR | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_MOUSEMOVE
            | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_RBUTTONDBLCLK | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_MBUTTONDBLCLK | WM_MOUSEWHEEL => {
                // What the person did is sent at once (when no batch is on its way), not at the next timer tick.
                let used = STATE.with_borrow_mut(|s| {
                    s.as_mut().is_some_and(|s| {
                        let used = input(s, hwnd, msg, wp, lp);
                        // Also the hand-back ("done" without control): control is off then, the word still goes.
                        if used && (s.ctl.on || s.ctl.say.release) {
                            control_tick(s);
                        }
                        used
                    })
                });
                if used {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    LRESULT(0)
                } else {
                    DefWindowProcW(hwnd, msg, wp, lp)
                }
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                STATE.with_borrow(|s| {
                    if let Some(s) = s.as_ref() {
                        paint(s, hwnd, hdc);
                    }
                });
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// Whether the session on screen (still among the sessions found) is kept though another one shows news: while
/// the person is in control of it, or while it showed something new in the last 5 s (`quiet_for`: since then).
fn stays(control: bool, quiet_for: Option<Duration>) -> bool {
    control || quiet_for.is_some_and(|t| t < Duration::from_secs(5))
}

/// A problem as the status line says it. Those from the agent desktop and from sending (`view::send_control`) are
/// English texts, shared with `doppel view`; this window speaks Korean. One that is not known is shown as it is.
fn problem_ko(p: &str) -> String {
    const KNOWN: [(&str, &str); 13] = [
        ("the viewer had already given up on it", "에이전트 화면이 바빠서 입력이 제때 실행되지 못함, 실행된 것 없음"),
        ("that input was meant for an earlier session", "이전 세션에 보낸 입력이라 실행되지 않음"),
        ("another viewer is in control", "다른 보기 창이 조작 중이라 실행되지 않음"),
        ("your control of the agent desktop had ended", "조작이 이미 끝나 있었음(5초 동안 소식이 없었거나 세션이 넘어감), 실행된 것 없음 · Ctrl+]로 다시 잡기"),
        ("this viewer was given control already", "이 창의 조작이 아직 안 풀림, 5초 안에 풀리니 그 뒤에 다시 잡기"),
        ("the agent is stopping this session", "에이전트가 세션을 끝내는 중이라 조작을 잡지 못함"),
        ("input is run only from the viewer in control", "조작 중인 창의 입력만 실행됨 · Ctrl+]로 먼저 잡기"),
        ("expired before it could run", "에이전트 화면이 바빠서 입력이 실행되지 못함"),
        ("this session's helper is from an older doppeldesk", "이 세션의 도우미가 예전 버전이라 조작을 잡지 못함(이 버전으로 세션을 다시 시작)"),
        ("the agent desktop did not give this viewer control", "에이전트 화면이 이 창에 조작을 주지 않음"),
        ("some input got no answer", "입력에 답이 없음"),
        ("could not write to the agent desktop's input file", "에이전트 화면에 입력을 보내지 못함"),
        ("an input too big to send was dropped", "너무 큰 입력이라 보내지 않음"),
    ];
    match KNOWN.iter().find(|(en, _)| p.starts_with(en)) {
        // The system's own words for why the file could not be written come after the last ": ".
        Some((en, ko)) if en.starts_with("could not write") => match p.rsplit_once("): ") {
            Some((_, why)) => format!("{ko}: {why}"),
            None => ko.to_string(),
        },
        Some((_, ko)) => ko.to_string(),
        None => p.to_string(),
    }
}

fn client(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut r) };
    r
}

/// Beat, pick up new frames and actions, advance the pointer. True when the window needs repainting.
fn tick(s: &mut State, hwnd: HWND) -> bool {
    let now = Instant::now();
    // Nothing alive is on screen (looked at once a second): the session shown is gone or its guest stopped beating,
    // or nothing was shown yet. Then a session that is alive is taken though it shows nothing new, the one that
    // asks for the person last, so it stays (found in the first live test: the window kept a dead session's
    // picture while the agent that had called waited in another).
    let mut quiet = false;
    if now - s.last_beat >= Duration::from_secs(1) {
        s.last_beat = now;
        s.beat += 1;
        refresh(&mut s.sources, &s.local, true);
        quiet = !s.ctl.on && s.shown.as_ref().is_none_or(|(_, d, l)| !s.sources.iter().any(|x| x.dir == *d) || !beating(d, l.session));
        if quiet {
            s.sources.sort_by_key(|x| asking(&x.dir));
        }
        let r = client(hwnd);
        let v = View { beat: s.beat, viewer: s.viewer, width: (r.right - r.left).max(64) as u32, height: (r.bottom - r.top - BAR).max(64) as u32, jpeg: true, crop: None };
        for src in &s.sources {
            crate::view::beat_into(&src.dir, true, s.viewer, &encode_view(&v));
        }
    }
    let mut changed = false;
    // Stay on the session shown while it is alive; otherwise take whichever has news.
    let current = s.shown.as_ref().map(|(_, d, _)| d.clone());
    // While the person is in control of it, it is never left for another one's news, however long it shows
    // nothing new: their clicks and keys must not lose their desktop (only when its folder is gone).
    let current_alive = s.sources.iter().any(|x| Some(&x.dir) == current.as_ref() && stays(s.ctl.on, x.seen.map(|t| t.elapsed())));
    for i in 0..s.sources.len() {
        let (name, dir, seen_frame) = (s.sources[i].name.clone(), s.sources[i].dir.clone(), s.sources[i].frame);
        // Only JPEG frames are this viewer's: a Sixel frame (for doppel view) has another picture and size.
        let Some(l) = read_live(&dir, true).filter(|l| l.jpeg) else { continue };
        let old = s.shown.as_ref().filter(|(_, d, _)| *d == dir).map(|(_, _, l)| l.clone());
        if old.as_ref() == Some(&l) || (current_alive && Some(&dir) != current.as_ref()) {
            continue;
        }
        if l.key() == seen_frame && old.is_none() && !(quiet && beating(&dir, l.session)) {
            continue; // a frame left behind by a stopped session
        }
        if l.key() == seen_frame && old.as_ref().is_some_and(|o| o.key() != l.key()) {
            continue; // read before and refused (too big, not a JPEG): not read again
        }
        s.sources[i].seen = Some(now);
        // Another session than the one on screen (or the same folder started again): its pointer, rings and last
        // action belong to the old one.
        let old = old.filter(|o| o.session == l.session);
        if s.shown.as_ref().is_none_or(|(_, _, shown)| shown.session != l.session) {
            (s.from, s.to, s.ring, s.lock, s.action) = (None, None, None, None, None);
        }
        if l.jpeg && old.as_ref().is_none_or(|o| o.key() != l.key()) {
            // Count the frame as shown only once its picture was read: the file may be mid-replace; retry next tick.
            let f = match decode(&s.wic, &dir.join(live_file(l.frame, true))) {
                Decoded::Frame(f) => f,
                Decoded::NotYet => continue,
                Decoded::Refused => {
                    // Not read again, and no news of that session: another one's is taken.
                    (s.sources[i].frame, s.sources[i].seen) = (l.key(), None);
                    continue;
                }
            };
            s.frame = Some(f);
            s.sources[i].frame = l.key();
        }
        if let Some(a) = &l.action
            && old.as_ref().and_then(|o| o.action.as_ref()).is_none_or(|o| o.n != a.n)
        {
            if let (Some(x), Some(y)) = (a.x, a.y) {
                s.from = s.to.map(|_| pointer_now(s, now)); // the first action: appear there, no glide from a corner
                s.to = Some((x as f64, y as f64));
                s.glide_start = now;
                if a.kind.contains("click") || a.kind == "set_value" {
                    s.ring = Some(((x as f64, y as f64), now + GLIDE));
                    s.lock = Some((a.rect, (x as f64, y as f64), now + GLIDE));
                }
            }
            s.action = Some((a.clone(), now));
        }
        s.shown = Some((name, dir, l));
        changed = true;
    }
    changed |= control_tick(s);
    if s.ctl.hold_read.is_none_or(|t| t.elapsed() >= Duration::from_millis(400)) {
        s.ctl.hold_read = Some(now);
        let hold = s.shown.as_ref().and_then(|(_, d, l)| read_hold(d, l.session));
        let of = s.shown.as_ref().map(|(_, d, l)| (d.clone(), l.session));
        changed |= of != s.ctl.hold_of;
        s.ctl.hold_of = of;
        if hold != s.ctl.hold {
            // The agent starts asking for the person: make the taskbar button flash (the window may be behind others).
            let asks = |h: &Option<doppel_proto::Hold>| h.as_ref().is_some_and(|h| !h.person);
            if asks(&hold) && !asks(&s.ctl.hold) {
                // Three times, then the button stays lit until the window comes to the front (FLASHW_TRAY with a count).
                let info = FLASHWINFO { cbSize: std::mem::size_of::<FLASHWINFO>() as u32, hwnd, dwFlags: FLASHW_TRAY, uCount: 3, dwTimeout: 0 };
                let _ = unsafe { FlashWindowEx(&info) };
            }
            // What went wrong before the turn changed is no longer what the line should say (a viewer refused
            // because another was in control went on saying so after that one handed back).
            if !s.ctl.on {
                s.ctl.problem = None;
            }
            s.ctl.hold = hold;
            changed = true;
        }
    }
    let dir = s.shown.as_ref().map(|(_, d, _)| d.clone());
    {
        let mut watched = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
        if *watched != dir {
            *watched = dir.clone();
        }
    }
    if dir.is_some() && (dir != s.agent_dir || now - s.last_beat < Duration::from_millis(40)) {
        let client = dir.as_ref().map(|d| crate::tray::read_small(&d.join(AGENT_NAME))).unwrap_or_default();
        let style = agent_style(&client);
        changed |= style != s.agent;
        s.agent = style;
        s.agent_dir = dir;
    }
    let outlined = s.ctl.left.take_if(|(_, t)| t.elapsed() > OUTLINE_STAYS).is_some() || s.ctl.left.is_some();
    let changed = changed || outlined;
    let gliding = now - s.glide_start < GLIDE + Duration::from_millis(GHOSTS[0].0 + 40);
    let ringing = s.ring.is_some_and(|(_, t)| now < t + RING + Duration::from_millis(40));
    let locked = s.lock.is_some_and(|(_, _, t)| now < t + LOCK_HOLD + LOCK_FADE + Duration::from_millis(40));
    changed || gliding || ringing || locked || s.action.as_ref().is_some_and(|(_, t)| t.elapsed().as_millis() % 1000 < 40)
}

/// The part of the agent desktop a frame's picture shows (x, y, w, h): all of it, or the part the guest says it
/// cut out (`Live::crop`), as far as that is on the desktop (the file is the agent desktop's: nothing in it is
/// taken as it comes). A part with nothing on the desktop, or a desktop without a size: all of it.
fn part_shown(live: &Live) -> [i32; 4] {
    let fit = |v: u32| v.min(i32::MAX as u32) as i32;
    let all = [0, 0, fit(live.screen_width), fit(live.screen_height)];
    live.crop.and_then(|c| doppel_proto::clamp_rect(c, all)).unwrap_or(all)
}

/// A point of the window as a pixel of the agent desktop, of which the picture drawn in `pr` shows `part`
/// (x, y, w, h). Off the picture: none, or with `near` the pixel of the picture nearest to it.
fn on_picture(pr: RECT, part: [i32; 4], x: i32, y: i32, near: bool) -> Option<(i32, i32)> {
    if pr.right <= pr.left || pr.bottom <= pr.top {
        return None;
    }
    let (x, y) = if near { (x.clamp(pr.left, pr.right - 1), y.clamp(pr.top, pr.bottom - 1)) } else { (x, y) };
    if x < pr.left || x >= pr.right || y < pr.top || y >= pr.bottom {
        return None;
    }
    let ax = (x - pr.left) as f64 * part[2] as f64 / (pr.right - pr.left) as f64;
    let ay = (y - pr.top) as f64 * part[3] as f64 / (pr.bottom - pr.top) as f64;
    Some((part[0].saturating_add(ax as i32), part[1].saturating_add(ay as i32)))
}

/// The picture as the last paint drew it: where in the window, which part of the agent desktop (x, y, w, h),
/// and of which session.
type Pictured = (RECT, [i32; 4], u64);
/// A picture's place in the window and the part of the agent desktop it shows: what turns a point of the
/// window into a pixel of the desktop.
type Mapping = (RECT, [i32; 4]);

/// Where the picture on screen is and what it shows, for a point the person presses: what the last paint drew
/// (`drawn`), when that was of the session that is shown now (`session`). Never the frame that came since and
/// is not painted yet: it may show another part of the desktop, and the person pressed what they saw.
fn seen(drawn: Option<Pictured>, session: Option<u64>) -> Option<Mapping> {
    drawn.filter(|d| Some(d.2) == session).map(|(pr, part, _)| (pr, part))
}

/// The picture on screen, for a new press or a turn of the wheel.
fn seen_now(s: &State) -> Option<Mapping> {
    seen(s.pictured.get(), s.shown.as_ref().map(|(_, _, l)| l.session))
}

/// Window pixels -> agent desktop pixels, on the picture on screen only.
fn to_agent(s: &State, x: i32, y: i32) -> Option<(i32, i32)> {
    let (pr, part) = seen_now(s)?;
    on_picture(pr, part, x, y, false)
}

/// A place of the press that is held, on the picture it began on (`Ctl::press_on`): a drag whose picture is
/// replaced by one of another part of the desktop goes on where it was, and does not jump. `near`: off that
/// picture it stays at its edge.
fn of_press(s: &State, x: i32, y: i32, near: bool) -> Option<(i32, i32)> {
    let (pr, part) = s.ctl.press_on?;
    on_picture(pr, part, x, y, near)
}

fn held(vk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(vk.0 as i32) < 0 }
}

/// Keyboard and mouse messages: Ctrl+] toggles control; in control, everything becomes input for the agent desktop.
/// True when the message was used (not passed on, so alt+f4 closes the agent's window, not this one).
fn input(s: &mut State, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> bool {
    let (ctrl, shift, alt) = (held(VK_CONTROL), held(VK_SHIFT), held(VK_MENU));
    if (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN) && wp.0 == 0xDD && ctrl {
        // Ctrl+]: control only a session on screen that names itself (older helpers do not check where input goes).
        if s.ctl.on {
            leave(&mut s.ctl);
        } else if s.shown.as_ref().is_some_and(|(_, _, l)| l.session != 0) && s.frame.is_some() {
            s.ctl.on = true;
            s.ctl.say.turn(true);
            s.ctl.problem = None;
            s.ctl.pending_for = s.shown.as_ref().map(|(_, d, l)| (d.clone(), l.session));
        } else {
            s.ctl.problem = Some("조작할 에이전트 화면이 아직 없음".into());
        }
        return true;
    }
    let point = || ((lp.0 & 0xFFFF) as u16 as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as u16 as i16 as i32);
    if msg == WM_LBUTTONDOWN && asked(s).is_some() {
        // "Done" without taking control: the person dealt with it some other way, or has nothing to do.
        let (b, (x, y)) = (done_rect(client(hwnd)), point());
        if x >= b.left && x < b.right && y >= b.top && y < b.bottom {
            // The button was drawn for one request of one session. Look again now: when that is no longer what the
            // session asks, nothing is answered and the line is drawn anew with what it does ask.
            let here = s.shown.as_ref().map(|(_, d, l)| (d.clone(), l.session));
            let fresh = here.as_ref().and_then(|(d, session)| read_hold(d, *session));
            if s.ctl.hold_of == here && done_answers(s.ctl.hold.as_ref(), fresh.as_ref()) {
                s.ctl.say.release = true;
                s.ctl.pending_for = here;
            } else {
                (s.ctl.hold, s.ctl.hold_of, s.ctl.hold_read) = (fresh, here, Some(Instant::now()));
                unsafe { let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, false); }
            }
            return true;
        }
    }
    if !s.ctl.on {
        return false;
    }
    let ctl = pass;
    match msg {
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            if let Some(c) = crate::watch_input::chord(wp.0 as u16, ctrl, shift, alt) {
                ctl(s, Action::Key { keys: c });
                return true;
            }
            msg == WM_SYSKEYDOWN // let a plain key go on to become WM_CHAR
        }
        WM_CHAR => {
            if let Some(c) = typed(&mut s.ctl.high, wp.0 as u16) {
                ctl(s, Action::TypeText { text: c.to_string() });
            }
            true
        }
        WM_SYSCHAR => true,
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDBLCLK | WM_MBUTTONDBLCLK => {
            let (x, y) = point();
            let button = match msg {
                WM_RBUTTONDOWN | WM_RBUTTONDBLCLK => Button::Right,
                WM_MBUTTONDOWN | WM_MBUTTONDBLCLK => Button::Middle,
                _ => Button::Left,
            };
            // A minimized window's button: bring it back (there is no taskbar on the agent desktop). The button
            // as it was drawn, while the guest has confirmed this window's control (the same as its input).
            let session = s.shown.as_ref().map_or(0, |(_, _, l)| l.session);
            let pressed = chip_pressed(&s.chips.borrow(), session, s.ctl.on && s.ctl.say.acked, x, y).map(|c| c.cloned());
            if let Some(chip) = pressed {
                // Only a first press: the second of a double click would be on the button that moved there
                // when the first brought its window back.
                if let (Some(c), WM_LBUTTONDOWN) = (chip, msg) {
                    ctl(s, Action::Window { window: c.title, hwnd: Some(c.hwnd), owner: Some(c.owner), op: doppel_proto::WindowOp::Restore, rect: None });
                }
                (s.ctl.press, s.ctl.clicked) = (None, None);
                return true;
            }
            // Another button during a drag that is being passed on is not a new press: the drag goes on.
            if matches!(s.ctl.press, Some((.., Some(_)))) {
                return true;
            }
            let again = matches!(msg, WM_LBUTTONDBLCLK | WM_RBUTTONDBLCLK | WM_MBUTTONDBLCLK);
            let on = seen_now(s);
            let second = again && second_press(s.ctl.clicked.take(), button, on);
            s.ctl.clicked = None;
            if let Some(at) = to_agent(s, x, y) {
                s.ctl.press = Some((button, at, (x, y), second, None));
                s.ctl.press_on = on;
                unsafe { SetCapture(hwnd) };
            }
            true
        }
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
            // Only the button that is held ends its press: another one let go meanwhile ended a drag early.
            let released = match msg {
                WM_RBUTTONUP => Button::Right,
                WM_MBUTTONUP => Button::Middle,
                _ => Button::Left,
            };
            if s.ctl.press.is_some_and(|p| p.0 != released) {
                return true;
            }
            let _ = unsafe { ReleaseCapture() };
            let (x, y) = point();
            if let Some((button, at, (x0, y0), double, passed)) = s.ctl.press.take() {
                let action = match (passed, of_press(s, x, y, false)) {
                    // A drag that was passed on while it was made ends where the pointer is.
                    (Some(last), _) => {
                        let to = of_press(s, x, y, true).unwrap_or(last);
                        s.ctl.left = outline(s.ctl.say.held, at, to).map(|r| (r, Instant::now()));
                        Action::DragLive { from_x: at.0, from_y: at.1, to_x: to.0, to_y: to.1, part: DragPart::End }
                    }
                    // A click is sent on release; a press that moved more than a few pixels is a drag.
                    (None, Some(to)) if (x - x0).abs() + (y - y0).abs() > 4 => {
                        Action::Drag { from_x: at.0, from_y: at.1, to_x: to.0, to_y: to.1, button }
                    }
                    // The second press of a double click: its first click went out when that was released.
                    _ => Action::Click { x: at.0, y: at.1, button, double: false, second: double },
                };
                // Passed on (this window has control): a double-click message after it is its second press.
                if s.ctl.say.acked && matches!(action, Action::Click { .. }) {
                    s.ctl.clicked = s.ctl.press_on.map(|on| (button, on));
                }
                ctl(s, action);
            }
            true
        }
        WM_MOUSEMOVE => {
            // A left press that has moved is passed on while it moves, so that a window dragged by its title bar
            // or border follows the pointer. Only a move with that button down is of the press.
            let Some((Button::Left, at, (x0, y0), _, passed)) = s.ctl.press else { return false };
            let (x, y) = point();
            let Some(to) = of_press(s, x, y, true).filter(|_| wp.0 & 0x1 != 0 && s.ctl.say.acked) else { return false };
            let Some(part) = drag_part(passed, (x - x0).abs() + (y - y0).abs() > 4, to) else { return false };
            if let Some(press) = s.ctl.press.as_mut() {
                press.4 = Some(to);
            }
            if part == DragPart::Begin {
                // The window of the drag before is not this one's: none until the guest tells.
                (s.ctl.say.held, s.ctl.left) = (None, None);
            }
            ctl(s, Action::DragLive { from_x: at.0, from_y: at.1, to_x: to.0, to_y: to.1, part });
            true
        }
        WM_MOUSEWHEEL => {
            let mut p = POINT { x: point().0, y: point().1 };
            let _ = unsafe { ScreenToClient(hwnd, &mut p) };
            let delta = ((wp.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            // Only what is turned over the picture, while this window has control, counts.
            if let Some((x, y)) = to_agent(s, p.x, p.y).filter(|_| s.ctl.say.acked) {
                let notches = wheel_notches(&mut s.ctl.wheel, delta);
                if notches != 0 {
                    ctl(s, Action::Scroll { x, y, dy: -notches });
                }
            }
            true
        }
        _ => false,
    }
}

/// Send what the person did; end control when its session went away or restarted, or when an input failed.
fn control_tick(s: &mut State) -> bool {
    let before = (s.ctl.on, s.ctl.say.acked, s.ctl.problem.clone());
    let here = s.shown.as_ref().map(|(_, d, l)| (d.clone(), l.session));
    if s.ctl.on && (here.is_none() || s.ctl.pending_for.as_ref().is_some_and(|p| Some(p) != here.as_ref())) {
        s.ctl.on = false;
        s.ctl.say.clear();
        s.ctl.problem = Some("조작하던 세션이 바뀌거나 끝나서 보기로 돌아옴".into());
    }
    if s.ctl.pending_for != here {
        s.ctl.say.release = false; // the session to hand back to is not the one on screen any more
    }
    if !s.ctl.on {
        s.ctl.pending.clear();
        // Nothing half done is carried into the next control (of this session or another): a part of a wheel
        // notch, half a character, a click waiting for its second press, a button still held down (its
        // release would be a click at the place it was pressed, on whatever is controlled by then).
        (s.ctl.wheel, s.ctl.high, s.ctl.clicked) = (0, None, None);
        if s.ctl.press.take().is_some() {
            let _ = unsafe { ReleaseCapture() };
        }
        s.ctl.press_on = None;
    }
    if s.ctl.on && s.ctl.pending_for != here {
        s.ctl.pending_for = here.clone();
    }
    if let Some((dir, session)) = s.ctl.pending_for.clone()
        && (s.ctl.on || s.ctl.outstanding.is_some() || s.ctl.say.release)
    {
        send_control(&dir, session, &mut s.ctl.pending, &mut s.ctl.outstanding, &mut s.ctl.seq, &mut s.ctl.problem, &mut s.ctl.say);
    }
    if s.ctl.on && s.ctl.problem.is_some() {
        // An input failed or got no answer: what came after it would land somewhere unexpected. Control is lost,
        // not handed back: the guest notices the silence.
        s.ctl.on = false;
        s.ctl.say.clear();
        s.ctl.pending.clear();
        s.ctl.press = None;
    }
    before != (s.ctl.on, s.ctl.say.acked, s.ctl.problem.clone())
}

fn pointer_now(s: &State, now: Instant) -> (f64, f64) {
    let Some(to) = s.to else { return s.from.unwrap_or((0.0, 0.0)) };
    let Some(from) = s.from else { return to };
    let t = (now.saturating_duration_since(s.glide_start).as_secs_f64() / GLIDE.as_secs_f64()).clamp(0.0, 1.0);
    let e = 1.0 - (1.0 - t).powi(3); // ease out
    (from.0 + (to.0 - from.0) * e, from.1 + (to.1 - from.1) * e)
}

/// The longest side of a picture that is shown (the biggest screens are 8K, 7680 wide).
const SIDE_MAX: u32 = 16384;
/// The most pixels of a picture that is shown: a little over 8K (7680 x 4320 is 33 million; 140 MB as BGRA).
/// SIDE_MAX alone lets a small file ask for 16384 x 16384, a gigabyte.
const PIXELS_MAX: u64 = 35_000_000;

/// Bytes of a `w` x `h` picture as BGRA, or None for one that is not shown: no width or height, a side past
/// SIDE_MAX or more pixels than PIXELS_MAX (what the file says its size is decides how much memory is asked for).
fn frame_len(w: u32, h: u32) -> Option<usize> {
    if w == 0 || h == 0 || w > SIDE_MAX || h > SIDE_MAX || w as u64 * h as u64 > PIXELS_MAX {
        return None;
    }
    (w as usize).checked_mul(h as usize)?.checked_mul(4)
}

/// A frame's file, read.
enum Decoded {
    Frame(Frame),
    /// Not there or not readable just now (a frame is announced a moment before its file is in place): try again.
    NotYet,
    /// Read, and not a picture that is shown (too big a file, not a JPEG, no size or too big a size): it never
    /// becomes one, so it is not read again.
    Refused,
}

fn decode(wic: &IWICImagingFactory, path: &std::path::Path) -> Decoded {
    // The file is the agent desktop's (a Sandbox guest can write anything there): read up to a limit, given to
    // the JPEG decoder only (not to whichever codec of this PC claims the file), and no bigger than a screen.
    match doppel_proto::read_capped(path, doppel_proto::PICTURE_MAX) {
        Ok(raw) => decode_jpeg(wic, &raw).map_or(Decoded::Refused, Decoded::Frame),
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => Decoded::Refused,
        Err(_) => Decoded::NotYet,
    }
}

fn decode_jpeg(wic: &IWICImagingFactory, raw: &[u8]) -> Option<Frame> {
    unsafe {
        let stream = wic.CreateStream().ok()?;
        stream.InitializeFromMemory(raw).ok()?;
        // Windows' own JPEG decoder before any other that is installed for JPEG (the vendor is a preference).
        let dec = wic.CreateDecoder(&GUID_ContainerFormatJpeg, &GUID_VendorMicrosoftBuiltIn).ok()?;
        dec.Initialize(&stream, WICDecodeMetadataCacheOnDemand).ok()?;
        let frame = dec.GetFrame(0).ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).ok()?;
        let len = frame_len(w, h)?;
        let conv = wic.CreateFormatConverter().ok()?;
        conv.Initialize(&frame, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let mut bgra = vec![0u8; len];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut bgra).ok()?;
        Some(Frame { w: w as i32, h: h as i32, bgra })
    }
}

/// The picture's place in the window: centred, aspect kept, above the status line.
fn picture_rect(area: RECT, f: &Frame) -> RECT {
    // Never less than nothing: a window lower than its status line has no room for the picture.
    let (aw, ah) = ((area.right - area.left).max(0) as f64, (area.bottom - area.top - BAR).max(0) as f64);
    let k = (aw / f.w as f64).min(ah / f.h as f64);
    // At least a pixel each way where there is room at all: a picture much wider than high (a part of the
    // desktop one pixel high) would round to nothing, and then it has no place and no point of it can be clicked.
    let least = if aw >= 1.0 && ah >= 1.0 { 1 } else { 0 };
    let (w, h) = (((f.w as f64 * k) as i32).max(least).min(aw as i32), ((f.h as f64 * k) as i32).max(least).min(ah as i32));
    let (x, y) = (area.left + (aw as i32 - w) / 2, area.top + (ah as i32 - h) / 2);
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}

unsafe fn paint(s: &State, hwnd: HWND, target: HDC) {
    unsafe {
        let area = client(hwnd);
        let (cw, ch) = (area.right - area.left, area.bottom - area.top);
        if cw <= 0 || ch <= 0 {
            return; // minimized: nothing to draw on
        }
        let dc = CreateCompatibleDC(Some(target));
        let bmp = CreateCompatibleBitmap(target, cw, ch);
        let old = SelectObject(dc, bmp.into());
        let bg = CreateSolidBrush(BACKGROUND);
        FillRect(dc, &area, bg);
        let _ = DeleteObject(bg.into());

        let now = Instant::now();
        // The picture this paint draws, kept for the person's presses once it is on screen (below).
        let mut pictured = None;
        if let (Some(f), Some((_, _, live))) = (&s.frame, &s.shown) {
            let pr = picture_rect(area, f);
            SetStretchBltMode(dc, HALFTONE);
            let _ = SetBrushOrgEx(dc, 0, 0, None); // asked for after HALFTONE (SetStretchBltMode's documentation)
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: f.w,
                    biHeight: -f.h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let copied = StretchDIBits(dc, pr.left, pr.top, pr.right - pr.left, pr.bottom - pr.top, 0, 0, f.w, f.h, Some(f.bgra.as_ptr().cast()), &info, DIB_RGB_COLORS, SRCCOPY) != 0;
            // Agent desktop pixels -> window pixels.
            let part = part_shown(live);
            // A picture that could not be copied in is not there: no point of the window is a point of it.
            pictured = copied.then_some((pr, part, live.session));
            let (sx, sy) = ((pr.right - pr.left) as f64 / part[2].max(1) as f64, (pr.bottom - pr.top) as f64 / part[3].max(1) as f64);
            // f64 -> i32 saturates; adding then clamps to a range far outside any window, so nothing overflows later.
            let near = |v: f64| v.clamp(-100_000.0, 100_000.0) as i32;
            let map = |p: (f64, f64)| (near(pr.left as f64 + (p.0 - part[0] as f64) * sx), near(pr.top as f64 + (p.1 - part[1] as f64) * sy));
            let colour = s.agent.1;
            if s.ctl.on && s.ctl.say.acked {
                // A frame round the picture: what you click and type now goes to the agent desktop.
                let pen = CreatePen(PS_SOLID, 4, rgb(colour));
                let op = SelectObject(dc, pen.into());
                let ob = SelectObject(dc, GetStockObject(NULL_BRUSH));
                let _ = windows::Win32::Graphics::Gdi::Rectangle(dc, pr.left - 3, pr.top - 3, pr.right + 3, pr.bottom + 3);
                SelectObject(dc, ob);
                SelectObject(dc, op);
                let _ = DeleteObject(pen.into());
            }
            // The window a drag holds, where it is going: the picture follows a moment later.
            let going = match s.ctl.press {
                Some((_, at, _, _, Some(to))) => outline(s.ctl.say.held, at, to),
                _ => s.ctl.left.map(|(r, _)| r),
            };
            if let Some([l, tp, r, b]) = going {
                let (a, z) = (map((l as f64, tp as f64)), map((r as f64, b as f64)));
                let pen = CreatePen(PS_SOLID, 2, rgb(colour));
                let op = SelectObject(dc, pen.into());
                let ob = SelectObject(dc, GetStockObject(NULL_BRUSH));
                let clip = windows::Win32::Graphics::Gdi::SaveDC(dc);
                windows::Win32::Graphics::Gdi::IntersectClipRect(dc, pr.left, pr.top, pr.right, pr.bottom);
                let _ = windows::Win32::Graphics::Gdi::Rectangle(dc, a.0, a.1, z.0, z.1);
                let _ = windows::Win32::Graphics::Gdi::RestoreDC(dc, clip);
                SelectObject(dc, ob);
                SelectObject(dc, op);
                let _ = DeleteObject(pen.into());
            }
            // What marks the agent's action is drawn on the picture only: a point outside the part that shows
            // is not marked in the margin beside it.
            let on_picture = windows::Win32::Graphics::Gdi::SaveDC(dc);
            windows::Win32::Graphics::Gdi::IntersectClipRect(dc, pr.left, pr.top, pr.right, pr.bottom);
            if let Some((rect, at, t)) = s.lock {
                let target = match rect {
                    Some([l, tp, r, b]) => {
                        let (a, z) = (map((l as f64, tp as f64)), map((r as f64, b as f64)));
                        RECT { left: a.0, top: a.1, right: z.0, bottom: z.1 }
                    }
                    None => {
                        let (cx, cy) = map(at);
                        RECT { left: cx - 18, top: cy - 18, right: cx + 18, bottom: cy + 18 }
                    }
                };
                // A control can be far larger than the picture (or off it): only the part near the picture counts.
                let target = RECT {
                    left: target.left.max(pr.left - 24),
                    top: target.top.max(pr.top - 24),
                    right: target.right.min(pr.right + 24),
                    bottom: target.bottom.min(pr.bottom + 24),
                };
                if target.right > target.left && target.bottom > target.top {
                    draw_lock(dc, target, colour, t, s.ring.is_some_and(|(_, rt)| rt == t), now);
                }
            }
            if let Some(((rx, ry), t)) = s.ring
                && now >= t
                && now < t + RING
            {
                let k = (now - t).as_secs_f64() / RING.as_secs_f64();
                let (cx, cy) = map((rx, ry));
                let r = (8.0 + 30.0 * k) as i32;
                let pen = CreatePen(PS_SOLID, ((1.0 - k) * 5.0).max(1.0) as i32, rgb(colour));
                let op = SelectObject(dc, pen.into());
                let ob = SelectObject(dc, GetStockObject(NULL_BRUSH));
                let _ = Ellipse(dc, cx - r, cy - r, cx + r, cy + r);
                SelectObject(dc, ob);
                SelectObject(dc, op);
                let _ = DeleteObject(pen.into());
            }
            if s.to.is_some() {
                let (px, py) = map(pointer_now(s, now));
                for (back, alpha) in GHOSTS {
                    let (gx, gy) = map(pointer_now(s, now.checked_sub(Duration::from_millis(back)).unwrap_or(now)));
                    if (gx - px).abs() + (gy - py).abs() > 4 {
                        let around = RECT { left: gx - 4, top: gy - 4, right: gx + 26, bottom: gy + 34 };
                        blended(dc, around, alpha, |d| draw_pointer(d, gx, gy, colour, colour));
                    }
                }
                draw_pointer(dc, px, py, colour, darker(colour));
                draw_tag(dc, px, py, &s.agent.0, colour, pr);
            }
            let _ = windows::Win32::Graphics::Gdi::RestoreDC(dc, on_picture);
        } else {
            let mut r = area;
            r.bottom -= BAR;
            text(dc, &mut r, "에이전트 화면을 기다리는 중 (에이전트가 세션을 시작하면 여기에 나타남)", COLORREF(0x00b0_b0b0), true);
        }

        let mut bar = RECT { left: area.left, top: area.bottom - BAR, right: area.right, bottom: area.bottom };
        // The agent asks for the person: the whole line takes its colour (darkened, so the text stays readable),
        // with the reason and a "done" button at the right end.
        let asking = asked(s).filter(|_| s.shown.is_some());
        let bb = CreateSolidBrush(if asking.is_some() { rgb(darker(s.agent.1)) } else { BAR_BG });
        FillRect(dc, &bar, bb);
        let _ = DeleteObject(bb.into());
        // Minimized windows, over the picture's bottom edge: bright while the guest has confirmed this window's
        // control (a click brings one back), dim otherwise, also while control is only asked for. What is drawn
        // is kept: a press is judged by it (`chip_pressed`).
        let drawn = Chips {
            session: s.shown.as_ref().map_or(0, |(_, _, l)| l.session),
            live: s.ctl.on && s.ctl.say.acked,
            list: s.shown.as_ref().map(|(_, _, l)| chips(area, &l.minimized)).unwrap_or_default(),
        };
        for Chip { at: r, title, .. } in &drawn.list {
            let brush = CreateSolidBrush(COLORREF(if drawn.live { 0x0050_4640 } else { 0x0038_322e }));
            let ob = SelectObject(dc, HGDIOBJ(brush.0));
            let op = SelectObject(dc, GetStockObject(NULL_PEN));
            let _ = RoundRect(dc, r.left, r.top, r.right, r.bottom, 8, 8);
            SelectObject(dc, op);
            SelectObject(dc, ob);
            let _ = DeleteObject(brush.into());
            let mut label = RECT { left: r.left + 10, right: r.right - 8, ..*r };
            text(dc, &mut label, &format!("▁ {}", doppel_proto::plain(title, doppel_proto::MINIMIZED_TITLE)), COLORREF(if drawn.live { 0x00ff_ffff } else { 0x00a0_a0a0 }), false);
        }
        bar.left += 14;
        bar.right -= 14;
        if s.shown.is_some() {
            let tag = format!("● {}", s.agent.0);
            let mut m = bar;
            text(dc, &mut m, &tag, if asking.is_some() { COLORREF(0x00ff_ffff) } else { rgb(s.agent.1) }, false);
            bar.left += bar_width(dc, &tag) + 10;
        }
        if asking.is_some() {
            let b = done_rect(area);
            let brush = CreateSolidBrush(rgb(s.agent.1));
            let ob = SelectObject(dc, HGDIOBJ(brush.0));
            let op = SelectObject(dc, GetStockObject(NULL_PEN));
            let _ = RoundRect(dc, b.left, b.top, b.right, b.bottom, 10, 10);
            SelectObject(dc, op);
            SelectObject(dc, ob);
            let _ = DeleteObject(brush.into());
            let mut label = b;
            text(dc, &mut label, "다 했음", COLORREF(0x00ff_ffff), true);
            bar.right = b.left - 10;
        }
        let line = match (&s.shown, &s.action) {
            (None, _) => "연결된 에이전트 화면 없음".to_string(),
            _ if s.ctl.on && !s.ctl.say.acked => "조작 넘겨받는 중… (에이전트 화면의 답을 기다림)".to_string(),
            _ if s.ctl.on => "조작 중 · 에이전트는 멈춰 있음 · 이 창의 클릭·휠·키가 에이전트 화면으로 감 · Ctrl+]: 조작 끝내고 에이전트에게 돌려주기".to_string(),
            _ if asking.is_some() => format!(
                "에이전트가 부름: {} · Ctrl+]: 조작 시작 (Ctrl+] 다시: 조작 끝내고 돌려주기)",
                asking.and_then(|h| h.reason.as_deref()).unwrap_or("(이유 없음)")
            ),
            _ if s.ctl.hold.as_ref().is_some_and(|h| h.person) => "다른 보기 창에서 사람이 조작 중 · 에이전트는 멈춰 있음".to_string(),
            (Some((name, ..)), None) => format!("{} · 아직 한 일 없음 · Ctrl+]: 조작", place(name)),
            (Some((name, ..)), Some((a, t))) => format!("{} · {} · {} · Ctrl+]: 조작", place(name), describe(a), ago(t.elapsed())),
        };
        let line = match &s.ctl.problem {
            Some(p) => format!("{line} · ({})", problem_ko(p)),
            None => line,
        };
        text(dc, &mut bar, &line, COLORREF(0x00f0_f0f0), false);

        // Only what got onto the screen is what the person sees: when the copy fails, the picture and the
        // buttons of the paint before are still there, and presses are still judged by them.
        if BitBlt(target, 0, 0, cw, ch, Some(dc), 0, 0, SRCCOPY).is_ok() {
            s.pictured.set(pictured);
            *s.chips.borrow_mut() = drawn;
        }
        SelectObject(dc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
    }
}

/// Draw with `draw` on a copy of `area`, then lay the copy back at `alpha` (0..1): see-through shapes with plain GDI.
unsafe fn blended(dc: HDC, area: RECT, alpha: f64, draw: impl FnOnce(HDC)) {
    let (w, h) = (area.right - area.left, area.bottom - area.top);
    if alpha <= 0.0 || w <= 0 || h <= 0 {
        return;
    }
    unsafe {
        let tmp = CreateCompatibleDC(Some(dc));
        let bmp = CreateCompatibleBitmap(dc, w, h);
        if tmp.is_invalid() || bmp.is_invalid() {
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(tmp);
            return;
        }
        let old = SelectObject(tmp, bmp.into());
        let _ = BitBlt(tmp, 0, 0, w, h, Some(dc), area.left, area.top, SRCCOPY);
        let _ = SetViewportOrgEx(tmp, -area.left, -area.top, None);
        draw(tmp);
        let _ = SetViewportOrgEx(tmp, 0, 0, None);
        let f = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: (alpha.min(1.0) * 255.0) as u8, AlphaFormat: 0 };
        let _ = AlphaBlend(dc, area.left, area.top, w, h, tmp, 0, 0, w, h, f);
        SelectObject(tmp, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(tmp);
    }
}

/// Corner brackets closing in on `target` until the pointer arrives at `at`, a tint on the click, then a fade.
unsafe fn draw_lock(dc: HDC, target: RECT, colour: (u8, u8, u8), at: Instant, click: bool, now: Instant) {
    let Some(since) = now.checked_duration_since(at.checked_sub(LOCK_EARLY).unwrap_or(at)) else { return };
    if since > LOCK_EARLY + LOCK_HOLD + LOCK_FADE {
        return;
    }
    let close = (since.as_secs_f64() / LOCK_CLOSE.as_secs_f64()).min(1.0);
    let close = 1.0 - (1.0 - close).powi(3);
    let fade = 1.0 - (since.saturating_sub(LOCK_EARLY + LOCK_HOLD).as_secs_f64() / LOCK_FADE.as_secs_f64()).min(1.0);
    let pad = (16.0 * (1.0 - close) + 5.0) as i32;
    let (l, t, r, b) = (target.left - pad, target.top - pad, target.right + pad, target.bottom + pad);
    let arm = ((r - l).min(b - t) / 3).clamp(6, 14);
    let pressed = click && now >= at && now < at + RING;
    let width = if pressed { 4 } else { 3 };
    let around = RECT { left: l - 4, top: t - 4, right: r + 5, bottom: b + 5 };
    unsafe {
        if pressed {
            let k = (now - at).as_secs_f64() / RING.as_secs_f64();
            blended(dc, around, 0.30 * (1.0 - k), |d| {
                let brush = CreateSolidBrush(rgb(colour));
                FillRect(d, &target, brush);
                let _ = DeleteObject(brush.into());
            });
        }
        blended(dc, around, fade, |d| {
            let pen = CreatePen(PS_SOLID, width, rgb(colour));
            let op = SelectObject(d, pen.into());
            for (cx, cy, dx, dy) in [(l, t, 1, 1), (r, t, -1, 1), (l, b, 1, -1), (r, b, -1, -1)] {
                let _ = Polyline(d, &[POINT { x: cx, y: cy + dy * arm }, POINT { x: cx, y: cy }, POINT { x: cx + dx * arm, y: cy }]);
            }
            SelectObject(d, op);
            let _ = DeleteObject(pen.into());
        });
    }
}

/// The agent's name in a small coloured tag below and right of the pointer, kept inside the picture.
unsafe fn draw_tag(dc: HDC, x: i32, y: i32, name: &str, colour: (u8, u8, u8), inside: RECT) {
    unsafe {
        let font = CreateFontW(
            15, 0, 0, 0, FW_SEMIBOLD.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY, FF_DONTCARE.0 as u32, &HSTRING::from("Malgun Gothic"),
        );
        let of = SelectObject(dc, font.into());
        let w = measure(dc, name) + 14;
        let h = 20;
        let mut left = x + 14;
        let mut top = y + 26;
        if left + w > inside.right {
            left = x - w - 4;
        }
        if top + h > inside.bottom {
            top = y - h - 4;
        }
        let brush = CreateSolidBrush(rgb(colour));
        let ob = SelectObject(dc, HGDIOBJ(brush.0));
        let op = SelectObject(dc, GetStockObject(NULL_PEN));
        let _ = RoundRect(dc, left, top, left + w, top + h, 10, 10);
        SelectObject(dc, op);
        SelectObject(dc, ob);
        let _ = DeleteObject(brush.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0x00ff_ffff));
        let mut wide: Vec<u16> = name.encode_utf16().collect();
        let mut r = RECT { left, top, right: left + w, bottom: top + h };
        DrawTextW(dc, &mut wide, &mut r, DT_SINGLELINE | DT_NOPREFIX | DT_VCENTER | windows::Win32::Graphics::Gdi::DT_CENTER);
        SelectObject(dc, of);
        let _ = DeleteObject(font.into());
    }
}

/// Width of `s` in the font selected into `dc`.
unsafe fn measure(dc: HDC, s: &str) -> i32 {
    unsafe {
        let mut wide: Vec<u16> = s.encode_utf16().collect();
        let mut r = RECT::default();
        DrawTextW(dc, &mut wide, &mut r, DT_SINGLELINE | DT_NOPREFIX | DT_CALCRECT);
        r.right - r.left
    }
}

/// Width of `s` in the status line's font.
unsafe fn bar_width(dc: HDC, s: &str) -> i32 {
    unsafe {
        let font = CreateFontW(
            19, 0, 0, 0, FW_NORMAL.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY, FF_DONTCARE.0 as u32, &HSTRING::from("Malgun Gothic"),
        );
        let of = SelectObject(dc, font.into());
        let w = measure(dc, s);
        SelectObject(dc, of);
        let _ = DeleteObject(font.into());
        w
    }
}

unsafe fn draw_pointer(dc: HDC, x: i32, y: i32, fill: (u8, u8, u8), outline: (u8, u8, u8)) {
    // A classic arrow, 1.4 times the usual size so it reads on a scaled-down picture.
    const SHAPE: [(f64, f64); 7] = [(0.0, 0.0), (0.0, 17.0), (4.0, 13.0), (7.0, 20.0), (10.0, 19.0), (7.0, 12.0), (12.0, 12.0)];
    let pts: Vec<POINT> = SHAPE.iter().map(|&(dx, dy)| POINT { x: x + (dx * 1.4) as i32, y: y + (dy * 1.4) as i32 }).collect();
    unsafe {
        let pen = CreatePen(PS_SOLID, 2, rgb(outline));
        let brush = CreateSolidBrush(rgb(fill));
        let op = SelectObject(dc, pen.into());
        let ob = SelectObject(dc, HGDIOBJ(brush.0));
        let _ = Polygon(dc, &pts);
        SelectObject(dc, ob);
        SelectObject(dc, op);
        let _ = DeleteObject(pen.into());
        let _ = DeleteObject(brush.into());
    }
}

unsafe fn text(dc: HDC, r: &mut RECT, s: &str, color: COLORREF, center: bool) {
    unsafe {
        let font = CreateFontW(
            19, 0, 0, 0, FW_NORMAL.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY, FF_DONTCARE.0 as u32, &HSTRING::from("Malgun Gothic"),
        );
        let of = SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, color);
        let mut wide: Vec<u16> = s.encode_utf16().collect();
        let fmt = DT_SINGLELINE | DT_NOPREFIX | DT_VCENTER | DT_END_ELLIPSIS | if center { windows::Win32::Graphics::Gdi::DT_CENTER } else { DT_LEFT };
        DrawTextW(dc, &mut wide, r, fmt);
        SelectObject(dc, of);
        let _ = DeleteObject(font.into());
    }
}

fn place(source: &str) -> String {
    if source == "sandbox" { "샌드박스".into() } else { "숨은 화면".into() }
}

fn ago(d: Duration) -> String {
    match d.as_secs() {
        0 => "방금".into(),
        s if s < 60 => format!("{s}초 전"),
        s => format!("{}분 전", s / 60),
    }
}

fn short(s: &str, n: usize) -> String {
    let one: String = s.replace(['\r'], "").replace('\n', " ⏎ ").replace('\t', " ⇥ ");
    let cut: String = one.chars().take(n).collect();
    if cut.chars().count() < one.chars().count() { format!("{cut}…") } else { cut }
}

/// The status line's words for an action, in Korean for the person watching.
pub fn describe(a: &LastAction) -> String {
    let (name, value) = match a.text.split_once('\u{1f}') {
        Some((n, v)) => (n, v),
        None => (a.text.as_str(), ""),
    };
    let target = if name.is_empty() {
        a.x.zip(a.y).map(|(x, y)| format!("({x}, {y})")).unwrap_or_default()
    } else {
        format!("\"{}\"", short(name, 30))
    };
    match a.kind.as_str() {
        "click" => format!("{target} 클릭"),
        "right_click" => format!("{target} 오른쪽 클릭"),
        "double_click" => format!("{target} 더블클릭"),
        "type" => format!("글자 입력: \"{}\"", short(&a.text, 40)),
        "key" => format!("키 누름: {}", a.text),
        "scroll" => format!("스크롤 {}", if a.text == "down" { "아래로" } else { "위로" }),
        "drag" => format!("{target}까지 끌기"),
        "launch" => format!("프로그램 실행: {}", a.text.rsplit(['\\', '/']).next().unwrap_or(&a.text)),
        "set_value" => format!("{target} 칸에 입력: \"{}\"", short(value, 40)),
        "window" => {
            let what = match value {
                "restore" => "복원",
                "minimize" => "최소화",
                "maximize" => "최대화",
                "front" => "앞으로",
                "close" => "닫기",
                "move" => "옮기기",
                other => other,
            };
            format!("{target} 창 {what}")
        }
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_session_in_control_is_not_left_for_news() {
        let s = Duration::from_secs;
        assert!(stays(false, Some(s(4))) && !stays(false, Some(s(5))) && !stays(false, None));
        // In control of a desktop that shows nothing new (the person reads a page): kept, whatever another shows.
        assert!(stays(true, Some(s(60))) && stays(true, None));
    }

    #[test]
    fn the_wheel_and_typed_characters_are_put_together() {
        // A notch at once; a precision touchpad's small steps add up; nothing is lost between them.
        let mut rest = 0;
        assert_eq!(wheel_notches(&mut rest, 120), 1);
        assert_eq!([30, 30, 30, 30, 30].map(|d| wheel_notches(&mut rest, d)), [0, 0, 0, 1, 0]);
        assert_eq!(rest, 30);
        assert_eq!(wheel_notches(&mut rest, -150), -1);
        assert_eq!(rest, 0);
        assert_eq!(wheel_notches(&mut rest, 1440), 10, "at most 10 at once");
        assert_eq!(rest, 240, "what was not sent is kept");
        assert_eq!((wheel_notches(&mut rest, 0), rest), (2, 0));
        assert_eq!((wheel_notches(&mut rest, -1440), rest), (-10, -240));
        rest = 0;
        // A double-click message is a second press only after a click of the same button that was passed on.
        let on = (RECT { left: 0, top: 0, right: 800, bottom: 500 }, [0, 0, 1920, 1200]);
        assert!(second_press(Some((Button::Left, on)), Button::Left, Some(on)) && second_press(Some((Button::Right, on)), Button::Right, Some(on)));
        assert!(!second_press(None, Button::Left, Some(on)) && !second_press(Some((Button::Left, on)), Button::Right, Some(on)));
        // The picture changed between the two presses (another part of the desktop, or another size of it):
        // the same place of the window is another place there, which had no first click.
        let other = (on.0, [1000, 600, 800, 500]);
        assert!(!second_press(Some((Button::Left, on)), Button::Left, Some(other)) && !second_press(Some((Button::Left, on)), Button::Left, None));
        let _ = rest;
        // A character by itself, an emoji in two halves, a lone half dropped, control characters not typed.
        let mut high = None;
        assert_eq!(typed(&mut high, 'a' as u16), Some('a'));
        assert_eq!(typed(&mut high, 0xD55C), Some('한'));
        let pair: Vec<u16> = "😀".encode_utf16().collect();
        assert_eq!((typed(&mut high, pair[0]), typed(&mut high, pair[1])), (None, Some('😀')));
        assert_eq!((typed(&mut high, pair[0]), typed(&mut high, 'b' as u16)), (None, Some('b')));
        assert_eq!(typed(&mut high, pair[1]), None, "a second half with no first");
        assert_eq!((typed(&mut high, 0x0D), typed(&mut high, 0x1B)), (None, None));
    }

    #[test]
    fn a_picture_has_a_size_that_can_be_shown() {
        assert_eq!(frame_len(1920, 1200), Some(1920 * 1200 * 4));
        assert_eq!(frame_len(7680, 4320), Some(7680 * 4320 * 4), "8K");
        assert_eq!(frame_len(SIDE_MAX, 2000), Some(SIDE_MAX as usize * 2000 * 4), "a long strip of screens");
        // Nothing to show, or more than any screen: w * h * 4 wrapped to 0 in 32 bits for 32768 x 32768; each side
        // allowed but a gigabyte together.
        for (w, h) in [(0, 10), (10, 0), (32768, 32768), (SIDE_MAX + 1, 1), (1, SIDE_MAX + 1), (u32::MAX, u32::MAX), (SIDE_MAX, SIDE_MAX), (8192, 8192), (7000, 5001)] {
            assert_eq!(frame_len(w, h), None, "{w}x{h}");
        }
    }

    #[test]
    fn the_outline_of_a_dragged_window_goes_with_the_pointer() {
        let held = doppel_proto::Held { start: [100, 100, 800, 600], part: 2, limits: [1, 1, i32::MAX, i32::MAX], inset: [7, 0, 7, 7], from: [300, 110] };
        assert_eq!(outline(Some(held), (300, 110), (300, 110)), Some([107, 100, 893, 693]));
        assert_eq!(outline(Some(held), (300, 110), (350, 90)), Some([157, 80, 943, 673]));
        // Not told yet which window the drag holds (or it holds none): nothing is drawn.
        assert_eq!(outline(None, (300, 110), (350, 90)), None);
        assert!(outline(Some(doppel_proto::Held { from: [i32::MIN, 0], ..held }), (i32::MIN, 0), (i32::MAX, 0)).is_some());
        // The window of the drag before, told late: not drawn for a drag that began somewhere else.
        assert_eq!(outline(Some(held), (301, 110), (350, 90)), None);
    }

    #[test]
    fn a_drag_is_passed_on_while_it_is_made() {
        // Until the press has moved more than a few pixels it may be a click: nothing is passed on.
        assert_eq!(drag_part(None, false, (10, 10)), None);
        assert_eq!(drag_part(None, true, (10, 10)), Some(DragPart::Begin));
        // Then every new place, and no place twice.
        assert_eq!(drag_part(Some((10, 10)), true, (11, 10)), Some(DragPart::Move));
        assert_eq!(drag_part(Some((10, 10)), false, (10, 10)), None);
        // Back near where it began it is still that drag.
        assert_eq!(drag_part(Some((10, 10)), false, (3, 3)), Some(DragPart::Move));
    }

    #[test]
    fn only_the_latest_place_of_a_drag_waits_to_be_sent() {
        let part = |part, to| Action::DragLive { from_x: 5, from_y: 5, to_x: to, to_y: 0, part };
        let mut pending = vec![];
        for a in [part(DragPart::Begin, 10), part(DragPart::Move, 11), part(DragPart::Move, 12), part(DragPart::Move, 13)] {
            queue(&mut pending, a);
        }
        // The begin is never dropped: without it the guest holds no window.
        assert_eq!(pending, [part(DragPart::Begin, 10), part(DragPart::Move, 13)]);
        // The end stands for a place before it that was not sent; then the drag is over.
        queue(&mut pending, part(DragPart::End, 14));
        assert_eq!(pending, [part(DragPart::Begin, 10), part(DragPart::End, 14)]);
        queue(&mut pending, part(DragPart::Begin, 20));
        queue(&mut pending, part(DragPart::End, 21));
        assert_eq!(pending.len(), 4, "an end and a begin are each sent");
        // Other input between is kept in its place, and typed characters still join.
        let mut pending = vec![part(DragPart::Move, 1)];
        for a in [Action::Key { keys: "esc".into() }, part(DragPart::Move, 2), Action::TypeText { text: "a".into() }, Action::TypeText { text: "b".into() }] {
            queue(&mut pending, a);
        }
        assert_eq!(pending, [part(DragPart::Move, 1), Action::Key { keys: "esc".into() }, part(DragPart::Move, 2), Action::TypeText { text: "ab".into() }]);
    }

    #[test]
    fn a_drag_off_the_picture_stays_at_its_edge() {
        // The picture of a 2000 x 1000 desktop, drawn at half its size from (10, 20).
        let (pr, screen) = (RECT { left: 10, top: 20, right: 1010, bottom: 520 }, [0, 0, 2000, 1000]);
        assert_eq!(on_picture(pr, screen, 10, 20, false), Some((0, 0)));
        assert_eq!(on_picture(pr, screen, 510, 270, false), Some((1000, 500)));
        assert_eq!(on_picture(pr, screen, 1010, 270, false), None);
        assert_eq!(on_picture(pr, screen, 9, 270, false), None);
        // A drag that leaves the picture: the last pixel of the desktop on that side, never one outside it.
        assert_eq!(on_picture(pr, screen, 5000, 270, true), Some((1998, 500)));
        assert_eq!(on_picture(pr, screen, -40, -40, true), Some((0, 0)));
        assert_eq!(on_picture(pr, screen, 510, 9000, true), Some((1000, 998)));
        // A picture 1280 wide and 1 high in a narrower window still has a place, and its one row can be clicked.
        let thin = picture_rect(RECT { left: 0, top: 0, right: 800, bottom: 600 }, &Frame { w: 1280, h: 1, bgra: Vec::new() });
        assert_eq!((thin.right - thin.left, thin.bottom - thin.top), (800, 1));
        assert_eq!(on_picture(thin, [0, 50, 1280, 1], 400, thin.top, false), Some((640, 50)));
        // No room for the picture: nowhere.
        assert_eq!(on_picture(RECT { left: 10, top: 20, right: 10, bottom: 20 }, screen, 10, 20, true), None);
    }

    #[test]
    fn a_press_is_placed_by_the_picture_that_was_painted() {
        let pr = RECT { left: 0, top: 0, right: 800, bottom: 500 };
        let drawn = Some((pr, [100, 100, 400, 250], 7));
        // The session on screen is the one painted: by that picture, whatever frame came since.
        assert_eq!(seen(drawn, Some(7)), Some((pr, [100, 100, 400, 250])));
        let (at, part) = seen(drawn, Some(7)).unwrap();
        assert_eq!(on_picture(at, part, 400, 250, false), Some((300, 225)), "the middle of the part that is seen");
        // A drag that began on the part at (1000, 600) goes on by that part when the whole desktop is painted
        // meanwhile: six pixels on in the window are six pixels on there, not a jump across the desktop.
        let began = (pr, [1000, 600, 800, 500]);
        assert_eq!(on_picture(began.0, began.1, 400, 250, true), Some((1400, 850)));
        assert_eq!(on_picture(began.0, began.1, 406, 250, true), Some((1406, 850)));
        // Another session's picture, or none painted yet: nowhere.
        assert_eq!(seen(drawn, Some(8)), None);
        assert_eq!(seen(drawn, None), None);
        assert_eq!(seen(None, Some(7)), None);
    }

    #[test]
    fn a_picture_of_a_part_of_the_desktop_is_that_part() {
        let live = |crop| Live { screen_width: 1920, screen_height: 1200, crop, ..Default::default() };
        assert_eq!(part_shown(&live(None)), [0, 0, 1920, 1200]);
        assert_eq!(part_shown(&live(Some([100, 100, 400, 300]))), [100, 100, 400, 300]);
        // What the file says is cut to the desktop; a part with nothing on it is all of the desktop.
        assert_eq!(part_shown(&live(Some([1800, 1100, 400, 300]))), [1800, 1100, 120, 100]);
        assert_eq!(part_shown(&live(Some([5000, 0, 10, 10]))), [0, 0, 1920, 1200]);
        assert_eq!(part_shown(&live(Some([0, 0, -5, i32::MIN]))), [0, 0, 1920, 1200]);
        // The middle of a 400 x 300 picture of the part at (100, 100) is (300, 250) on the desktop, not the
        // middle of the desktop.
        let pr = RECT { left: 0, top: 0, right: 800, bottom: 600 };
        assert_eq!(on_picture(pr, [100, 100, 400, 300], 400, 300, false), Some((300, 250)));
        assert_eq!(on_picture(pr, [100, 100, 400, 300], 0, 0, false), Some((100, 100)));
        assert_eq!(on_picture(pr, [100, 100, 400, 300], 9000, 9000, true), Some((499, 399)), "never past the part that shows");
    }

    #[test]
    fn a_press_is_judged_by_the_buttons_that_were_drawn() {
        let area = RECT { left: 0, top: 0, right: 640, bottom: 400 + BAR };
        let told = |ws: &[(u64, &str)]| ws.iter().map(|&(hwnd, t)| doppel_proto::Minimized { hwnd, title: t.into(), pid: hwnd as u32 + 1, began: hwnd * 10 }).collect::<Vec<_>>();
        let list = chips(area, &told(&[(11, "A"), (22, "B"), (33, "C"), (44, "D")]));
        // Each button carries its own window's handle, in order, as many as fit.
        assert_eq!(list.iter().map(|c| (c.hwnd, c.title.as_str())).collect::<Vec<_>>(), [(11, "A"), (22, "B"), (33, "C")]);
        assert_eq!(list.iter().map(|c| c.at).collect::<Vec<_>>(), chip_rects(area, 3));
        let long = "x".repeat(500);
        assert!(chips(area, &told(&[(1, long.as_str())]))[0].title.chars().count() == doppel_proto::MINIMIZED_TITLE);
        let (x, y) = (list[0].at.left + 5, list[0].at.top + 5);
        let drawn = Chips { session: 7, live: true, list: list.clone() };
        // The first button drawn is A's, whatever the list has become since (B alone would stand there now).
        assert_eq!(chip_pressed(&drawn, 7, true, x, y), Some(Some(&list[0])));
        assert_eq!(chip_pressed(&drawn, 7, true, list[1].at.left, list[1].at.top).and_then(|c| c.map(|c| c.hwnd)), Some(22));
        // Whose it was told as goes with the button, to be sent back with the press.
        assert_eq!(list[1].owner, (23, 220));
        // Beside the buttons: not theirs.
        assert_eq!(chip_pressed(&drawn, 7, true, list[2].at.right, y), None);
        assert_eq!(chip_pressed(&drawn, 7, true, x, list[0].at.top - 1), None);
        // On a button that does nothing: the control is not this window's (any more), the session on screen is
        // another one, or the button was drawn dim (control asked for, not confirmed yet).
        assert_eq!(chip_pressed(&drawn, 7, false, x, y), Some(None));
        assert_eq!(chip_pressed(&drawn, 8, true, x, y), Some(None));
        assert_eq!(chip_pressed(&Chips { live: false, ..drawn }, 7, true, x, y), Some(None));
        assert_eq!(chip_pressed(&Chips::default(), 0, true, x, y), None);
    }

    #[test]
    fn minimized_windows_get_buttons_as_far_as_they_fit() {
        let area = RECT { left: 0, top: 0, right: 640, bottom: 400 + BAR };
        let r = chip_rects(area, 8);
        assert_eq!(r.len(), 3, "three of 200 fit in 640");
        assert!(r.iter().all(|c| c.bottom <= area.bottom - BAR && c.top >= 0 && c.right <= area.right));
        assert!(r.windows(2).all(|p| p[0].right < p[1].left));
        assert!(chip_rects(area, 0).is_empty() && chip_rects(RECT::default(), 3).is_empty());
    }

    #[test]
    fn the_picture_has_no_place_in_a_window_without_room() {
        let f = Frame { w: 1920, h: 1080, bgra: Vec::new() };
        // Minimized (no client area at all), and lower than the status line.
        for area in [RECT::default(), RECT { left: 0, top: 0, right: 400, bottom: BAR - 4 }] {
            let r = picture_rect(area, &f);
            assert!(r.right == r.left && (r.top, r.bottom) == (area.top, area.top), "{r:?}");
        }
        let r = picture_rect(RECT { left: 0, top: 0, right: 960, bottom: 540 + BAR }, &f);
        assert_eq!((r.left, r.top, r.right, r.bottom), (0, 0, 960, 540));
    }

    #[test]
    fn only_a_jpeg_is_decoded() {
        let wic: IWICImagingFactory = unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap()
        };
        let path = std::env::temp_dir().join(format!("doppel-decode-{}.jpg", std::process::id()));
        // A 1x1 BMP (a codec every Windows has) under a .jpg name: not a JPEG, not decoded.
        let mut bmp = vec![b'B', b'M', 58, 0, 0, 0, 0, 0, 0, 0, 54, 0, 0, 0, 40, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 24, 0];
        bmp.resize(54, 0);
        bmp.extend([0, 0, 255, 0]);
        std::fs::write(&path, &bmp).unwrap();
        assert!(matches!(decode(&wic, &path), Decoded::Refused));
        std::fs::write(&path, b"not a picture").unwrap();
        assert!(matches!(decode(&wic, &path), Decoded::Refused));
        // Not there (yet): tried again, not refused.
        let _ = std::fs::remove_file(&path);
        assert!(matches!(decode(&wic, &path), Decoded::NotYet));
    }

    #[test]
    fn problems_are_said_in_korean() {
        // The texts as the guest (hold.rs, main.rs) and send_control give them.
        for en in [
            "another viewer is in control of this agent desktop; nothing was run",
            "your control of the agent desktop had ended (the viewer was not heard from for 5 s, or the session moved on); nothing was run. Take control again",
            "this viewer was given control already and did not send its token; nothing was run. That control ends by itself within 5 s: take control again then",
            "the agent is stopping this session; control was not taken",
            "input is run only from the viewer in control, with the token of its control; nothing was run. Take control first",
            "expired before it could run (the agent desktop was busy); nothing was done",
            "the viewer had already given up on it (the agent desktop was busy); nothing was run",
            "that input was meant for an earlier session; nothing was run",
            "this session's helper is from an older doppeldesk and cannot stop the agent while you are in control; control was not taken (start the session again with this version)",
            "the agent desktop did not give this viewer control",
            "some input got no answer",
            "an input too big to send was dropped",
        ] {
            let ko = problem_ko(en);
            assert!(!ko.is_ascii() && !ko.contains("viewer") && !ko.contains("control"), "{en} -> {ko}");
        }
        assert_eq!(problem_ko("could not write to the agent desktop's input file (ctl.json): 지정된 경로를 찾을 수 없습니다. (os error 3)"),
                   "에이전트 화면에 입력을 보내지 못함: 지정된 경로를 찾을 수 없습니다. (os error 3)");
        assert_eq!(problem_ko("조작할 에이전트 화면이 아직 없음"), "조작할 에이전트 화면이 아직 없음");
        assert_eq!(problem_ko("something new"), "something new");
    }

    #[test]
    fn done_answers_only_the_request_it_was_drawn_for() {
        let ask = |reason: &str, since_ms| doppel_proto::Hold { person: false, reason: Some(reason.into()), since_ms };
        let a = ask("sign in to the mail account", 1_000);
        assert!(done_answers(Some(&a), Some(&a.clone())));
        // Taken back, asked anew (another time or another thing), or a person in control meanwhile: not answered.
        assert!(!done_answers(Some(&a), None));
        assert!(!done_answers(Some(&a), Some(&ask("sign in to the mail account", 2_000))));
        assert!(!done_answers(Some(&a), Some(&ask("pay the invoice", 1_000))));
        assert!(!done_answers(Some(&a), Some(&doppel_proto::Hold { person: true, ..a.clone() })));
        // No request was shown, or a person's control was: no button to press.
        assert!(!done_answers(None, Some(&a)) && !done_answers(None, None));
        let held = doppel_proto::Hold { person: true, reason: None, since_ms: 1 };
        assert!(!done_answers(Some(&held), Some(&held.clone())));
    }

    fn act(kind: &str, x: Option<i32>, text: &str) -> LastAction {
        LastAction { n: 1, kind: kind.into(), x, y: x, rect: None, text: text.into() }
    }

    #[test]
    fn agents_get_their_own_colour_and_name() {
        assert_eq!(agent_style("claude-code"), ("Claude Code".to_string(), (217, 119, 87)));
        assert_eq!(agent_style("codex-mcp-client").0, "Codex");
        assert_eq!(agent_style("codex-mcp-client").1, (127, 119, 221));
        assert_eq!(agent_style("").0, "에이전트");
        let other = agent_style("my-agent");
        assert_eq!(other.0, "my-agent");
        assert_eq!(other, agent_style("my-agent"), "same name, same colour");
    }

    #[test]
    fn describes_actions_in_korean() {
        assert_eq!(describe(&act("click", Some(10), "")), "(10, 10) 클릭");
        assert_eq!(describe(&act("click", Some(10), "Save")), "\"Save\" 클릭");
        assert_eq!(describe(&act("type", None, "hi\nthere")), "글자 입력: \"hi ⏎ there\"");
        assert_eq!(describe(&act("key", None, "ctrl+s")), "키 누름: ctrl+s");
        assert_eq!(describe(&act("set_value", Some(1), "Field\u{1f}값")), "\"Field\" 칸에 입력: \"값\"");
        assert_eq!(describe(&act("window", None, "메모\u{1f}restore")), "\"메모\" 창 복원");
        assert_eq!(describe(&act("launch", None, r"C:\Program Files\Edge\msedge.exe")), "프로그램 실행: msedge.exe");
        assert_eq!(describe(&act("type", None, &"가".repeat(50))), format!("글자 입력: \"{}…\"", "가".repeat(40)));
    }

    #[test]
    fn picture_keeps_aspect_and_leaves_room_for_the_bar() {
        let f = Frame { w: 1920, h: 1200, bgra: Vec::new() };
        let r = picture_rect(RECT { left: 0, top: 0, right: 1000, bottom: 700 }, &f);
        assert_eq!((r.right - r.left, r.bottom - r.top), (1000, 625));
        assert!(r.bottom <= 700 - BAR);
    }
}
