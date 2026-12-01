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
//!
//! Here: the window's State, its making and its messages (`run`, `wndproc`). In watch/: the person's control
//! (`ctl`), the log and its words (`log`), where the picture and buttons are (`map`), the drawing (`paint`), the
//! sessions followed (`sessions`), the settings sheet's actions (`sheet`). Beside: the agents' names and colours
//! (`watch_agent`) and the pictures kept (`watch_frame`).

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

// The parts that work on this window's State: each sees what is here (`use super::*`).
mod ctl;
mod ime;
mod log;
mod map;
mod paint;
mod sessions;
mod sheet;

use crate::text::W;
use crate::watch_agent::{agent_style, darker, known_agents};
use ctl::{OUTLINE_STAYS, Press, asked, capture_lost, commit, control_tick, hand_back_on_close, input, outline, problem_text, shape_now, show_shape};
use log::{Event, ago, began_at, describe, failed, logged, row_of};
use map::{Buttons, Chip, Chips, Mapping, Pictured, Pressed, button_pressed, chip_pressed, chips, control_pressed, desk_size, of_press, on_card, part_shown, picture_rect, seen_now, shown_id, to_agent, unit};
use paint::{BACK_FLASH, BACK_SAID, Line, control_bar, desk, paint, pointer_now, status};
use sessions::{CHANGED, WM_FILES_CHANGED, tick, watch_files};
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
    CS_DBLCLKS, WM_CAPTURECHANGED, WM_CHAR, WM_IME_CHAR, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_SETCONTEXT, WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDBLCLK, WM_MBUTTONDOWN,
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
    // Taking control and handing it back are done with a key, and what the IME composes is the person's typing:
    // said at once.
    let was = s.mv.status.get();
    let softly = line.held == was.held && !line.composing && !was.composing;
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
    /// The folders of the sessions found that run (`tray::running`, as the tray lists them), looked at with each
    /// beat: the agents told apart are these. (Whether a session comes on screen is looked at then, `sessions::comes_on`.)
    running: Vec<PathBuf>,
    /// What the person's IME is composing while they have control, and where they last pressed.
    ime: ime::Ime,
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
                ime: Default::default(),
                mv: Motion::new(now, wall.shows(), camera),
                wall,
                sheet: None,
                want: None,
                running: Vec::new(),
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
                let (changed, moving, given_up) = STATE.with_borrow_mut(|s| {
                    s.as_mut().map(|s| (tick(s, hwnd), in_motion(s, Instant::now()), s.ime.settle(s.ctl.on && s.ctl.say.acked))).unwrap_or((false, false, false))
                });
                // A composition of a control that ended: the IME gives it up too (it answers at once, so not
                // while the state is in use).
                if given_up {
                    ime::cancel(hwnd);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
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
            // The IME shows no box of its own here: what it composes is drawn on the picture (`ime`).
            WM_IME_SETCONTEXT => DefWindowProcW(hwnd, msg, wp, ime::no_box(lp)),
            WM_IME_STARTCOMPOSITION | WM_IME_COMPOSITION | WM_IME_ENDCOMPOSITION => {
                // An IME's messages come while the key or the press that made it compose is taken from the queue,
                // and from this window's own calls to it (`ime::cancel`, `ime::windows_at`), all made while the
                // state is not in use.
                STATE.with(|s| {
                    if let Ok(mut s) = s.try_borrow_mut()
                        && let Some(s) = s.as_mut()
                    {
                        let (typed, changed) = match msg {
                            WM_IME_STARTCOMPOSITION => {
                                s.ime.started();
                                (None, false)
                            }
                            WM_IME_ENDCOMPOSITION => (None, s.ime.ended()),
                            _ => s.ime.composed(ime::committed(hwnd, lp), ime::composing(hwnd, lp), s.ctl.on, s.ctl.on && s.ctl.say.acked),
                        };
                        // What it committed is sent at once, before the key that made it commit (which comes
                        // after this message), as what the person types is.
                        let sent = typed.is_some();
                        if let Some(text) = typed {
                            commit(s, text);
                            control_tick(s);
                        }
                        if sent || changed {
                            settle(s, Instant::now());
                            let _ = InvalidateRect(Some(hwnd), None, false);
                        }
                    }
                });
                // What it committed was taken here: not left to DefWindowProc, which would make it a WM_IME_CHAR,
                // and that a WM_CHAR posted behind the key that committed it (measured 2026-11-29: "가" then Enter
                // reached the agent desktop as Enter then "가"). Its start and end go on as before.
                if msg == WM_IME_COMPOSITION {
                    LRESULT(0)
                } else {
                    DefWindowProcW(hwnd, msg, wp, lp)
                }
            }
            // Never typed: what the IME commits comes with its WM_IME_COMPOSITION (above). Not left to DefWindowProc
            // either, which would make it a WM_CHAR.
            WM_IME_CHAR => LRESULT(0),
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
                let (used, want, give_up) = STATE.with_borrow_mut(|s| {
                    s.as_mut().map_or((false, None, false), |s| {
                        let used = input(s, hwnd, msg, wp, lp);
                        // Also the hand-back ("done" without control): control is off then, the word still goes.
                        if used && (s.ctl.on || s.ctl.say.release) {
                            control_tick(s);
                        }
                        if used {
                            settle(s, Instant::now());
                        }
                        (used, s.want.take(), std::mem::take(&mut s.ime.give_up))
                    })
                });
                // Control taken or handed back with a composition going on: the IME gives it up now (it answers at
                // once, so not while the state is in use), before anything it commits of it could come into the
                // control that begins.
                if give_up {
                    ime::cancel(hwnd);
                }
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
                let (again, tell) = STATE.with_borrow(|s| s.as_ref().map(|s| (paint(s, hwnd), s.ime.to_tell())).unwrap_or_default());
                let _ = EndPaint(hwnd, &ps);
                // Where the composition was drawn, for the IME's own windows (it is told with a message).
                if let Some(r) = tell {
                    ime::windows_at(hwnd, r);
                }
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

#[cfg(test)]
mod tests {
    use super::*;
    use paint::{pressed_size, toast_level};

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

}
