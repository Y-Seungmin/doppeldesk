//! `doppel watch`: a window that shows the agent desktop like a remote desktop: the picture in full colour (JPEG
//! frames, up to about 10 a second), a pointer that glides to where the agent acts with a ring on each click, and a
//! line at the bottom saying what it just did. It only watches; it finds sessions and beats in `view.json` the same
//! way `doppel view` does, asking for JPEG frames sized to the window.
//!
//! The window is a header (whose session, and the button that takes control), the picture as a card with round
//! corners, and a status line: one word for the state, then what happened last. While no session shows, it says
//! what will appear and which agents are set up to open one. How it looks is in `watch_look`.
//!
//! Ctrl+] takes control, as in `doppel view`: clicks, drags, the wheel and keys in the window go to the agent desktop
//! (for a sign-in or a robot check the agent leaves to the person), until Ctrl+] again.
//!
//! The pointer is drawn in the driving agent's colour with its name beside it (from `agent.txt`, the MCP client's
//! name): corner brackets close in on what it is about to click. What comes, goes and moves in the window does
//! so over a moment (`Motion`, `watch_move`), unless Windows is set to show no animations.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use doppel_proto::{AGENT_NAME, LastAction, Live, View, encode_view, live_file};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT};
use windows::Win32::Graphics::Imaging::{CLSID_WICImagingFactory, IWICImagingFactory};
use windows::Win32::Graphics::Dwm::{DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, GetSystemMetricsForDpi, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetMessageW,
    FLASHW_TRAY, FLASHWINFO, FlashWindowEx, IDC_ARROW, LoadCursorW, MSG, PostQuitMessage, RegisterClassW,
    KillTimer, SW_SHOW, SetTimer, ShowWindow, TranslateMessage,
    DestroyWindow, IsWindow, PostMessageW, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_PAINT, WM_SIZE, WM_TIMER, WNDCLASSW, WS_EX_APPWINDOW, WS_OVERLAPPEDWINDOW,
};
use windows::core::{HSTRING, w};

use crate::text::W;
use crate::watch_agent::{agent_style, darker, known_agents};
mod ctl;
use ctl::{OUTLINE_STAYS, Press, asked, capture_lost, control_tick, hand_back_on_close, input, outline, problem_text, shape_now, show_shape};
mod log;
use log::{Event, ago, began_at, describe, failed, logged, row_of};
mod map;
use map::{Buttons, Chip, Chips, Mapping, Pictured, Pressed, button_pressed, chip_pressed, chips, control_pressed, desk_size, of_press, on_card, part_shown, picture_rect, seen_now, shown_id, to_agent, unit};
mod sessions;
use sessions::{CHANGED, WM_FILES_CHANGED, tick, watch_files};
mod sheet;
use sheet::{Want, ask_person, caption, choose, front_unit, note_of, pick, set_camera, set_icons};
use crate::watch_frame::{Decoded, Frame, SLOT_FRAME, SLOT_TILE, SLOT_TINT, SLOT_TINT_WAS, SLOT_UNDER, SLOT_WAITS, SLOT_WALL, SLOT_WALL_WAS, Tiles, WALL_MAX, Wall, decode, tile_of, tiles_of, wall_of};
use crate::view::{Say, Source, asking, beating, read_hold, read_live, refresh, send_control};
use crate::watch_back as back;
use crate::watch_cam::{self as cam, Camera};
use crate::watch_draw::{Canvas, Font, Rgb, dimmed};
use crate::watch_look::{self as look, Bar, Lead, layout, px};
use crate::watch_move::{self as mv, Shown, Swap};
use crate::watch_set::{self as set, Backdrop};
use doppel_proto::{Action, Button, DragPart};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_MENU, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, WM_CAPTURECHANGED, WM_CHAR, WM_IME_CHAR, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDBLCLK, WM_MBUTTONDOWN,
    WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDBLCLK, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSCHAR, WM_SYSKEYDOWN,
};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON, ICON_BIG, ICON_SMALL, SM_CXICON, SM_CXSMICON, SendMessageW, WM_SETICON};
use windows::Win32::UI::WindowsAndMessaging::{MINMAXINFO, WM_GETMINMAXINFO};
use windows::Win32::UI::WindowsAndMessaging::{SPI_SETDESKWALLPAPER, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SetWindowPos, WM_DPICHANGED, WM_SETTINGCHANGE};

/// How long the pointer takes to where the agent acts, and the ring of a click to go out.
const GLIDE: Duration = Duration::from_millis(560);
const RING: Duration = Duration::from_millis(520);
/// How long, in milliseconds: the picture of a session that begins to show takes to open and its log to
/// slide in; the screen before it to go; the toast that says so to come or go, and how long it stays; one
/// backdrop to come over another; the ring of a chosen backdrop to come; a pressed tile to get smaller, and
/// to get back; the light round a picture that is not heard from to come and go once; the ring from the
/// status line's dot to go out once.
const OPENS: u64 = 560;
const SLIDES: u64 = 380;
const EMPTY_GOES: u64 = 260;
const EMPTY_COMES: u64 = 700;
const TOAST_MOVES: u64 = 320;
const TOAST_STAYS: Duration = Duration::from_millis(2600);
const WALL_CROSS: u64 = 420;
const CHOSEN: u64 = 160;
const PRESS: u64 = 140;
const BREATH: u64 = 1600;
const PING: u64 = 1400;
/// The timer that looks for news (and draws what goes on and on), and the one that draws what moves: as
/// often as a screen shows, only while something does.
const TIMER: usize = 1;
const TIMER_MOVING: usize = 2;
/// Corner brackets: they close in from LOCK_EARLY before the pointer arrives, stay for LOCK_HOLD, then fade.
const LOCK_EARLY: Duration = Duration::from_millis(120);
const LOCK_CLOSE: Duration = Duration::from_millis(220);
const LOCK_HOLD: Duration = Duration::from_millis(1100);
const LOCK_FADE: Duration = Duration::from_millis(250);

/// What moves in the window by itself, and since when: each thing is drawn by how far along it is
/// (`watch_move`). `settle` keeps it in step with what is so.
struct Motion {
    /// Since when the session on screen shows: its picture opens, its log slides in, its header comes in.
    opened: Option<Instant>,
    /// Since when the screen without a session shows; and when it stopped showing, for a session.
    empty: Option<Instant>,
    emptied: Option<Instant>,
    /// Since when the toast shows that says a session opened.
    toast: Option<Instant>,
    /// The picture as one of a session that is not heard from; the bar that says so; the bar the agent asks
    /// with; the map of a desktop the camera is zoomed in on.
    dim: Shown,
    unheard: Shown,
    asks: Shown,
    map: Shown,
    /// The settings sheet, and the pictures of one that is going; the switch of the camera in it.
    sheet: Shown,
    gone: Option<Tiles>,
    follows: Shown,
    /// Whether there is a backdrop; and the one before, while another comes over it, since when.
    walled: Shown,
    wall: Option<(Wall, Instant)>,
    /// The tile that was chosen before, since another is; the tile pressed last, and when.
    chose: Option<(usize, Instant)>,
    pressed: Option<(usize, Instant)>,
    /// What the status line says, and how many actions the line under the log counts.
    status: Swap<Line>,
    foot: Swap<u64>,
}

impl Motion {
    /// Of a window that opens at `now` with nothing on show: with a backdrop or not, its camera following
    /// or not.
    fn new(now: Instant, walled: bool, follows: bool) -> Motion {
        Motion {
            opened: None,
            empty: Some(now),
            emptied: None,
            toast: None,
            dim: Shown::new(false, 420, mv::OUT),
            unheard: Shown::new(false, 260, mv::OUT),
            asks: Shown::new(false, 260, mv::OUT),
            map: Shown::new(false, 260, mv::OUT),
            sheet: Shown::new(false, 170, mv::OUT),
            gone: None,
            follows: Shown::new(follows, 200, mv::OUT),
            walled: Shown::new(walled, 360, mv::EASE),
            wall: None,
            chose: None,
            pressed: None,
            status: Swap::new(Line::waiting()),
            foot: Swap::new(0),
        }
    }

    /// Another session shows from `now` on (`said`: with a toast), or none: what was of the one before is
    /// as it is without one, at once.
    fn session(&mut self, shows: bool, said: bool, now: Instant) {
        for shown in [&mut self.dim, &mut self.unheard, &mut self.asks, &mut self.map] {
            shown.set(false, now, false);
        }
        // The screen without a session goes softly when it was really there (not the moment a window
        // opens on a session that runs already).
        self.emptied = self.empty.take().filter(|t| shows && now.saturating_duration_since(*t) >= Duration::from_millis(300)).map(|_| now);
        (self.opened, self.toast) = (shows.then_some(now), (shows && said).then_some(now));
        if !shows {
            self.empty = Some(now);
        }
    }

    /// Whether anything of it is on its way at `now`: then the window is drawn as often as a screen shows.
    fn moving(&self, now: Instant) -> bool {
        let since = |t: Option<Instant>, ms: u64| mv::going(t, now, ms);
        since(self.opened, OPENS)
            || since(self.empty, EMPTY_COMES)
            || since(self.emptied, EMPTY_GOES)
            || since(self.toast, TOAST_MOVES)
            || since(self.toast.map(|t| t + TOAST_STAYS), TOAST_MOVES)
            || [&self.dim, &self.unheard, &self.asks, &self.map, &self.sheet, &self.follows, &self.walled].iter().any(|shown| shown.moving(now))
            || since(self.wall.as_ref().map(|(_, t)| *t), WALL_CROSS)
            || since(self.chose.map(|(_, t)| t), CHOSEN)
            || since(self.pressed.map(|(_, t)| t), 2 * PRESS)
            || self.status.moving(now)
            || self.foot.moving(now)
    }
}

/// The settings sheet is closed: `softly` (it goes back to its button), or at once.
fn close_sheet(s: &mut State, softly: bool) {
    let now = Instant::now();
    s.mv.gone = s.sheet.take().filter(|_| softly);
    s.mv.sheet.set(false, now, softly);
}

/// What moves follows what is so: looked at with every tick, and when the person did something.
fn settle(s: &mut State, now: Instant) {
    let (line, asks) = {
        let asking = asked(s).filter(|_| s.shown.is_some());
        (status(s, asking), asking.is_some())
    };
    // Taking control and handing it back are done with a key: said at once.
    let softly = line.held == s.mv.status.get().held;
    s.mv.status.set(line, now, softly);
    s.mv.foot.set(s.action.as_ref().map_or(0, |(a, _)| a.n), now, true);
    s.mv.dim.set(s.lost.is_some(), now, true);
    s.mv.unheard.set(s.lost.is_some(), now, true);
    s.mv.asks.set(asks && s.lost.is_none(), now, true);
    s.mv.map.set(s.shown.is_some() && s.cam.zoom(now) > cam::ZOOMED, now, true);
    // What is over is let go of.
    // (By the clock, not by what moves: where nothing moves the toast still stays its time.)
    if s.mv.toast.is_some_and(|t| now.saturating_duration_since(t) >= TOAST_STAYS + Duration::from_millis(TOAST_MOVES + 40)) {
        s.mv.toast = None;
    }
    if s.mv.gone.is_some() && !s.mv.sheet.moving(now) {
        s.mv.gone = None;
    }
    if s.mv.wall.as_ref().is_some_and(|(_, t)| !mv::going(Some(*t), now, WALL_CROSS)) {
        s.mv.wall = None;
    }
}

/// Whether the window is to be drawn as often as a screen shows: something in it is on its way.
fn in_motion(s: &State, now: Instant) -> bool {
    s.mv.moving(now)
        || s.cam.moving(now)
        || mv::going(s.to.is_some().then_some(s.glide_start), now, GLIDE.as_millis() as u64)
        || s.ring.is_some_and(|(_, t)| now < t + RING + Duration::from_millis(40))
        || s.lock.is_some_and(|(_, _, t)| now < t + LOCK_HOLD + LOCK_FADE + Duration::from_millis(40))
        || s.back.is_some_and(|t| now.saturating_duration_since(t) < BACK_FLASH + Duration::from_millis(40))
        // A new row of the log makes room for itself and is lit a moment.
        || s.log.front().is_some_and(|(_, t)| mv::going(Some(*t), now, 1100))
}

/// The ground of the screen that waits for a session, where it has room for it (`look::waits_art`): the
/// window's own colour, and over it Pel in lines, as high as the body and at its right, faint. Whether it was
/// drawn: then the screen's parts stand beside it.
fn waits_ground(canvas: &mut Canvas, l: &look::Layout, art: Option<&Frame>) -> bool {
    let Some(art) = art.filter(|a| look::waits_art(l, a.w, a.h)) else { return false };
    let body = l.body;
    canvas.fill(body, look::WIN, 1.0);
    let high = (body.bottom - body.top) as f32;
    let wide = high * art.w as f32 / art.h.max(1) as f32;
    let over = [body.right as f32 - wide, body.top as f32, body.right as f32, body.bottom as f32];
    canvas.group(body, 0.55, 1.0, (0.0, 0.0), (0.0, 0.0));
    // (The picture's own ground, for the part of the body left of it.)
    canvas.fill(body, (0x0a, 0x0a, 0x0c), 1.0);
    let drawn = canvas.picture(SLOT_WAITS, art.pixels(), body, over, 0.0, false);
    canvas.ungroup();
    drawn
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
    /// What the agent did last, and when this window saw it; no time: it was done before this window came.
    action: Option<(LastAction, Option<Instant>)>,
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
    /// Whether the toast of a session that opened stood at the last tick.
    toasted: bool,
    /// What is drawn behind the screen that waits for a session: Pel, in lines.
    waits: Option<Frame>,
    /// Whether anything was on its way at the last tick: what has come to its end since is drawn there once.
    moved: std::cell::Cell<bool>,
    /// The whole seconds the times on screen were old at the last tick (`ages`; and of the log's rows, all
    /// together): drawn anew when one is another.
    aged: ([Option<u64>; 3], u64),
    pictured: std::cell::Cell<Option<Pictured>>,
    /// How round that picture's corners were drawn: beyond the rounding the window's ground shows.
    corner: std::cell::Cell<f32>,
    /// What can be pressed beside the picture, as the last paint drew it.
    buttons: std::cell::RefCell<Buttons>,
    /// Since when the guest of the session on screen is not heard from (its picture is shown dimmed), and when
    /// it was heard from again after that.
    lost: Option<Instant>,
    back: Option<Instant>,
    /// The agents that may open a session, and whether doppeldesk is registered with each: shown while there is
    /// no session.
    known: Vec<look::Known>,
    /// The session that was on screen before: whose it was, and when it ended.
    last: Option<(String, Instant)>,
    /// What happened in the session on screen since this window shows it, the newest first (at most LOG_MAX),
    /// and when this window saw it.
    log: std::collections::VecDeque<(Event, Instant)>,
    /// Which part of the agent desktop the picture shows.
    cam: Camera,
    /// The window in front on the agent desktop (`WinRect::id`; 0: none), as the last frame told.
    front: u64,
    /// The last picture of all of the desktop, while the one on show is of a part of it: drawn under that one
    /// where the camera shows more than it has (going back out, before the guest's next picture is here).
    under: Option<Frame>,
    /// The part asked of the guest of the session on screen (`View::crop`), as last told.
    asked: Option<[i32; 4]>,
    /// A part of a wheel notch turned over the picture, for the camera's zoom.
    turned: i32,
    /// What the person chose (kept in the registry, `watch_set`): whether the camera follows the agent by
    /// itself, and the backdrop; what is drawn for that backdrop; and the colour a plain one has.
    camera: bool,
    backdrop: Backdrop,
    wall: Wall,
    plain: Rgb,
    /// The settings sheet, while it is open: the pictures of its tiles.
    sheet: Option<Tiles>,
    /// A dialog to ask the person with, as soon as this state is not in use.
    want: Option<Want>,
    /// What is on its way in the window.
    mv: Motion,
    wic: IWICImagingFactory,
    /// What the window is drawn with (it keeps the drawing surface and the picture's bitmap between paints).
    canvas: std::cell::RefCell<Canvas>,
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
    /// When this window's control was confirmed last (asked for, until then), and whether the bar that says
    /// where input goes showed at the last tick (`control_bar`).
    since: Option<Instant>,
    bar: bool,
    /// The point of the agent desktop the guest was asked about last (`Action::Hover`): where the pointer is
    /// over the picture with no button held; none while it is anywhere else.
    hover: Option<(i32, i32)>,
    /// The pointer's shape as it was set last, and the one it had where the button that is held went down.
    shape: Shape,
    grip: Shape,
}

/// The pointer's shape over the picture: sizing arrows where a press would size a window of the agent desktop.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Shape {
    #[default]
    Arrow,
    WestEast,
    NorthSouth,
    NorthwestSoutheast,
    NortheastSouthwest,
}

impl Shape {
    /// For a part of a window's frame (what WM_NCHITTEST calls it): its borders and corners.
    fn of(part: isize) -> Shape {
        match part {
            10 | 11 => Shape::WestEast,
            12 | 15 => Shape::NorthSouth,
            13 | 17 => Shape::NorthwestSoutheast,
            14 | 16 => Shape::NortheastSouthwest,
            _ => Shape::Arrow,
        }
    }

    /// The system's cursor of that shape; None for the arrow (the window class's own).
    fn cursor(self) -> Option<windows::Win32::UI::WindowsAndMessaging::HCURSOR> {
        use windows::Win32::UI::WindowsAndMessaging::{IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE};
        let id = match self {
            Shape::Arrow => return None,
            Shape::WestEast => IDC_SIZEWE,
            Shape::NorthSouth => IDC_SIZENS,
            Shape::NorthwestSoutheast => IDC_SIZENWSE,
            Shape::NortheastSouthwest => IDC_SIZENESW,
        };
        unsafe { LoadCursorW(None, id) }.ok()
    }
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
        let canvas = Canvas::new().map_err(|e| e.to_string())?;
        let (camera, backdrop) = (set::camera(), set::backdrop());
        let wall = wall_of(&wic, &backdrop);
        mv::set_still(mv::read_still());
        let mut cam = Camera::new(now);
        cam.still = mv::still();
        if !camera {
            cam.mode = cam::Mode::All;
        }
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
                toasted: false,
                waits: back::load_kept(&wic, back::PEL_WAITS, WALL_MAX).map(|(w, h, bgra)| Frame::new(w, h, bgra)),
                moved: std::cell::Cell::new(true), // what the first paint drew on its way is drawn at its end too
                aged: ([None; 3], 0),
                pictured: Default::default(),
                corner: Default::default(),
                buttons: Default::default(),
                lost: None,
                back: None,
                known: known_agents(),
                last: None,
                log: Default::default(),
                cam,
                front: 0,
                under: None,
                asked: None,
                turned: 0,
                camera,
                plain: match backdrop {
                    Backdrop::Colour(c) => c,
                    _ => set::PLAIN,
                },
                backdrop,
                mv: Motion::new(now, wall.shows(), camera),
                wall,
                sheet: None,
                want: None,
                wic,
                canvas: canvas.into(),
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
            &HSTRING::from(W::WindowTitle.s()),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| e.to_string())?;
        set_icons(hwnd);
        // A dark title bar, whatever the system's app mode: the window is dark. (An older Windows that does not
        // know the attribute keeps its light one.)
        let dark = windows::core::BOOL::from(true);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, size_of_val(&dark) as u32);
        STATE.with_borrow(|s| s.as_ref().map(|s| caption(hwnd, &s.wall)));
        // As big as it was designed (a client area of 1160 x 688 on a 96 DPI screen), on the screen it opened on.
        let k = scale(hwnd);
        let mut outer = RECT { left: 0, top: 0, right: px(k, 1160.0), bottom: px(k, 688.0) };
        let _ = AdjustWindowRectExForDpi(&mut outer, WS_OVERLAPPEDWINDOW, false, WS_EX_APPWINDOW, GetDpiForWindow(hwnd));
        let _ = SetWindowPos(hwnd, None, 0, 0, outer.right - outer.left, outer.bottom - outer.top, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        let _ = ShowWindow(hwnd, SW_SHOW);
        SetTimer(Some(hwnd), TIMER, 33, None);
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
            WM_TIMER if wp.0 == TIMER_MOVING => {
                // Drawn again while something is on its way; then this timer ends. (Not looked at while the
                // state is in use: the next time, then.)
                let moving = STATE.with(|s| s.try_borrow().ok().map(|s| s.as_ref().is_some_and(|s| in_motion(s, Instant::now()))));
                match moving {
                    Some(true) => {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    Some(false) => {
                        let _ = KillTimer(Some(hwnd), TIMER_MOVING);
                    }
                    None => {}
                }
                LRESULT(0)
            }
            WM_TIMER | WM_FILES_CHANGED => {
                let (changed, moving) = STATE.with_borrow_mut(|s| s.as_mut().map(|s| (tick(s, hwnd), in_motion(s, Instant::now()))).unwrap_or((false, false)));
                if moving {
                    SetTimer(Some(hwnd), TIMER_MOVING, 15, None);
                }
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
            WM_GETMINMAXINFO => {
                // No smaller than `LEAST`, on the screen it is on.
                let k = scale(hwnd);
                let mut outer = RECT { left: 0, top: 0, right: px(k, LEAST.0), bottom: px(k, LEAST.1) };
                let _ = AdjustWindowRectExForDpi(&mut outer, WS_OVERLAPPEDWINDOW, false, WS_EX_APPWINDOW, GetDpiForWindow(hwnd));
                if let Some(info) = (lp.0 as *mut MINMAXINFO).as_mut() {
                    info.ptMinTrackSize = POINT { x: outer.right - outer.left, y: outer.bottom - outer.top };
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
            WM_DPICHANGED => {
                // Moved to a screen of another scale: the size Windows proposes keeps the window as big as it looked.
                let to = *(lp.0 as *const RECT);
                let _ = SetWindowPos(hwnd, None, to.left, to.top, to.right - to.left, to.bottom - to.top, SWP_NOZORDER | SWP_NOACTIVATE);
                set_icons(hwnd);
                LRESULT(0)
            }
            WM_SETTINGCHANGE => {
                // Windows may have been told to show animations, or none.
                mv::set_still(mv::read_still());
                // Another wallpaper on this PC: the backdrop may be drawn from it. (Not while the state is in
                // use: then it is the old one until the next change.)
                STATE.with(|s| {
                    if let Ok(mut s) = s.try_borrow_mut()
                        && let Some(s) = s.as_mut()
                    {
                        s.cam.still = mv::still();
                        if wp.0 != SPI_SETDESKWALLPAPER.0 as usize {
                            return;
                        }
                        s.wall = wall_of(&s.wic, &s.backdrop);
                        s.mv.walled.set(s.wall.shows(), Instant::now(), false);
                        s.mv.wall = None;
                        caption(hwnd, &s.wall);
                        if s.sheet.is_some() {
                            s.sheet = Some(tiles_of(&s.wic, &s.backdrop));
                        }
                    }
                });
                let _ = InvalidateRect(Some(hwnd), None, false);
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            // Over the client area: sizing arrows where a press would size a window of the agent desktop.
            windows::Win32::UI::WindowsAndMessaging::WM_SETCURSOR if (lp.0 & 0xFFFF) == 1 => {
                // (The arrow, while the state is in use: the next move or tick sets it right.)
                let shape = STATE.with(|s| {
                    s.try_borrow_mut().ok().and_then(|mut s| {
                        s.as_mut().map(|s| {
                            s.ctl.shape = shape_now(s);
                            s.ctl.shape
                        })
                    })
                });
                match shape.unwrap_or_default().cursor() {
                    Some(cursor) => {
                        windows::Win32::UI::WindowsAndMessaging::SetCursor(Some(cursor));
                        LRESULT(1)
                    }
                    None => DefWindowProcW(hwnd, msg, wp, lp),
                }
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
            WM_KEYDOWN | WM_SYSKEYDOWN | WM_CHAR | WM_IME_CHAR | WM_SYSCHAR | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_MOUSEMOVE
            | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_RBUTTONDBLCLK | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_MBUTTONDBLCLK | WM_MOUSEWHEEL => {
                // What the person did is sent at once (when no batch is on its way), not at the next timer tick.
                let (used, want) = STATE.with_borrow_mut(|s| {
                    s.as_mut().map_or((false, None), |s| {
                        let used = input(s, hwnd, msg, wp, lp);
                        // Also the hand-back ("done" without control): control is off then, the word still goes.
                        if used && (s.ctl.on || s.ctl.say.release) {
                            control_tick(s);
                        }
                        if used {
                            settle(s, Instant::now());
                        }
                        (used, s.want.take())
                    })
                });
                // A picture or a colour to ask the person for: with a dialog of Windows, which runs until it
                // is answered, while the state is free for the timer and the painting.
                if let Some(want) = want {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    let got = ask_person(hwnd, want);
                    STATE.with_borrow_mut(|s| {
                        if let (Some(s), Some(b)) = (s.as_mut(), got) {
                            // A file that is no picture is not a backdrop: what was chosen before stays.
                            let picture = match &b {
                                Backdrop::File(p) => back::load(&s.wic, p, 16).is_some(),
                                _ => true,
                            };
                            if picture {
                                choose(s, hwnd, b);
                            }
                        }
                    });
                }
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
                let _ = BeginPaint(hwnd, &mut ps);
                let again = STATE.with_borrow(|s| s.as_ref().is_some_and(|s| paint(s, hwnd)));
                let _ = EndPaint(hwnd, &ps);
                if again {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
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

fn client(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut r) };
    r
}

fn pointer_now(s: &State, now: Instant) -> (f64, f64) {
    let Some(to) = s.to else { return s.from.unwrap_or((0.0, 0.0)) };
    let Some(from) = s.from else { return to };
    // Slow, fast, slow, as what moves across a screen; there at once where nothing moves.
    let e = mv::IN_OUT.at(mv::share(s.glide_start, now, GLIDE.as_millis() as u64)) as f64;
    (from.0 + (to.0 - from.0) * e, from.1 + (to.1 - from.1) * e)
}

/// The name beside the pointer.
const TAG: Font = Font::text(11.0, 600);

/// How long the bar that says where input goes stays once control is taken: it lies over the top of the
/// picture, where the person may have to click (a browser's tabs and address are there).
const CONTROL_BAR: Duration = Duration::from_secs(4);
/// How long the picture's edge is lit after its session is heard from again, and how long the status line
/// says so.
const BACK_FLASH: Duration = Duration::from_millis(700);
const BACK_SAID: Duration = Duration::from_secs(5);
/// An action newer than this is the agent at work; after it, the agent waits.
const AT_WORK: Duration = Duration::from_secs(5);

/// Pixels of this window to one pixel of a 96 DPI screen.
fn scale(hwnd: HWND) -> f32 {
    match unsafe { GetDpiForWindow(hwnd) } {
        0 => 1.0,
        dpi => dpi as f32 / 96.0,
    }
}

/// The smallest client area the window can be sized to, in units of a 96 DPI screen: the settings sheet
/// (340 wide, under the header's last button, as high as its longest note) is all in it, and the header's
/// buttons are.
pub(crate) const LEAST: (f32, f32) = (600.0, 440.0);

/// Whether the bar that says where input goes shows now.
fn control_bar(ctl: &Ctl, now: Instant) -> bool {
    ctl.on && ctl.say.acked && ctl.since.is_some_and(|t| now.saturating_duration_since(t) < CONTROL_BAR)
}

/// What the status line says: the colour of its dot, the colour of its word, the word for the state, what is
/// said after it, since when that is so (said as how long ago), and a problem to say with it. `held`: the
/// person has control or is taking it.
#[derive(Clone, Debug, PartialEq)]
struct Line {
    dot: Rgb,
    ink: Rgb,
    word: &'static str,
    said: String,
    when: Option<Instant>,
    problem: Option<String>,
    held: bool,
}

impl Line {
    /// The line while nothing shows.
    fn waiting() -> Line {
        Line { dot: look::DIM, ink: look::FG, word: W::Idle.s(), said: String::new(), when: None, problem: None, held: false }
    }

    /// What is said after the word: what happened, and after it a problem (with what goes between them), apart:
    /// the problem is kept whole where what happened is cut.
    fn text(&self) -> (String, String) {
        let said = match self.when {
            Some(t) => format!("{} · {}", self.said, ago(t.elapsed())),
            None => self.said.clone(),
        };
        match &self.problem {
            Some(p) if said.is_empty() => (said, p.clone()),
            Some(p) => (said, format!(" · ({p})")),
            None => (said, String::new()),
        }
    }
}

/// The status line of the window as it is now.
fn status(s: &State, asking: Option<&doppel_proto::Hold>) -> Line {
    let agent = s.agent.1;
    let (dot, ink, word, said) = match (&s.shown, &s.action) {
        (None, _) => (look::DIM, look::FG, W::Idle.s(), String::new()),
        _ if s.lost.is_some() => (look::AMBER, look::AMBER, W::Lost.s(), W::LostSaid.s().to_string()),
        _ if s.ctl.on && !s.ctl.say.acked => (agent, agent, W::TakingOver.s(), W::TakingOverSaid.s().to_string()),
        _ if s.ctl.on => (agent, agent, W::InControl.s(), W::InControlSaid.s().to_string()),
        _ if asking.is_some() => (agent, agent, W::Asking.s(), W::AskingSaid.with(&[("reason", asking.and_then(|h| h.reason.as_deref()).unwrap_or(W::NoReason.s()))])),
        _ if s.ctl.hold.as_ref().is_some_and(|h| h.person) => (look::MUT, look::FG, W::OtherWindowInControl.s(), W::AgentPaused.s().to_string()),
        (_, Some((_, Some(t)))) if t.elapsed() < AT_WORK => (look::OK, look::OK, W::Working.s(), String::new()),
        _ => (look::DIM, look::FG, W::Idle.s(), String::new()),
    };
    // Heard from again: said first for a while, whatever the state (what the agent asks is in its bar too).
    // Then what the agent did last, where nothing more pressing is said.
    let (said, when) = match (&s.shown, &s.action, s.back) {
        (None, ..) => (said, None),
        (_, _, Some(t)) if s.lost.is_none() && t.elapsed() < BACK_SAID => (W::Reconnected.s().to_string(), Some(t)),
        _ if !said.is_empty() => (said, None),
        (_, Some((a, t)), _) => (if a.is_failed() { W::FailedSaid.with(&[("what", &describe(a))]) } else { describe(a) }, *t),
        _ => (W::NothingDoneYet.s().to_string(), None),
    };
    Line { dot, ink, word, said, when, problem: s.ctl.problem.as_deref().map(problem_text), held: s.ctl.on }
}

/// How much of the toast of a session that opened at `since` is there at `now`: it comes, stays, and goes.
fn toast_level(since: Instant, now: Instant) -> f32 {
    if now.saturating_duration_since(since) < TOAST_STAYS { mv::OUT.at(mv::share(since, now, TOAST_MOVES)) } else { 1.0 - mv::OUT.at(mv::share(since + TOAST_STAYS, now, TOAST_MOVES)) }
}

/// How large a tile of the settings sheet is drawn, `since` it was pressed: a little smaller, and back.
fn pressed_size(since: Instant, now: Instant) -> f32 {
    let down = mv::OUT.at(mv::share(since, now, PRESS));
    let up = mv::OUT.at(mv::share(since + Duration::from_millis(PRESS), now, PRESS));
    1.0 - 0.05 * (down - up)
}

/// Draw the window. True when it has to be drawn once more: its drawing surface was lost and is made anew.
fn paint(s: &State, hwnd: HWND) -> bool {
    let area = client(hwnd);
    let now = Instant::now();
    // The window's own parts take a tint of the backdrop: a soft copy of the picture over all of the window,
    // or the colour. A backdrop that was just chosen comes softly (`glass`: how much of one is there), over
    // the one before it (`before`, and how much of the new one is over it: `crossed`).
    let glass = s.mv.walled.level(now);
    let before = s.mv.wall.as_ref().filter(|(w, t)| w.shows() && mv::share(*t, now, WALL_CROSS) < 1.0);
    let crossed = before.map_or(1.0, |(_, t)| mv::EASE.at(mv::share(*t, now, WALL_CROSS)));
    // The log of a session that begins to show slides in from the right.
    let whole_window = look::Layout { glass, ..layout(area, scale(hwnd)) };
    let l = match s.mv.opened.filter(|_| s.shown.is_some()) {
        Some(t) => whole_window.slid(mv::DRAWER.at(mv::share(t, now, SLIDES))),
        None => whole_window,
    };
    let k = l.k;
    let mut canvas = s.canvas.borrow_mut();
    if !canvas.begin(hwnd, area.right - area.left, area.bottom - area.top, k) {
        return false; // minimized: nothing to draw on
    }
    canvas.clear(look::WIN);
    let tint = |canvas: &mut Canvas, wall: &Wall, slot: usize, level: f32| match (&wall.tint, wall.colour) {
        (Some(t), _) if level > 0.0 => {
            let over = back::cover(t.w as f64, t.h as f64, (area.right - area.left) as f64, (area.bottom - area.top) as f64).map(|v| v as f32);
            if level < 1.0 {
                canvas.group(area, level, 1.0, (0.0, 0.0), (0.0, 0.0));
            }
            canvas.picture(slot, t.pixels(), area, over, 0.0, false);
            if level < 1.0 {
                canvas.ungroup();
            }
        }
        (None, Some(c)) => canvas.fill(area, back::tinted(look::WIN, c), level),
        _ => {}
    };
    if let Some((was, _)) = before {
        tint(&mut canvas, was, SLOT_TINT_WAS, glass);
    }
    tint(&mut canvas, &s.wall, SLOT_TINT, if before.is_some() { glass * crossed } else { glass });

    // The picture this paint draws, kept for the person's presses once it is on screen (below); and so what
    // can be pressed beside it.
    let mut pictured = None;
    let mut corner = 0.0;
    let mut buttons = Buttons::default();
    let mut drawn = Chips::default();
    let mut more = None;
    let in_control = s.ctl.on && s.ctl.say.acked;
    let asking = asked(s).filter(|_| s.shown.is_some());
    let last = s.last.as_ref().map(|(who, t)| W::LastSession.with(&[("who", who.as_str()), ("ago", &ago(t.elapsed()))])).unwrap_or_default();
    if let (Some(f), Some((name, _, live))) = (&s.frame, &s.shown) {
        let lost = s.lost.is_some();
        // A session that is not heard from: its picture, and what is drawn on it, is dimmed (`dim`: how
        // much, as it goes dim and comes back).
        let dim = s.mv.dim.level(now);
        let colour = look::mix(s.agent.1, dimmed(s.agent.1), dim);
        buttons.session = shown_id(&s.shown);
        // The camera is of this desktop (a session from before the guest told its desktop's size has none).
        let desk_px = desk_size(live, f);
        let filmed = live.screen_width > 0 && live.screen_height > 0 && s.cam.view(now)[2] >= 1.0;
        // (And of a person who lets it follow: turned off in the settings, it has no switch.)
        let switch = (filmed && s.camera).then(|| look::Switch { follow: s.cam.mode == cam::Mode::Follow, all: s.cam.mode == cam::Mode::All, frozen: s.cam.frozen() });
        let place = desk(name, live);
        let head = look::Head { name: &s.agent.0, colour: s.agent.1, place: &place, control: in_control, camera: switch, open: s.sheet.is_some(), age: mv::age(s.mv.opened, now) };
        let head = look::header(&canvas, &l, &head);
        (buttons.control, buttons.follow, buttons.all, buttons.more) = (Some(head.control), head.follow, head.all, Some(head.more));
        buttons.held = in_control;
        more = Some(head.more);
        // The log: as many of its rows as show, each with how long ago it was.
        let rows: Vec<look::Row> = s
            .log
            .iter()
            // More than fit: while new rows make room for themselves the last ones are still there, going
            // under the line below (the rows are cut there).
            .take(look::rows_drawn(&l, s.log.iter().map(|(_, t)| mv::age(Some(*t), now))))
            .map(|(event, t)| {
                let (sign, what, detail) = row_of(event);
                look::Row { sign, what, detail, when: ago(t.elapsed()), age: mv::age(Some(*t), now) }
            })
            .collect();
        // Under it, how many actions there were: said anew with each.
        let (counted, foot_level) = s.mv.foot.shown(now);
        let foot = match (&s.action, *counted) {
            (Some((_, Some(t))), n) if n > 0 => (if n == 1 { W::FootOneAgo } else { W::FootManyAgo }).with(&[("n", &n.to_string()), ("ago", &ago(t.elapsed()))]),
            (Some(_), n) if n > 0 => (if n == 1 { W::FootOne } else { W::FootMany }).with(&[("n", &n.to_string())]),
            _ => W::NoActionsYet.s().to_string(),
        };
        look::side(&canvas, &l, s.agent.1, s.action.as_ref().map_or(0, |(a, _)| a.n), &rows, (&foot, foot_level));
        let pr = picture_rect(l.room, desk_px);
        // The part of the desktop the frame's picture is of, and the part the picture's place shows: what the
        // camera looks at (whole pixels when it rests), or without a camera what the frame has.
        let part = part_shown(live, desk_px);
        let view = if filmed { s.cam.view(now) } else { part.map(f64::from) };
        let (sx, sy) = ((pr.right - pr.left) as f64 / view[2].max(1.0), (pr.bottom - pr.top) as f64 / view[3].max(1.0));
        // Agent desktop pixels -> window pixels.
        let spot = |p: (f64, f64)| ((pr.left as f64 + (p.0 - view[0]) * sx), (pr.top as f64 + (p.1 - view[1]) * sy));
        let over = |part: [i32; 4]| {
            let (a, z) = (spot((part[0] as f64, part[1] as f64)), spot((part[0] as f64 + part[2] as f64, part[1] as f64 + part[3] as f64)));
            [a.0 as f32, a.1 as f32, z.0 as f32, z.1 as f32]
        };
        let (on, whole) = (over(part), over([0, 0, desk_px.0, desk_px.1]));
        // f64 -> i32 saturates; adding then clamps to a range far outside any window, so nothing overflows later.
        let near = |v: f64| v.clamp(-100_000.0, 100_000.0) as i32;
        let map = |p: (f64, f64)| (near(spot(p).0), near(spot(p).1));
        // Where the frame does not have all that shows (the camera goes out, and the guest's next picture is
        // not here yet), the last picture of the whole desktop is drawn under it.
        let short = on[0] > pr.left as f32 + 0.5 || on[1] > pr.top as f32 + 0.5 || on[2] < pr.right as f32 - 0.5 || on[3] < pr.bottom as f32 - 0.5;
        let radius = look::CARD_RADIUS * k;

        // Light round the picture, under it: amber that comes and goes slowly while the session is not
        // heard from, green for a moment when it is again.
        let flash = s.back.map(|t| mv::OUT.at(mv::share(t, now, BACK_FLASH.as_millis() as u64))).filter(|gone| *gone < 1.0);
        canvas.clip(l.scr);
        if let Some(turned) = s.lost.and_then(|t| mv::turn(t, now, BREATH)) {
            let breath = if turned < 0.5 { mv::EASE_IN_OUT.at(2.0 * turned) } else { 1.0 - mv::EASE_IN_OUT.at(2.0 * turned - 1.0) };
            canvas.glow(look::grown(pr, px(k, 2.0)), radius + 2.0 * k, 26.0 * k, look::AMBER, 0.14 * breath);
            canvas.frame_round(look::grown(pr, px(k, 6.0)), radius + 6.0 * k, 4.0 * k, look::AMBER, 0.2 * breath);
        }
        if let Some(gone) = flash {
            canvas.glow(look::grown(pr, px(k, 2.0)), radius + 2.0 * k, 36.0 * k * (1.0 - gone), look::OK, 0.3 * (1.0 - gone));
        }
        canvas.unclip();

        // The picture of a session that begins to show opens from a line across its middle.
        let opened = mv::IN_OUT.at(s.mv.opened.map_or(1.0, |t| mv::share(t, now, OPENS)));
        if opened < 1.0 {
            let (middle, half) = ((pr.top + pr.bottom) as f32 / 2.0, ((pr.bottom - pr.top) as f32 / 2.0 + 2.0 * k) * opened);
            canvas.round(RECT { left: pr.left - px(k, 2.0), top: (middle - half).floor() as i32, right: pr.right + px(k, 2.0), bottom: (middle + half).ceil() as i32 }, radius);
        }

        // The desktop, once for every look of it that shows now (`passes`): as its picture has it, or
        // (`wall`) with this window's own backdrop behind its windows; as it is, or as one that is not heard
        // from (`lost`).
        let desktop = |canvas: &mut Canvas, wall: Option<(&Wall, usize)>, lost: bool| -> bool {
            let Some((wall, slot)) = wall else {
                // The desktop as its picture has it; where that is short, on the desktop's own colour.
                if short {
                    let ground = (0x26, 0x2a, 0x33);
                    canvas.fill_round(pr, radius, if lost { dimmed(ground) } else { ground }, 1.0);
                    if let Some(u) = &s.under {
                        canvas.picture(SLOT_UNDER, u.pixels(), pr, whole, radius, lost);
                    }
                }
                return canvas.picture(SLOT_FRAME, f.pixels(), pr, on, radius, lost);
            };
            // A desktop whose picture is put together of its windows on a plain ground: instead of that
            // ground this window's own backdrop, as large as the desktop, and on it each window where the
            // guest says it is, the one at the back first, with a shadow under it.
            canvas.round(pr, radius);
            match (&wall.picture, wall.colour) {
                (Some(p), _) => {
                    let c = back::cover(p.w as f64, p.h as f64, (whole[2] - whole[0]) as f64, (whole[3] - whole[1]) as f64).map(|v| v as f32);
                    canvas.picture(slot, p.pixels(), pr, [whole[0] + c[0], whole[1] + c[1], whole[0] + c[2], whole[1] + c[3]], 0.0, lost);
                }
                (None, Some(c)) => canvas.fill(pr, if lost { dimmed(c) } else { c }, 1.0),
                _ => {}
            }
            // A unit of the window, as large as the camera shows the desktop now.
            let zoom = k * s.cam.zoom(now) as f32;
            // (As many as a guest tells at most, those in front: the list is the agent desktop's own.)
            for w in live.windows[..live.windows.len().min(doppel_proto::WINDOWS_MAX)].iter().rev() {
                // What lies wholly inside the window's frame: the picture's pixels at its edge are part ground.
                let (a, z) = (spot((w.rect[0] as f64, w.rect[1] as f64)), spot((w.rect[2] as f64, w.rect[3] as f64)));
                let at = RECT { left: near((a.0 + 0.5).ceil()), top: near((a.1 + 0.5).ceil()), right: near((z.0 - 0.5).floor()), bottom: near((z.1 - 0.5).floor()) };
                if at.right <= at.left || at.bottom <= at.top {
                    continue;
                }
                // Beside what shows, its shadow may still reach in (36 wide, 14 lower): only a window farther
                // off than that is left out. (What is drawn beside the picture's place is cut by its layer.)
                let reach = (50.0 * zoom).ceil() as i32;
                if at.right <= pr.left - reach || at.bottom <= pr.top - reach || at.left >= pr.right + reach || at.top >= pr.bottom + reach {
                    continue;
                }
                if w.kind == doppel_proto::WinKind::Normal {
                    canvas.shadow(at, 0.0, 36.0 * zoom, (14.0 * zoom) as i32, 0.5);
                }
                canvas.shadow(at, 0.0, 6.0 * zoom, (2.0 * zoom) as i32, 0.3);
                canvas.clip(at);
                if let Some(u) = s.under.as_ref().filter(|_| short) {
                    canvas.picture(SLOT_UNDER, u.pixels(), pr, whole, 0.0, lost);
                }
                canvas.picture(SLOT_FRAME, f.pixels(), pr, on, 0.0, lost);
                canvas.unclip();
            }
            canvas.unround();
            true
        };
        let pass = |canvas: &mut Canvas, wall: Option<(&Wall, usize)>, lost: bool, level: f32| -> bool {
            if level <= 0.0 {
                return false;
            }
            if level < 1.0 {
                canvas.group(pr, level, 1.0, (0.0, 0.0), (0.0, 0.0));
            }
            let there = desktop(canvas, wall, lost);
            if level < 1.0 {
                canvas.ungroup();
            }
            there
        };
        // With a backdrop only a desktop whose picture is put together of its windows.
        let wall_now = (live.composed && s.wall.shows()).then_some((&s.wall, SLOT_WALL));
        let wall_was = before.filter(|_| live.composed).map(|(w, _)| (w, SLOT_WALL_WAS));
        let mut copied = false;
        if wall_now.is_none() || glass < 1.0 {
            copied |= pass(&mut canvas, None, dim >= 1.0, 1.0);
        }
        if let Some(was) = wall_was {
            copied |= pass(&mut canvas, Some(was), dim >= 1.0, glass);
        }
        if let Some(wall) = wall_now {
            copied |= pass(&mut canvas, Some(wall), dim >= 1.0, if wall_was.is_some() { glass * crossed } else { glass });
        }
        if dim > 0.0 && dim < 1.0 {
            pass(&mut canvas, wall_now, true, dim);
        }
        // A picture that could not be drawn is not there: no point of the window is a point of it. Nor is
        // one that still opens: only a band of it shows, and a press beside the band would be on nothing seen.
        pictured = (copied && opened >= 1.0).then_some((pr, view.map(|v| v.round() as i32), shown_id(&s.shown)));
        corner = radius;
        // The line round the picture says whose turn it is: the agent's colour while what the person clicks and
        // types goes to the agent desktop, amber while the session is not heard from.
        match (lost, in_control) {
            (true, _) => look::card_edge(&canvas, k, pr, 2.0, look::AMBER, 1.0),
            (_, true) => look::card_edge(&canvas, k, pr, 2.0, s.agent.1, 1.0),
            _ => look::card_edge(&canvas, k, pr, 1.0, look::EDGE, 1.0),
        }
        if let Some(gone) = flash {
            look::card_edge(&canvas, k, pr, 3.0, look::OK, 1.0 - gone);
        }
        // The window a drag holds, where it is going: the picture follows a moment later.
        let going = match s.ctl.press {
            Some((_, at, _, _, Some(to))) => outline(s.ctl.say.held, at, to),
            _ => s.ctl.left.map(|(r, _)| r),
        };
        if let Some([left, top, right, bottom]) = going {
            let (a, z) = (map((left as f64, top as f64)), map((right as f64, bottom as f64)));
            canvas.clip(pr);
            canvas.frame(RECT { left: a.0 - 1, top: a.1 - 1, right: z.0, bottom: z.1 }, look::line(k, 2.0), colour, 1.0);
            canvas.unclip();
        }
        // What marks the agent's action is drawn on the picture only: a point outside the part that shows is
        // not marked in the margin beside it.
        canvas.clip(pr);
        if let Some((rect, at, t)) = s.lock {
            let target = match rect {
                Some([left, top, right, bottom]) => {
                    let (a, z) = (map((left as f64, top as f64)), map((right as f64, bottom as f64)));
                    RECT { left: a.0, top: a.1, right: z.0, bottom: z.1 }
                }
                None => {
                    let ((cx, cy), half) = (map(at), px(k, 18.0));
                    RECT { left: cx - half, top: cy - half, right: cx + half, bottom: cy + half }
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
                draw_lock(&canvas, k, target, colour, t, s.ring.is_some_and(|(_, rt)| rt == t), now);
            }
        }
        // A click: a ring that goes out from it and fades.
        if let Some(((rx, ry), t)) = s.ring
            && now >= t
            && now < t + RING
        {
            let gone = mv::OUT.at((now - t).as_secs_f32() / RING.as_secs_f32());
            let size = 0.4 + 1.2 * gone;
            canvas.ring(map((rx, ry)), 19.0 * k * size, 2.0 * k * size, colour, 0.9 * (1.0 - gone));
        }
        if s.to.is_some() {
            let (x, y) = map(pointer_now(s, now));
            draw_pointer(&canvas, k, x, y, colour, darker(colour), 1.0);
            draw_tag(&canvas, k, x, y, &s.agent.0, (colour, look::mix(look::WHITE, dimmed(look::WHITE), dim)), pr);
        }
        canvas.unclip();
        // Zoomed in: where on the desktop that is, and how much (it comes up softly, and goes so).
        let mapped = s.mv.map.level(now);
        if filmed && mapped > 0.0 {
            let windows: Vec<[i32; 4]> = live.windows.iter().filter(|w| w.kind == doppel_proto::WinKind::Normal).map(|w| w.rect).collect();
            look::faded(&canvas, pr, mapped, (0.0, 6.0 * k * (1.0 - mapped)), || look::minimap(&canvas, k, pr, (desk_px.0 as f64, desk_px.1 as f64), view, &windows, colour));
        }
        if opened < 1.0 {
            canvas.unround();
        }

        // Minimized windows, over the picture's bottom edge: bright while the guest has confirmed this window's
        // control (a click brings one back), dim otherwise, also while control is only asked for. What is drawn
        // is kept: a press is judged by it (`chip_pressed`).
        drawn = Chips { session: shown_id(&s.shown), live: in_control, list: chips(l.room, k, &live.minimized) };
        for Chip { at, title, .. } in &drawn.list {
            let (ground, ink) = if drawn.live { (look::WIN3, look::FG) } else { (look::WIN2, look::DIM) };
            canvas.fill_round(*at, px(k, 6.0) as f32, ground, 1.0);
            canvas.frame_round(*at, px(k, 6.0) as f32, look::line(k, 1.0), look::EDGE, 1.0);
            let sign = RECT { left: at.left + px(k, 8.0), right: at.left + px(k, 24.0), ..*at };
            canvas.text(sign, "\u{E921}", Font::icon(10.0), ink, true);
            let label = RECT { left: sign.right + px(k, 4.0), right: at.right - px(k, 8.0), ..*at };
            canvas.text(label, &doppel_proto::plain(title, doppel_proto::MINIMIZED_TITLE), look::SMALL, ink, false);
        }

        // One bar over the top of the picture, for what the person has to know now. The bar of a session
        // that is not heard from, and the one the agent asks with, come down softly; the first goes so too.
        let comes = |level: f32, what: &dyn Fn()| look::faded(&canvas, l.scr, level, (0.0, -10.0 * k * (1.0 - level)), what);
        let unheard = || {
            // Where nothing moves the ring stands.
            let turn = s.lost.and_then(|t| mv::turn(t, now, 700)).unwrap_or(0.0);
            let (ground, edge) = Bar::WARN;
            look::info_bar(&canvas, &l, &Bar { lead: Lead::Spinner(turn), bold: W::LostBold.s(), text: W::LostText.s(), link: "", ground, edge });
        };
        if lost {
            comes(s.mv.unheard.level(now), &unheard);
        } else if let Some(hold) = asking {
            let level = s.mv.asks.level(now);
            let (_, done) = look::ask_rects(l.scr, k);
            comes(level, &|| look::ask_bar(&canvas, &l, s.agent.1, hold.reason.as_deref().unwrap_or(W::NoReason.s())));
            // Its button is pressed where it is drawn: once the bar has come.
            buttons.done = (level >= 1.0 && done.right > done.left).then(|| (done, hold.clone()));
        } else if control_bar(&s.ctl, now) {
            let (ground, edge) = Bar::PLAIN;
            let bar = Bar { lead: Lead::Icon('\u{E946}'), bold: "", text: W::ControlBar.s(), link: W::BackLink.s(), ground, edge };
            buttons.back = look::info_bar(&canvas, &l, &bar).1;
        } else {
            comes(s.mv.unheard.level(now), &unheard);
        }
        // The screen that showed before the session goes softly.
        if let Some(gone) = s.mv.emptied.map(|t| mv::OUT.at(mv::share(t, now, EMPTY_GOES))).filter(|gone| *gone < 1.0) {
            let body = whole_window.body;
            canvas.group(body, 1.0 - gone, 1.0 - 0.02 * gone, ((body.left + body.right) as f32 / 2.0, (body.top + body.bottom) as f32 / 2.0), (0.0, 0.0));
            let art = waits_ground(&mut canvas, &whole_window, s.waits.as_ref());
            look::empty(&canvas, &whole_window, &s.known, &last, None, art);
            canvas.ungroup();
        }
    } else {
        // It comes softly (after a session that ended).
        let there = s.mv.empty.map_or(1.0, |t| mv::OUT.at(mv::share(t, now, EMPTY_GOES)));
        if there < 1.0 {
            canvas.group(l.body, there, 1.0, (0.0, 0.0), (0.0, 0.0));
        }
        let art = waits_ground(&mut canvas, &l, s.waits.as_ref());
        look::empty(&canvas, &l, &s.known, &last, (!mv::still()).then(|| mv::age(s.mv.empty, now)), art);
        if there < 1.0 {
            canvas.ungroup();
        }
    }

    // The status line: what it says no more goes, then what it says now comes; its dot is that of now.
    let (line, level) = s.mv.status.shown(now);
    let dot = s.mv.status.get().dot;
    let ping = s.action.as_ref().filter(|_| s.mv.status.get().word == W::Working.s()).and_then(|(_, t)| mv::turn((*t)?, now, PING));
    let (act, problem) = line.text();
    look::chrome(&canvas, &l, &look::Status { dot, ink: line.ink, word: line.word, act: &act, problem: &problem, hint: if s.ctl.on { W::HintGiveBack.s() } else { W::HintTake.s() }, level, ping });
    // The toast of a session that just opened, over the header.
    if let (Some(level), Some((name, _, live))) = (s.mv.toast.map(|t| toast_level(t, now)).filter(|level| *level > 0.0), &s.shown) {
        let top = ((area.left + area.right) as f32 / 2.0, (l.head.top + px(k, 24.0)) as f32);
        canvas.group(area, level, 0.97 + 0.03 * level, (top.0, top.1 + 30.0 * k), (0.0, -16.0 * k * (1.0 - level)));
        look::toast(&canvas, &l, &s.agent.0, s.agent.1, &desk(name, live));
        canvas.ungroup();
    }
    // The settings sheet, over everything else: it grows from its button, and goes back to it.
    let sheet = s.mv.sheet.level(now);
    if let (Some(more), Some(tiles)) = (more, s.sheet.as_ref().or(s.mv.gone.as_ref()).filter(|_| sheet > 0.0)) {
        let note = look::note_lines(&canvas, k, note_of(&s.backdrop));
        let at = look::sheet_rects(l.head, more, k, note.len());
        fn tile<'a>(picture: Option<&'a Frame>, ground: Rgb, sign: Option<char>, words: &'a str, label: &'a str, off: bool) -> look::Tile<'a> {
            look::Tile { picture: picture.map(Frame::pixels), ground, sign, words, label, off }
        }
        let windows = |i: usize| tile(tiles[i].as_ref(), look::WIN, None, "", "", tiles[i].is_none());
        let file = tiles[5].as_ref();
        let shown = [
            tile(tiles[0].as_ref(), back::desk_colour(), None, "", W::TileAuto.s(), false),
            tile(tiles[1].as_ref(), look::WIN, None, "", W::TilePel.s(), false),
            windows(2),
            windows(3),
            windows(4),
            tile(file, look::WIN, file.is_none().then_some('\u{E8E5}'), if file.is_none() { W::TileFile.s() } else { "" }, "", false),
            tile(None, s.plain, None, W::TilePlain.s(), "", false),
            tile(None, (0x26, 0x2a, 0x33), None, W::TileAsIs.s(), "", false),
        ];
        // The ring of the one that is chosen comes as that of the one before goes.
        let ring = s.mv.chose.map_or(1.0, |(_, t)| mv::EASE.at(mv::share(t, now, CHOSEN)));
        let was = s.mv.chose.map(|(was, _)| (was, 1.0 - ring)).filter(|(_, left)| *left > 0.0);
        let pressed = s.mv.pressed.map(|(i, t)| (i, pressed_size(t, now)));
        if sheet < 1.0 {
            canvas.group(look::grown(at.at, px(k, 60.0)), sheet, 0.96 + 0.04 * sheet, (at.at.right as f32, at.at.top as f32), (0.0, -4.0 * k * (1.0 - sheet)));
        }
        look::sheet(&mut canvas, k, &at, look::Sheet { camera: s.mv.follows.level(now), colour: s.agent.1, tiles: shown, chosen: tile_of(&s.backdrop), ring, was, pressed, note: &note }, SLOT_TILE);
        if sheet < 1.0 {
            canvas.ungroup();
        }
        // Pressed only while it is open (one that goes is pressed no more), and its row and tiles only once
        // it has come: on the way they are drawn smaller and higher than where a press would be judged. Until
        // then a press on it is on the sheet, and does nothing.
        // (And a little higher than where it will be: that strip is the sheet's too, so that a press on
        // what shows of it does not close it.)
        let parts = if sheet >= 1.0 { at } else { look::SheetAt { at: RECT { top: at.at.top - px(k, 4.0), ..at.at }, camera: RECT::default(), tiles: [RECT::default(); 8] } };
        buttons.sheet = s.sheet.is_some().then_some(parts);
    }
    // Only what got onto the screen is what the person sees: when the paint is lost, the picture and the
    // buttons of the paint before are still there, and presses are still judged by them.
    // What this paint drew on its way (a line that was said just now, by a key) is drawn at its end too,
    // whenever the next tick comes.
    if in_motion(s, now) {
        s.moved.set(true);
    }
    match canvas.end() {
        Ok(()) => {
            s.pictured.set(pictured);
            s.corner.set(corner);
            *s.chips.borrow_mut() = drawn;
            *s.buttons.borrow_mut() = buttons;
            false
        }
        Err(again) => again,
    }
}

/// Corner brackets closing in on `target` until the pointer arrives at `at`, a tint on the click, then a fade.
fn draw_lock(canvas: &Canvas, k: f32, target: RECT, colour: Rgb, at: Instant, click: bool, now: Instant) {
    let Some(since) = now.checked_duration_since(at.checked_sub(LOCK_EARLY).unwrap_or(at)) else { return };
    if since > LOCK_EARLY + LOCK_HOLD + LOCK_FADE {
        return;
    }
    let close = (since.as_secs_f64() / LOCK_CLOSE.as_secs_f64()).min(1.0);
    let close = 1.0 - (1.0 - close).powi(3);
    let fade = 1.0 - (since.saturating_sub(LOCK_EARLY + LOCK_HOLD).as_secs_f64() / LOCK_FADE.as_secs_f64()).min(1.0);
    let pad = ((16.0 * (1.0 - close) + 5.0) * k as f64) as i32;
    let (l, t, r, b) = (target.left - pad, target.top - pad, target.right + pad, target.bottom + pad);
    let arm = ((r - l).min(b - t) / 3).clamp(px(k, 6.0), px(k, 14.0));
    let pressed = click && now >= at && now < at + RING;
    if pressed {
        let t = (now - at).as_secs_f64() / RING.as_secs_f64();
        canvas.fill(target, colour, (0.30 * (1.0 - t)) as f32);
    }
    let width = look::line(k, if pressed { 4.0 } else { 3.0 });
    // A line of an odd width lies on the middle of its pixels.
    let on = if width as i32 % 2 == 1 { 0.5 } else { 0.0 };
    for (cx, cy, dx, dy) in [(l, t, 1, 1), (r, t, -1, 1), (l, b, 1, -1), (r, b, -1, -1)] {
        let p = |x: i32, y: i32| (x as f32 + on, y as f32 + on);
        canvas.lines(&[p(cx, cy + dy * arm), p(cx, cy), p(cx + dx * arm, cy)], width, colour, fade as f32);
    }
}

/// The agent's name in a small coloured tag below and right of the pointer, kept inside the picture.
fn draw_tag(canvas: &Canvas, k: f32, x: i32, y: i32, name: &str, (colour, ink): (Rgb, Rgb), inside: RECT) {
    let (w, h) = (canvas.width(name, TAG) + px(k, 14.0), px(k, 18.5));
    let (mut left, mut top) = (x + px(k, 16.0), y + px(k, 20.0));
    if left + w > inside.right {
        left = x - w - px(k, 4.0);
    }
    if top + h > inside.bottom {
        top = y - h - px(k, 4.0);
    }
    let r = RECT { left, top, right: left + w, bottom: top + h };
    canvas.fill_round(r, px(k, 5.0) as f32, colour, 1.0);
    canvas.text(r, name, TAG, ink, true);
}

/// An arrow whose tip is at (x, y).
fn draw_pointer(canvas: &Canvas, k: f32, x: i32, y: i32, fill: Rgb, outline: Rgb, alpha: f32) {
    const SHAPE: [(f32, f32); 7] = [(0.0, 0.0), (0.0, 20.0), (5.5, 15.0), (9.0, 23.0), (12.5, 21.5), (9.0, 13.8), (16.0, 13.8)];
    let points = SHAPE.map(|(dx, dy)| (x as f32 + dx * k, y as f32 + dy * k));
    canvas.polygon(&points, fill, outline, 1.5 * k, alpha);
}

fn place(source: &str) -> String {
    if source == "sandbox" { W::Sandbox.s().into() } else { W::HiddenDesktop.s().into() }
}

/// Where a session's desktop is and how big, as the header says it.
fn desk(source: &str, live: &Live) -> String {
    match (live.screen_width, live.screen_height) {
        (0, _) | (_, 0) => place(source),
        (w, h) => format!("{} · {w}×{h}", place(source)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_smallest_window_holds_the_settings_sheet() {
        for k in [1.0, 1.25, 1.5, 2.0, 3.0] {
            let area = RECT { left: 0, top: 0, right: px(k, LEAST.0), bottom: px(k, LEAST.1) };
            let l = layout(area, k);
            // The header's last button: 32 wide, 12 from the window's right edge (`look::head`).
            let more = RECT { left: area.right - px(k, 44.0), top: l.head.top + px(k, 6.0), right: area.right - px(k, 12.0), bottom: l.head.bottom - px(k, 6.0) };
            let sheet = look::sheet_rects(l.head, more, k, usize::MAX).at;
            assert!(sheet.left >= 0 && sheet.right <= area.right && sheet.bottom <= area.bottom, "at {k}: {sheet:?} in {area:?}");
        }
    }

    #[test]
    fn the_bar_of_a_control_goes_away_by_itself() {
        let now = Instant::now();
        let mut ctl = Ctl { on: true, since: Some(now), ..Default::default() };
        assert!(!control_bar(&ctl, now), "asked for, not given yet: no bar");
        ctl.say.acked = true;
        assert!(control_bar(&ctl, now) && control_bar(&ctl, now + CONTROL_BAR - Duration::from_millis(1)));
        assert!(!control_bar(&ctl, now + CONTROL_BAR));
        ctl.on = false;
        assert!(!control_bar(&ctl, now));
    }

    #[test]
    fn a_session_that_opens_is_said_and_the_screen_before_it_goes() {
        let ms = Duration::from_millis;
        let now = Instant::now();
        // A window that opens on a session that runs already: the empty screen was not really there.
        let mut m = Motion::new(now, true, true);
        m.session(true, true, now + ms(40));
        assert_eq!((m.opened, m.emptied, m.empty, m.toast), (Some(now + ms(40)), None, None, Some(now + ms(40))));
        assert!(m.moving(now + ms(100)) && !m.moving(now + ms(40) + TOAST_STAYS + ms(TOAST_MOVES + 60)));
        // It ends: the empty screen again, and nothing left of the session.
        m.dim.set(true, now + ms(50), false);
        m.session(false, false, now + ms(5000));
        assert_eq!((m.opened, m.toast, m.empty, m.emptied), (None, None, Some(now + ms(5000)), None));
        assert_eq!(m.dim.level(now + ms(5000)), 0.0);
        // The next one, a while after: the empty screen goes softly; one this window comes to late is not said.
        m.session(true, false, now + ms(9000));
        assert_eq!((m.emptied, m.empty, m.toast), (Some(now + ms(9000)), None, None));

        // The toast comes, stays, and goes.
        assert_eq!(toast_level(now, now), 0.0);
        assert_eq!(toast_level(now, now + ms(TOAST_MOVES)), 1.0);
        assert_eq!(toast_level(now, now + TOAST_STAYS - ms(1)), 1.0);
        let going = toast_level(now, now + TOAST_STAYS + ms(40));
        assert!(going > 0.0 && going < 1.0, "{going}");
        assert_eq!(toast_level(now, now + TOAST_STAYS + ms(TOAST_MOVES)), 0.0);
        // A pressed tile is a little smaller for a moment.
        assert_eq!((pressed_size(now, now), pressed_size(now, now + ms(2 * PRESS))), (1.0, 1.0));
        assert!((pressed_size(now, now + ms(PRESS)) - 0.95).abs() < 1e-4);
        for t in 0..=2 * PRESS {
            assert!((0.95 - 1e-4..=1.0).contains(&pressed_size(now, now + ms(t))), "at {t}");
        }
    }

    #[test]
    fn the_status_line_says_how_long_ago_and_what_went_wrong() {
        let line = |said: &str, when: Option<Instant>, problem: Option<&str>| Line { said: said.to_string(), when, problem: problem.map(str::to_string), ..Line::waiting() };
        let text = |l: Line| { let (a, b) = l.text(); (a, b.to_string()) };
        assert_eq!(text(line("", None, None)), (String::new(), String::new()));
        assert_eq!(text(line("에이전트는 멈춰 있음", None, None)), ("에이전트는 멈춰 있음".into(), String::new()));
        assert_eq!(text(line("클릭", Some(Instant::now()), None)), ("클릭 · 방금".into(), String::new()));
        assert_eq!(text(line("", None, Some("안 됨"))), (String::new(), "안 됨".into()));
        assert_eq!(text(line("클릭", Some(Instant::now()), Some("안 됨"))), ("클릭 · 방금".into(), " · (안 됨)".into()));
        // Every backdrop has a tile of its own.
        let tiles: Vec<usize> = [Backdrop::Auto, Backdrop::Pel, Backdrop::Builtin(0), Backdrop::Builtin(2), Backdrop::File(PathBuf::from("a.png")), Backdrop::Colour((1, 2, 3)), Backdrop::None].iter().map(tile_of).collect();
        assert_eq!(tiles, [0, 1, 2, 4, 5, 6, 7]);
    }

}
