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
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, GUID_VendorMicrosoftBuiltIn, GUID_WICPixelFormat32bppBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone,
    WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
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
use crate::view::{Say, Source, asking, beating, read_hold, read_live, refresh, send_control};
use crate::watch_back as back;
use crate::watch_cam::{self as cam, Camera};
use crate::watch_draw::{Canvas, Font, Pixels, Rgb, dimmed};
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

/// Display name and colour (r, g, b) for an MCP client name (`clientInfo.name`).
pub fn agent_style(client: &str) -> (String, (u8, u8, u8)) {
    let client = &shown_name(client);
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
        (W::Agent.s().into(), (29, 158, 117))
    } else {
        const OTHERS: [(u8, u8, u8); 4] = [(29, 158, 117), (212, 83, 126), (186, 117, 23), (55, 138, 221)];
        let h = c.bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
        (client.trim().chars().take(24).collect(), OTHERS[h as usize % OTHERS.len()])
    }
}

/// What a client calls itself (anything it chose) as it can be shown, in the window's header, the tray's menu
/// and its notices: line breaks and tabs as spaces, other control characters (a NUL would end a notice's title
/// there) and the marks that turn text around left out.
fn shown_name(client: &str) -> String {
    let turns = |c: char| matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    client.chars().filter_map(|c| if c.is_whitespace() { Some(' ') } else if c.is_control() || turns(c) { None } else { Some(c) }).collect()
}

fn darker((r, g, b): (u8, u8, u8)) -> (u8, u8, u8) {
    ((r as f64 * 0.55) as u8, (g as f64 * 0.55) as u8, (b as f64 * 0.55) as u8)
}

struct Frame {
    w: i32,
    h: i32,
    bgra: Vec<u8>,
    /// Which picture this is, counted from 1 as they are decoded: the canvas keeps the bitmap it made of it.
    n: u64,
}

/// The pictures decoded so far (`Frame::n`).
static FRAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl Frame {
    /// A picture that was just read: it has a number of its own.
    fn new(w: i32, h: i32, bgra: Vec<u8>) -> Frame {
        Frame { w, h, bgra, n: FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1 }
    }

    fn pixels(&self) -> Pixels<'_> {
        Pixels { n: self.n, w: self.w, h: self.h, bgra: &self.bgra }
    }
}

/// The places the canvas keeps a picture in (`Canvas::picture`): the agent desktop's and the one that lies
/// under it, the backdrop, the tint of the window, and from SLOT_TILE on the backdrops of the settings sheet.
const SLOT_FRAME: usize = 0;
const SLOT_UNDER: usize = 1;
const SLOT_WALL: usize = 2;
const SLOT_TINT: usize = 3;
const SLOT_TILE: usize = 4;
/// (The backdrop before, and its tint, while another comes over them.)
const SLOT_WALL_WAS: usize = 12;
const SLOT_TINT_WAS: usize = 13;
const SLOT_WAITS: usize = 14;

/// The longest side of the backdrop as it is kept, of its small copy that tints the window, and of a tile
/// of the settings sheet.
const WALL_MAX: u32 = 2560;
const TINT_MAX: u32 = 160;
const TILE_MAX: u32 = 192;

/// What is drawn for the backdrop the person chose (`Backdrop`): behind the agent's windows, and as a tint
/// of the window's own parts. Nothing of it: the agent desktop is shown as it is.
#[derive(Default)]
struct Wall {
    /// A picture, and a small soft copy of it for the tint.
    picture: Option<Frame>,
    tint: Option<Frame>,
    /// Or a colour, when it is no picture.
    colour: Option<Rgb>,
}

impl Wall {
    /// Whether anything is drawn for it.
    fn shows(&self) -> bool {
        self.tint.is_some() || self.colour.is_some()
    }
}

/// Which tile of the settings sheet is `b`'s.
fn tile_of(b: &Backdrop) -> usize {
    match b {
        Backdrop::Auto => 0,
        Backdrop::Pel => 1,
        Backdrop::Builtin(i) => 2 + i,
        Backdrop::File(_) => 5,
        Backdrop::Colour(_) => 6,
        Backdrop::None => 7,
    }
}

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

/// What is drawn for `b`. A picture that cannot be read (it is gone, or no picture) is the wallpaper of this
/// PC; no wallpaper that is a picture, the colour of this PC's desktop.
fn wall_of(wic: &IWICImagingFactory, b: &Backdrop) -> Wall {
    match b {
        Backdrop::None => Wall::default(),
        Backdrop::Colour(c) => Wall { colour: Some(*c), ..Default::default() },
        Backdrop::Pel => match back::load_kept(wic, back::PEL_WALL, WALL_MAX) {
            Some((w, h, bgra)) => {
                let tint = back::load_kept(wic, back::PEL_WALL, TINT_MAX).map(|small| back::tint(&small, look::WIN)).map(|(w, h, bgra)| Frame::new(w, h, bgra));
                Wall { picture: Some(Frame::new(w, h, bgra)), tint, colour: None }
            }
            None => wall_of(wic, &Backdrop::Auto),
        },
        _ => {
            for path in back::files_of(b) {
                if let Some((w, h, bgra)) = back::load(wic, &path, WALL_MAX) {
                    let tint = back::load(wic, &path, TINT_MAX).map(|small| back::tint(&small, look::WIN)).map(|(w, h, bgra)| Frame::new(w, h, bgra));
                    return Wall { picture: Some(Frame::new(w, h, bgra)), tint, colour: None };
                }
            }
            Wall { colour: Some(back::desk_colour()), ..Default::default() }
        }
    }
}

/// The pictures of the settings sheet's tiles: the wallpaper, doppeldesk's own, three of Windows', and the file
/// that is chosen.
/// None where there is no such picture on this PC.
type Tiles = [Option<Frame>; 6];

fn tiles_of(wic: &IWICImagingFactory, b: &Backdrop) -> Tiles {
    let small = |path: Option<PathBuf>| path.and_then(|p| back::load(wic, &p, TILE_MAX)).map(|(w, h, bgra)| Frame::new(w, h, bgra));
    let file = match b {
        Backdrop::File(p) => Some(p.clone()),
        _ => None,
    };
    let own = back::load_kept(wic, back::PEL_WALL, TILE_MAX).map(|(w, h, bgra)| Frame::new(w, h, bgra));
    [small(back::wallpaper()), own, small(set::builtin_path(0)), small(set::builtin_path(1)), small(set::builtin_path(2)), small(file)]
}

/// The title bar's colour (Windows 11; an older one keeps its own): the window's dark grey, tinted as the
/// window is when it has a backdrop.
fn caption(hwnd: HWND, wall: &Wall) {
    let top = match (&wall.tint, wall.colour) {
        // The tint's top line, as one colour (it has the window's colour in it already).
        (Some(t), _) if t.w > 0 && t.bgra.len() >= t.w as usize * 4 => {
            let sum = t.bgra[..t.w as usize * 4].as_chunks::<4>().0.iter().fold([0u32; 3], |s, p| [s[0] + p[2] as u32, s[1] + p[1] as u32, s[2] + p[0] as u32]);
            Some(((sum[0] / t.w as u32) as u8, (sum[1] / t.w as u32) as u8, (sum[2] / t.w as u32) as u8))
        }
        (None, Some(c)) => Some(back::tinted(look::WIN, c)),
        _ => None,
    };
    let title = (0x20, 0x20, 0x22);
    let (r, g, b) = top.map_or(title, |t| look::mix(title, t, 0.4));
    let value = r as u32 | (g as u32) << 8 | (b as u32) << 16; // 0x00bbggrr
    let _ = unsafe { DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR, &value as *const _ as _, size_of_val(&value) as u32) };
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

/// The window's icons: Pel's face, as large as the taskbar and the title bar show it on the screen the window
/// is on (again when it comes to a screen of another scale). The ones it had are given back to Windows.
fn set_icons(hwnd: HWND) {
    unsafe {
        let dpi = GetDpiForWindow(hwnd);
        for (which, metric) in [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)] {
            if let Some(icon) = crate::tray::face_icon(GetSystemMetricsForDpi(metric, dpi)) {
                let old = SendMessageW(hwnd, WM_SETICON, Some(WPARAM(which as usize)), Some(LPARAM(icon.0 as isize)));
                if old.0 != 0 {
                    let _ = DestroyIcon(HICON(old.0 as _));
                }
            }
        }
    }
}

/// What the note under the backdrops says of the one that is chosen.
fn note_of(b: &Backdrop) -> &'static str {
    match b {
        Backdrop::Auto => W::NoteAuto.s(),
        Backdrop::Pel => W::NotePel.s(),
        Backdrop::Builtin(_) => W::NoteBuiltin.s(),
        Backdrop::File(_) => W::NoteFile.s(),
        Backdrop::Colour(_) => W::NoteColour.s(),
        Backdrop::None => W::NoteNone.s(),
    }
}

/// A dialog of Windows to ask the person with, once the window's state is not in use: for a picture, or
/// for another colour than this one.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Want {
    File,
    Colour(Rgb),
}

/// Ask the person (the dialog runs until it is answered; the window goes on being drawn meanwhile). None:
/// they chose nothing.
fn ask_person(hwnd: HWND, want: Want) -> Option<Backdrop> {
    use windows::Win32::Foundation::COLORREF;
    use windows::Win32::UI::Controls::Dialogs::{
        CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW, ChooseColorW, GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
        OPENFILENAMEW,
    };
    match want {
        Want::File => {
            let mut file = [0u16; 1024];
            let filter: Vec<u16> = format!("{}\0*.jpg;*.jpeg;*.png;*.bmp;*.gif;*.tif;*.tiff;*.webp;*.heic\0{}\0*.*\0\0", W::FilterPictures.s(), W::FilterAll.s()).encode_utf16().collect();
            let mut asked = OPENFILENAMEW {
                lStructSize: size_of::<OPENFILENAMEW>() as u32,
                hwndOwner: hwnd,
                lpstrFilter: windows::core::PCWSTR(filter.as_ptr()),
                lpstrFile: windows::core::PWSTR(file.as_mut_ptr()),
                nMaxFile: file.len() as u32,
                Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR,
                ..Default::default()
            };
            if !unsafe { GetOpenFileNameW(&mut asked) }.as_bool() {
                return None;
            }
            let len = file.iter().position(|c| *c == 0)?;
            let path: std::ffi::OsString = std::os::windows::ffi::OsStringExt::from_wide(&file[..len]);
            (len > 0 && len <= set::PATH_MAX).then(|| Backdrop::File(PathBuf::from(path)))
        }
        Want::Colour((r, g, b)) => {
            let mut own = [COLORREF(0x00ff_ffff); 16];
            let mut asked = CHOOSECOLORW {
                lStructSize: size_of::<CHOOSECOLORW>() as u32,
                hwndOwner: hwnd,
                rgbResult: COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16),
                lpCustColors: own.as_mut_ptr(),
                Flags: CC_RGBINIT | CC_FULLOPEN,
                ..Default::default()
            };
            let c = unsafe { ChooseColorW(&mut asked) }.as_bool().then_some(asked.rgbResult.0)?;
            Some(Backdrop::Colour((c as u8, (c >> 8) as u8, (c >> 16) as u8)))
        }
    }
}

/// The backdrop is `b` from now on: kept for the next time, and drawn.
fn choose(s: &mut State, hwnd: HWND, b: Backdrop) {
    if let Backdrop::Colour(c) = b {
        s.plain = c;
    }
    set::set_backdrop(&b);
    // The one before stays under it while it comes; the ring goes from that one's tile to this one's.
    let now = Instant::now();
    let before = std::mem::replace(&mut s.wall, wall_of(&s.wic, &b));
    s.mv.walled.set(s.wall.shows(), now, true);
    s.mv.wall = before.shows().then_some((before, now));
    if tile_of(&b) != tile_of(&s.backdrop) {
        s.mv.chose = Some((tile_of(&s.backdrop), now));
    }
    caption(hwnd, &s.wall);
    if let (Some(tiles), Backdrop::File(_)) = (s.sheet.as_mut(), &b) {
        *tiles = tiles_of(&s.wic, &b);
    }
    s.backdrop = b;
}

/// What a press on tile `i` of the settings sheet chooses: the wallpaper, one of Windows' pictures (when this
/// PC has it), a file or another colour (asked for with a dialog, `State::want`), the colour, or nothing.
fn pick(s: &mut State, hwnd: HWND, i: usize) {
    let b = match i {
        0 => Backdrop::Auto,
        1 => Backdrop::Pel,
        2..=4 if s.sheet.as_ref().is_some_and(|tiles| tiles[i].is_some()) => Backdrop::Builtin(i - 2),
        5 => {
            s.want = Some(Want::File);
            return;
        }
        6 if matches!(s.backdrop, Backdrop::Colour(_)) => {
            s.want = Some(Want::Colour(s.plain));
            return;
        }
        6 => Backdrop::Colour(s.plain),
        7 => Backdrop::None,
        _ => return,
    };
    choose(s, hwnd, b);
}

/// The window in front on the agent desktop, and the camera's measure (`unit`), for a camera that is told
/// to go in by the person.
fn front_unit(s: &State, hwnd: HWND) -> (Option<(u64, cam::Part)>, f64) {
    match (&s.shown, &s.frame) {
        (Some((_, _, l)), Some(f)) => (cam::front(&l.windows).map(|w| (w.id, cam::part_of(w.rect))), unit(hwnd, desk_size(l, f))),
        _ => (None, 0.0),
    }
}

/// The camera follows the agent by itself, or not: kept for the next time. Turned on, it goes in on the
/// window in front (unless the person has zoomed in themselves); turned off, out to all of the desktop.
fn set_camera(s: &mut State, hwnd: HWND, on: bool) {
    let now = Instant::now();
    s.camera = on;
    s.mv.follows.set(on, now, true);
    set::set_camera(on);
    s.cam.set_follow(on, now);
    if on && s.cam.zoom(now) <= cam::ZOOMED {
        let (front, unit) = front_unit(s, hwnd);
        s.cam.toggle(front, unit, now);
    }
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

/// The mouse buttons in the `wParam` of a mouse message: left, right, middle and the two at the side (MK_LBUTTON,
/// MK_RBUTTON, MK_MBUTTON, MK_XBUTTON1, MK_XBUTTON2).
const ANY_BUTTON: usize = 0x1 | 0x2 | 0x10 | 0x20 | 0x40;

/// How far (agent desktop pixels, each way) the pointer may be from the point the guest's answer is about for
/// that answer to count: the answer to where the pointer is now comes a moment later, and the shape must not
/// flicker while the pointer moves along a border.
const HOVER_NEAR: i64 = 8;

/// The pointer's shape with no button held: of what the guest said is under the point it was asked about
/// (`over`) while the pointer is still near that point (`at`: where it is now on the agent desktop; None: not
/// over the picture, or not in control).
fn pointer_shape(at: Option<(i32, i32)>, over: Option<doppel_proto::Over>) -> Shape {
    match (at, over) {
        (Some((x, y)), Some(o)) if (x as i64 - o.at[0] as i64).abs() <= HOVER_NEAR && (y as i64 - o.at[1] as i64).abs() <= HOVER_NEAR => Shape::of(o.part),
        _ => Shape::Arrow,
    }
}

/// The pointer's shape while a button is held on the picture: the one it had where the left button went down
/// (`grip`: a border's arrows stay for all of the drag that sizes by it, wherever the pointer goes), the arrow
/// for any other button. Nothing the guest says during the press changes it: an answer may be a drag's before.
fn pressed_shape(button: Button, grip: Shape) -> Shape {
    if button == Button::Left { grip } else { Shape::Arrow }
}

/// The shape the pointer has now over this window's picture.
fn shape_now(s: &State) -> Shape {
    if !(s.ctl.on && s.ctl.say.acked) {
        return Shape::Arrow;
    }
    match s.ctl.press {
        Some((button, ..)) => pressed_shape(button, s.ctl.grip),
        None => pointer_shape(s.ctl.hover, s.ctl.say.over),
    }
}

/// The pointer moved over this window with no button held, at (x, y): while the person is in control and it is
/// over the picture (not over a button of this window drawn on it), the guest is asked what is under it there.
fn hover(s: &mut State, x: i32, y: i32) {
    let session = shown_id(&s.shown);
    let own = s.sheet.is_some() || button_pressed(&s.buttons.borrow(), session, x, y).is_some() || chip_pressed(&s.chips.borrow(), session, true, x, y).is_some();
    let at = to_agent(s, x, y).filter(|_| s.ctl.on && s.ctl.say.acked && s.ctl.say.hovers && !own);
    if at != s.ctl.hover {
        s.ctl.hover = at;
        if let Some((x, y)) = at {
            pass(s, Action::Hover { x, y });
            control_tick(s);
        }
    }
}

/// Set the pointer's shape now, when it is not the one set last and the pointer is this window's: over its
/// client area, or anywhere while this window holds the mouse for a drag (Windows asks for the shape only when
/// the pointer moves, and not at all during a drag; the guest's answer comes while it rests). A shape that
/// could not be set now is not taken for set.
fn show_shape(s: &mut State, hwnd: HWND) {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetCapture;
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, IDC_ARROW, SetCursor, WindowFromPoint};
    let shape = shape_now(s);
    if s.ctl.shape == shape {
        return;
    }
    unsafe {
        let (mut p, mut client) = (POINT::default(), RECT::default());
        let mut over = || GetCursorPos(&mut p).is_ok() && WindowFromPoint(p) == hwnd && ScreenToClient(hwnd, &mut p).as_bool() && GetClientRect(hwnd, &mut client).is_ok() && p.x >= 0 && p.y >= 0 && p.x < client.right && p.y < client.bottom;
        if (GetCapture() == hwnd || over()) && let Some(cursor) = shape.cursor().or_else(|| LoadCursorW(None, IDC_ARROW).ok()) {
            SetCursor(Some(cursor));
            s.ctl.shape = shape;
        }
    }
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
fn chips(room: RECT, k: f32, told: &[doppel_proto::Minimized]) -> Vec<Chip> {
    let rects = chip_rects(room, k, told.len().min(doppel_proto::MINIMIZED_MAX));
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

/// The buttons for `n` minimized windows: a row along the bottom of the picture's room (`Layout::room`, at `k`
/// pixels to one of a 96 DPI screen), from its left, as many as fit.
fn chip_rects(room: RECT, k: f32, n: usize) -> Vec<RECT> {
    let (w, h, gap) = (px(k, 200.0), px(k, 28.0), px(k, 6.0));
    let bottom = room.bottom - gap;
    (0..n as i32)
        .map(|i| RECT { left: room.left + gap + i * (w + gap), top: bottom - h, right: room.left + gap + i * (w + gap) + w, bottom })
        .take_while(|r| r.right <= room.right && r.top >= room.top)
        .collect()
}

/// What can be pressed beside the picture and the minimized windows' buttons, as the last paint drew it, and
/// the session it was drawn for. A press is judged by these and nothing else: the person pressed what they saw.
#[derive(Default)]
struct Buttons {
    session: u64,
    /// The header's button: take control, or hand it back.
    control: Option<RECT>,
    /// The header's switch for the camera: follow the agent, or show all of the desktop.
    follow: Option<RECT>,
    all: Option<RECT>,
    /// The header's button of the settings, and their sheet while it is open.
    more: Option<RECT>,
    sheet: Option<look::SheetAt>,
    /// Whether this window's control was confirmed when they were drawn (the header's button said so): then
    /// the button hands back, otherwise it takes control. While control is asked for and not yet confirmed
    /// it still says "take", and a press on it is nothing more to do (Ctrl+] gives the asking up).
    held: bool,
    /// "Back to watching" in the bar over the top of the picture that says where input goes. The bar itself is
    /// no button: a press on it is on the picture under it.
    back: Option<RECT>,
    /// "Done" (hands back without taking control), and the request of the agent it was drawn for.
    done: Option<(RECT, doppel_proto::Hold)>,
}

/// What a press on one of the `Buttons` asks for.
#[derive(Debug, PartialEq)]
enum Pressed {
    /// Take control (true) or hand it back, as the button said when it was drawn: pressed after that has
    /// changed (Ctrl+] came between the paint and the press) it does nothing, and never the opposite.
    Control(bool),
    /// The agent's request (the one the button was drawn for) is done.
    Done(doppel_proto::Hold),
    /// The camera follows the agent (true), or shows all of the desktop.
    Follow(bool),
    /// Open the settings sheet, or close it.
    More,
    /// In the settings sheet: turn the camera's following on or off, choose the backdrop of a tile, or
    /// nothing (the sheet itself).
    Camera,
    Tile(usize),
    Sheet,
    /// Nothing: a button drawn for another session than the one on screen now.
    Nothing,
}

/// Whether a press on a button that was drawn to take control (`take`) or to hand it back turns the control
/// now (`on`: this window has it or asks for it; `acked`: it is confirmed): "take" only while this window only
/// watches, "hand back" only while its control is confirmed. So a button drawn before Ctrl+] came (once or
/// twice) never does the opposite of what it said, and never gives up a control that is only asked for.
fn control_pressed(take: bool, on: bool, acked: bool) -> bool {
    if take { !on } else { on && acked }
}

/// What a press at (x, y) is to the buttons drawn; None: on none of them (it may be on the picture).
fn button_pressed(drawn: &Buttons, session: u64, x: i32, y: i32) -> Option<Pressed> {
    let on = |r: &RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
    // The settings sheet lies over everything else.
    let what = if let Some(sheet) = drawn.sheet.as_ref().filter(|s| on(&s.at)) {
        if on(&sheet.camera) { Pressed::Camera } else { sheet.tiles.iter().position(on).map_or(Pressed::Sheet, Pressed::Tile) }
    } else if drawn.more.as_ref().is_some_and(on) {
        Pressed::More
    } else if drawn.back.as_ref().is_some_and(on) {
        Pressed::Control(false)
    } else if drawn.control.as_ref().is_some_and(on) {
        Pressed::Control(!drawn.held)
    } else if let Some((_, asked)) = drawn.done.as_ref().filter(|(r, _)| on(r)) {
        Pressed::Done(asked.clone())
    } else if drawn.follow.as_ref().is_some_and(on) {
        Pressed::Follow(true)
    } else if drawn.all.as_ref().is_some_and(on) {
        Pressed::Follow(false)
    } else {
        return None;
    };
    Some(if drawn.session == session { what } else { Pressed::Nothing })
}

/// One thing in the log at the right of the picture.
#[derive(Debug, Clone, PartialEq)]
enum Event {
    /// The first row of a session, with its desktop (`desk`). `started`: the row is of when the session
    /// started; otherwise (that is not known) of when this window began to show it.
    Began { desk: String, started: bool },
    Did(LastAction),
}

/// Since when the first row of a session's log is, and whether that is the session's start: it is, as long
/// ago as the agent's server wrote who it is into the session's folder (`age`, which it does on starting the
/// session); when that cannot be told, the row is of now, when this window began to show the session.
fn began_at(age: Option<Duration>, now: Instant) -> (bool, Instant) {
    match age.and_then(|d| now.checked_sub(d)) {
        Some(t) => (true, t),
        None => (false, now),
    }
}

/// How much of the log is kept: more than a window on any screen shows of it.
const LOG_MAX: usize = 100;

/// Put `event` at the head of the log; the oldest goes when there are more than LOG_MAX.
fn logged(log: &mut std::collections::VecDeque<(Event, Instant)>, event: Event, now: Instant) {
    log.push_front((event, now));
    log.truncate(LOG_MAX);
}

/// The action `n` could not be done, the desktop says after it was logged: its row says so.
fn failed(log: &mut std::collections::VecDeque<(Event, Instant)>, n: u64) {
    for (event, _) in log.iter_mut() {
        if let Event::Did(a) = event
            && a.n == n
            && !a.is_failed()
        {
            a.failed.insert(0, n);
        }
    }
}

/// The order in which the sessions are looked at for news: the one on screen first, the others as they are.
fn look_order(dirs: &[&PathBuf], current: Option<&PathBuf>) -> Vec<usize> {
    let mut order: Vec<usize> = (0..dirs.len()).collect();
    order.sort_by_key(|&i| Some(dirs[i]) != current);
    order
}

/// A row of the log for `event`: the sign for its kind, what was done (and that it failed), and to what or
/// with what.
fn row_of(event: &Event) -> (char, String, String) {
    const SCREEN: char = '\u{E7F4}';
    const MOUSE: char = '\u{E962}';
    const LETTERS: char = '\u{E8D2}';
    const KEYS: char = '\u{E765}';
    const PROGRAM: char = '\u{E756}';
    const WINDOW: char = '\u{E737}';
    let a = match event {
        Event::Began { desk, started } => return (SCREEN, if *started { W::RowSessionStarted } else { W::RowWatchStarted }.s().into(), desk.clone()),
        Event::Did(a) => a,
    };
    let (name, value) = a.text.split_once('\u{1f}').unwrap_or((a.text.as_str(), ""));
    let target = if name.is_empty() { a.x.zip(a.y).map(|(x, y)| format!("({x}, {y})")).unwrap_or_default() } else { format!("\"{}\"", short(name, 30)) };
    let (sign, what, detail) = match a.kind.as_str() {
        "click" => (MOUSE, W::RowClick.s(), target),
        "right_click" => (MOUSE, W::RowRightClick.s(), target),
        "double_click" => (MOUSE, W::RowDoubleClick.s(), target),
        "drag" => (MOUSE, W::RowDrag.s(), target),
        "scroll" => (MOUSE, W::RowScroll.s(), format!("{}{}", a.x.zip(a.y).map(|(x, y)| format!("({x}, {y}) ")).unwrap_or_default(), if a.text == "down" { W::Down } else { W::Up }.s())),
        "type" => (LETTERS, W::RowTyped.s(), format!("\"{}\"", short(&a.text, 40))),
        "set_value" => (LETTERS, W::RowTyped.s(), W::RowSetValue.with(&[("target", &target), ("value", &short(value, 40))])),
        "key" => (KEYS, W::RowKey.s(), a.text.clone()),
        "launch" => (PROGRAM, W::RowLaunch.s(), a.text.rsplit(['\\', '/']).next().unwrap_or(&a.text).to_string()),
        "window" => (WINDOW, W::RowWindow.s(), format!("{target} {}", window_op(value))),
        other => (MOUSE, other, target),
    };
    (sign, if a.is_failed() { W::RowFailed.with(&[("what", what)]) } else { what.to_string() }, detail)
}

/// What becomes of "not heard from since" (`lost`) as the guest of the session on screen beats or not: since
/// when it is not heard from, and whether it was just heard from again.
fn hearing(lost: Option<Instant>, beats: bool, now: Instant) -> (Option<Instant>, bool) {
    match (lost, beats) {
        (None, false) => (Some(now), false),
        (Some(_), true) => (None, true),
        _ => (lost, false),
    }
}

/// The settings of Claude Code (`~/.claude.json`) name a doppeldesk MCP server, for every project or for one.
fn claude_registered(json: &str) -> bool {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return false };
    let named = |servers: Option<&serde_json::Value>| {
        servers.and_then(|s| s.as_object()).is_some_and(|s| s.iter().any(|(name, how)| is_doppel(name) || how.get("command").and_then(|c| c.as_str()).is_some_and(is_doppel)))
    };
    named(v.get("mcpServers")) || v.get("projects").and_then(|p| p.as_object()).is_some_and(|p| p.values().any(|project| named(project.get("mcpServers"))))
}

/// The settings of Codex (`~/.codex/config.toml`) have a table of an MCP server that names doppeldesk, in its
/// name or in what it runs.
fn codex_registered(toml: &str) -> bool {
    let mut server = false;
    toml.lines().map(|line| uncommented(line).trim()).any(|line| {
        if let Some(table) = line.strip_prefix('[') {
            server = names_server(table);
        }
        server && is_doppel(line)
    })
}

/// Whether a TOML table's name (what follows its `[`) is a key under `mcp_servers`: that key first, bare or
/// in quotes, then a dot. (`["mcp_servers.x"]` is one key with a dot in it, not a server's table.)
fn names_server(table: &str) -> bool {
    let name = table.trim_start();
    let rest = match name.chars().next() {
        Some(quote @ ('"' | '\u{27}')) => name[1..].strip_prefix("mcp_servers").and_then(|rest| rest.strip_prefix(quote)),
        _ => name.strip_prefix("mcp_servers"),
    };
    rest.is_some_and(|rest| rest.trim_start().starts_with('.'))
}

/// A line of TOML without its comment: what follows a `#` that is not in a string ("basic", where a
/// backslash keeps the character after it, or 'literal'). Strings of several lines are not known here.
fn uncommented(line: &str) -> &str {
    let (mut inside, mut kept) = (None, false);
    for (i, c) in line.char_indices() {
        match (inside, c) {
            _ if kept => kept = false,
            (Some('"'), '\\') => kept = true,
            (Some(quote), c) if c == quote => inside = None,
            (None, '"' | '\u{27}') => inside = Some(c),
            (None, '#') => return &line[..i],
            _ => {}
        }
    }
    line
}

fn is_doppel(s: &str) -> bool {
    s.to_lowercase().contains("doppel")
}

/// The agents the empty screen lists, and whether each has doppeldesk registered: read from their settings,
/// of which nothing else is kept or shown.
fn known_agents() -> Vec<look::Known> {
    // Their settings are the person's own files, however big they have grown; past this they are not read.
    const SETTINGS_MAX: u64 = 64 << 20;
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let read = |file: &str| home.as_ref().and_then(|h| doppel_proto::read_capped(&h.join(file), SETTINGS_MAX).ok()).and_then(|raw| String::from_utf8(raw).ok());
    vec![
        look::Known { name: "Claude Code", colour: agent_style("claude-code").1, registered: read(".claude.json").is_some_and(|t| claude_registered(&t)) },
        look::Known { name: "Codex", colour: agent_style("codex").1, registered: read(".codex/config.toml").is_some_and(|t| codex_registered(&t)) },
    ]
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
        // Of the questions about what is under the pointer, only the one about where it is now, wherever the
        // older ones wait among the input.
        (Action::Hover { .. }, _) => {
            pending.retain(|waits| !matches!(waits, Action::Hover { .. }));
            pending.push(a);
        }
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

/// The mouse was taken from this window (another one came to the front) while a button was held on the
/// picture: that press is over. One that had not moved is no click any more (a release that comes here later,
/// after the other window let go of the mouse, clicks nothing); a drag that was passed on will not get its
/// release here, so it ends where it was last. True when one did.
fn capture_lost(s: &mut State) -> bool {
    let Some((_, at, _, _, Some(last))) = s.ctl.press.take() else { return false };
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

/// The person leaves control: the desktop is handed back to the agent with the next thing sent.
fn leave(ctl: &mut Ctl) {
    ctl.on = false;
    ctl.say.turn(false);
    ctl.pending.clear();
    let_go(ctl);
    ctl.problem = None;
}

/// The press that is held is one no more, and the mouse it took (`SetCapture`) is let go of with it: its
/// button may still be down, and until that came up this window would go on getting the mouse of a control
/// that is over.
fn let_go(ctl: &mut Ctl) {
    if ctl.press.take().is_some() {
        let _ = unsafe { ReleaseCapture() };
    }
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

/// Whether the session on screen (still among the sessions found) is kept though another one shows news: while
/// the person is in control of it, or while it showed something new in the last 5 s (`quiet_for`: since then).
fn stays(control: bool, quiet_for: Option<Duration>) -> bool {
    control || quiet_for.is_some_and(|t| t < Duration::from_secs(5))
}

/// A problem as the status line says it. Those from the agent desktop and from sending (`view::send_control`) are
/// English texts, shared with `doppel view`; this window says them in its own words (`text`). One that is not
/// known is shown as it is.
fn problem_text(p: &str) -> String {
    // A batch the agent desktop stopped at one of its inputs (doppel-guest `run_inputs`): every one before it went
    // through, so a batch stopped after its first says how many did (why that one failed says nothing was run);
    // one stopped at its first is said as why.
    if let Some((at, why)) = p.strip_prefix("input ").and_then(|r| r.split_once(", the rest skipped: ")) {
        return match at.strip_suffix(" failed").and_then(|a| a.split_once(" of ")).and_then(|(n, total)| Some((n.parse::<usize>().ok()?, total))) {
            Some((n, total)) if n > 1 => W::ProblemSomeWent.with(&[("done", &(n - 1).to_string()), ("total", total)]),
            _ => problem_text(why),
        };
    }
    const KNOWN: [(&str, W); 13] = [
        ("the viewer had already given up on it", W::ProblemGaveUp),
        ("that input was meant for an earlier session", W::ProblemEarlierSession),
        ("another viewer is in control", W::ProblemOtherViewer),
        ("your control of the agent desktop had ended", W::ProblemControlEnded),
        ("this viewer was given control already", W::ProblemNotReleased),
        ("the agent is stopping this session", W::ProblemStopping),
        ("input is run only from the viewer in control", W::ProblemNotInControl),
        ("expired before it could run", W::ProblemExpired),
        ("this session's helper is from an older doppeldesk", W::ProblemOldHelper),
        ("the agent desktop did not give this viewer control", W::ProblemNotGiven),
        ("some input got no answer", W::ProblemNoAnswer),
        ("could not write to the agent desktop's input file", W::ProblemNotWritten),
        ("an input too big to send was dropped", W::ProblemTooBig),
    ];
    match KNOWN.iter().find(|(en, _)| p.starts_with(en)) {
        // The system's own words for why the file could not be written come after the last ": ".
        Some((en, said)) if en.starts_with("could not write") => match p.rsplit_once("): ") {
            Some((_, why)) => format!("{}: {why}", said.s()),
            None => said.s().to_string(),
        },
        Some((_, said)) => said.s().to_string(),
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
    let mut changed = false;
    if now - s.last_beat >= Duration::from_secs(1) {
        s.last_beat = now;
        s.beat += 1;
        refresh(&mut s.sources, &s.local, true);
        // The session on screen is over (its folder is gone): the screen is empty again, until another shows.
        if s.shown.as_ref().is_some_and(|(_, d, _)| !s.sources.iter().any(|x| x.dir == *d)) {
            s.last = Some((s.agent.0.clone(), now));
            (s.shown, s.frame, s.lost, s.back) = (None, None, None, None);
            (s.from, s.to, s.ring, s.lock, s.action) = (None, None, None, None, None);
            s.log.clear();
            s.cam.clear(now);
            (s.front, s.under) = (0, None);
            close_sheet(s, false);
            s.mv.session(false, false, now);
            s.known = known_agents();
            changed = true;
        }
        // Still there, but its guest does not beat: the picture is the last one it sent. (A session that does
        // not name itself is of a helper from before the beat: never said to be lost.)
        if let Some((_, d, l)) = s.shown.as_ref().filter(|(_, _, l)| l.session != 0) {
            let (lost, back) = hearing(s.lost, beating(d, l.session), now);
            changed |= lost != s.lost;
            s.lost = lost;
            if back {
                s.back = Some(now);
            }
        }
        quiet = !s.ctl.on && s.shown.as_ref().is_none_or(|(_, d, l)| !s.sources.iter().any(|x| x.dir == *d) || !beating(d, l.session));
        if quiet {
            s.sources.sort_by_key(|x| asking(&x.dir));
        }
        ask(s, hwnd, now);
    }
    // Stay on the session shown while it is alive; otherwise take whichever has news.
    let current = s.shown.as_ref().map(|(_, d, _)| d.clone());
    // While the person is in control of it, it is never left for another one's news, however long it shows
    // nothing new: their clicks and keys must not lose their desktop (only when its folder is gone).
    // The one on screen is looked at first: with news in this look it is alive (`seen`), and no other is taken
    // before it. (Another one first, and then this one again, emptied its log and its pointer for a session the
    // person never saw.)
    for i in look_order(&s.sources.iter().map(|x| &x.dir).collect::<Vec<_>>(), current.as_ref()) {
        let current_alive = s.sources.iter().any(|x| Some(&x.dir) == current.as_ref() && stays(s.ctl.on, x.seen.map(|t| t.elapsed())));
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
        // Another session than the one on screen (or the same folder started again): its pointer, rings and last
        // action belong to the old one.
        let old = old.filter(|o| o.session == l.session);
        let began = s.shown.as_ref().is_none_or(|(_, d, shown)| *d != dir || shown.session != l.session);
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
            // The last picture of all of the desktop stays under those of a part of it (`State::under`).
            let was = s.frame.replace(f);
            match (&old, l.crop) {
                (None, _) | (_, None) => s.under = None,
                (Some(o), Some(_)) if o.crop.is_none() => s.under = was,
                _ => {}
            }
            s.sources[i].frame = l.key();
        }
        // News of it only now, with its picture read: a frame that is announced and cannot be read does not
        // keep the session on screen "alive" while another one shows what it does.
        s.sources[i].seen = Some(now);
        // The log is of the session on screen: it begins anew with another one (only now, when that one's
        // picture is taken: one that is refused leaves the screen and the log as they were).
        let mut late = false;
        if began {
            // Only now: while the other session's picture could not be read yet, the one on screen was as it
            // is (its pointer, its last action, whether it is heard from).
            (s.from, s.to, s.ring, s.lock, s.action) = (None, None, None, None, None);
            (s.lost, s.back) = (None, None);
            close_sheet(s, false);
            s.cam.clear(now);
            // The window in front when its picture first comes was there already: it did not come to the
            // front now, and is not gone in on in place of what the agent just did.
            s.front = cam::front(&l.windows).map_or(0, |w| w.id);
            s.log.clear();
            let age = std::fs::metadata(dir.join(AGENT_NAME)).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
            let (started, at) = began_at(age, now);
            logged(&mut s.log, Event::Began { desk: desk(&name, &l).replace(" · ", " "), started }, at);
            // Said in a toast when it opened just now (not one this window comes to late).
            let fresh = started && now.saturating_duration_since(at) < Duration::from_secs(5);
            s.mv.session(true, fresh, now);
            late = !fresh;
        }
        if let Some(a) = &l.action
            && old.as_ref().and_then(|o| o.action.as_ref()).is_none_or(|o| o.n != a.n)
        {
            if let (Some(x), Some(y)) = (a.x, a.y) {
                s.from = s.to.map(|_| pointer_now(s, now)); // the first action: appear there, no glide from a corner
                s.to = Some((x as f64, y as f64));
                s.glide_start = now;
                if !late && (a.kind.contains("click") || a.kind == "set_value") {
                    // When the pointer is there: after its way, or at once where nothing moves.
                    let there = now + if s.from.is_some() && !mv::still() { GLIDE } else { Duration::ZERO };
                    s.ring = Some(((x as f64, y as f64), there));
                    s.lock = Some((a.rect, (x as f64, y as f64), there));
                }
            }
            // What it had done when this window came to its session (one that did not start just now) was
            // some time ago, and when is not known: the pointer is where it went, the status line says it
            // without a time, and it is no row of the log, which begins with this window's coming.
            s.action = Some((a.clone(), (!late).then_some(now)));
            if !late {
                logged(&mut s.log, Event::Did(a.clone()), now);
            }
        }
        // What the desktop could not do: said after the action, and still with those after it.
        if let Some(a) = &l.action {
            for n in a.failed.iter().take(doppel_proto::FAILED_KEPT) {
                failed(&mut s.log, *n);
                if let Some((mine, _)) = s.action.as_mut().filter(|(mine, _)| mine.n == *n && !mine.is_failed()) {
                    mine.failed.insert(0, *n);
                }
            }
        }
        // The camera: what the agent did just now, and the window that came to the front. Not what it had
        // done before this window showed its session: that was some time ago.
        s.cam.set_desk(l.screen_width, l.screen_height, now);
        let unit = s.frame.as_ref().map_or(0.0, |f| unit(hwnd, desk_size(&l, f)));
        if let Some((a, _)) = s.action.as_ref().filter(|(_, t)| *t == Some(now)) {
            let point = a.x.zip(a.y).map(|(x, y)| (x as f64, y as f64));
            let act = match a.kind.as_str() {
                // Typed: where the pointer went last is where it is written, in the control it went to.
                "type" => cam::Act { writing: true, at: s.to, rect: s.lock.filter(|(_, at, _)| Some(*at) == s.to).and_then(|(r, _, _)| r).map(cam::part_of), window: None },
                "set_value" => cam::Act { writing: true, at: point.or(s.to), rect: a.rect.map(cam::part_of), window: None },
                _ => cam::Act { writing: false, at: point, rect: None, window: a.x.zip(a.y).and_then(|p| cam::window_at(&l.windows, p)).map(|w| (w.id, cam::part_of(w.rect))) },
            };
            s.cam.acted(act, unit, now);
        }
        let ahead = cam::front(&l.windows).map(|w| (w.id, cam::part_of(w.rect)));
        if let Some((id, r)) = ahead.filter(|(id, _)| *id != s.front) {
            s.cam.front_changed(id, r, unit, now);
        }
        s.front = ahead.map_or(0, |(id, _)| id);
        s.shown = Some((name, dir, l));
        changed = true;
    }
    changed |= control_tick(s);
    show_shape(s, hwnd);
    // The camera stays where it is while the person is in control or the session is not heard from; what it
    // looks at is asked of the guest as soon as that is another part.
    s.cam.freeze(s.ctl.on || s.lost.is_some(), now);
    s.cam.tick(now);
    if s.shown.as_ref().and_then(|_| s.cam.wanted(now)) != s.asked {
        ask(s, hwnd, now);
    }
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
    // The bar of a control that just began goes away by itself.
    let bar = control_bar(&s.ctl, now);
    // (What is as it was drawn is kept in every tick, also in one that draws anyway: what goes away in a
    // later tick is seen to go.)
    let bar_changed = std::mem::replace(&mut s.ctl.bar, bar) != bar;
    // The toast is there or gone at once where nothing moves: drawn anew when its time is over.
    let toast = s.mv.toast.filter(|t| now.saturating_duration_since(*t) < TOAST_STAYS).is_some();
    let toast_changed = std::mem::replace(&mut s.toasted, toast) != toast;
    let changed = changed || outlined || bar_changed || toast_changed;
    settle(s, now);
    // What goes on and on, drawn with this timer: the ring that turns and the light that comes and goes
    // while the session is not heard from, the ring from the dot of an agent at work. (The screen that waits
    // for a session is still once its parts have come.)
    let turning = s.lost.is_some() || (!mv::still() && s.shown.is_some() && s.mv.status.get().word == W::Working.s());
    // Once a second, what says how long ago something was: the last action, the session that is heard from
    // again, the one that ended.
    // (Told by the whole seconds each is old, not by where in a second a tick falls: a late tick skips none.)
    // (Each row of the log says its own: the seconds of all of them together change when those of one do.)
    let aged = (
        ages(
            [
                s.action.as_ref().and_then(|(_, t)| *t),
                s.back.filter(|t| t.elapsed() < BACK_SAID + Duration::from_secs(1)),
                s.last.as_ref().filter(|_| s.shown.is_none()).map(|(_, t)| *t),
            ],
            now,
        ),
        s.log.iter().map(|(_, t)| now.saturating_duration_since(*t).as_secs()).sum(),
    );
    let said = std::mem::replace(&mut s.aged, aged) != aged;
    // What was on its way at the last tick and is no more has come to its end: drawn there once, whenever
    // this tick came.
    let moving = in_motion(s, now);
    let ended = s.moved.replace(moving) && !moving;
    changed || turning || said || moving || ended
}

/// How many whole seconds ago each of `times` was at `now`.
fn ages(times: [Option<Instant>; 3], now: Instant) -> [Option<u64>; 3] {
    times.map(|t| t.map(|t| now.saturating_duration_since(t).as_secs()))
}

/// Tell the guest of every session what this window wants to be sent: pictures as large as the picture's
/// room, and of the session on screen only the part the camera looks at (`Camera::wanted`).
fn ask(s: &mut State, hwnd: HWND, now: Instant) {
    let room = layout(client(hwnd), scale(hwnd)).room;
    let shown = s.shown.as_ref().map(|(_, d, _)| d.clone());
    s.asked = shown.as_ref().and_then(|_| s.cam.wanted(now));
    for src in &s.sources {
        let crop = s.asked.filter(|_| Some(&src.dir) == shown.as_ref());
        let v = View { beat: s.beat, viewer: s.viewer, width: (room.right - room.left).max(64) as u32, height: (room.bottom - room.top).max(64) as u32, jpeg: true, crop };
        crate::view::beat_into(&src.dir, true, s.viewer, &encode_view(&v));
    }
}

/// The size of the agent desktop a session's pictures are of; where its guest does not say (one from before
/// it did), the picture's own.
fn desk_size(live: &Live, f: &Frame) -> (i32, i32) {
    let fit = |v: u32| v.min(i32::MAX as u32) as i32;
    if live.screen_width > 0 && live.screen_height > 0 { (fit(live.screen_width), fit(live.screen_height)) } else { (f.w, f.h) }
}

/// How many pixels of an agent desktop of the size `desk` one unit of a 96 DPI window shows, the whole
/// desktop in the picture's place: the camera's measure for room round what it goes in on.
fn unit(hwnd: HWND, desk: (i32, i32)) -> f64 {
    let k = scale(hwnd);
    let pr = picture_rect(layout(client(hwnd), k).room, desk);
    if pr.right > pr.left { desk.0 as f64 * k as f64 / (pr.right - pr.left) as f64 } else { 0.0 }
}

/// The part of the agent desktop a frame's picture shows (x, y, w, h): all of it, or the part the guest says it
/// cut out (`Live::crop`), as far as that is on the desktop (the file is the agent desktop's: nothing in it is
/// taken as it comes). A part with nothing on the desktop: all of it. `desk`: the desktop's size
/// (`desk_size`: the picture's own for a guest from before it told the screen's).
fn part_shown(live: &Live, desk: (i32, i32)) -> [i32; 4] {
    let all = [0, 0, desk.0, desk.1];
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

/// The session on screen as one number, for "is that still the one this was drawn for": its folder and its
/// id together. Two desktops may tell the same id (what a mailbox's files say is not trusted), and a button
/// drawn for the one must not act on the other. 0: none shows.
fn shown_id(shown: &Option<(String, PathBuf, Live)>) -> u64 {
    use std::hash::{Hash, Hasher};
    shown.as_ref().map_or(0, |(_, dir, l)| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (dir, l.session).hash(&mut h);
        h.finish() | 1
    })
}

/// Where the picture on screen is and what it shows, for a point the person presses: what the last paint drew
/// (`drawn`), when that was of the session that is shown now (`session`). Never the frame that came since and
/// is not painted yet: it may show another part of the desktop, and the person pressed what they saw.
fn seen(drawn: Option<Pictured>, session: Option<u64>) -> Option<Mapping> {
    drawn.filter(|d| Some(d.2) == session).map(|(pr, part, _)| (pr, part))
}

/// The picture on screen, for a new press or a turn of the wheel.
fn seen_now(s: &State) -> Option<Mapping> {
    seen(s.pictured.get(), s.shown.is_some().then(|| shown_id(&s.shown)))
}

/// Window pixels -> agent desktop pixels, on the picture on screen only.
fn to_agent(s: &State, x: i32, y: i32) -> Option<(i32, i32)> {
    let (pr, part) = seen_now(s)?;
    on_picture(pr, part, x, y, false).filter(|_| on_card(pr, s.corner.get(), x, y))
}

/// Whether the pixel (x, y) of the picture's place `pr` is of the picture: not in a corner beyond its rounding
/// (`radius`), where the window's ground shows and nothing of the agent desktop is seen.
fn on_card(pr: RECT, radius: f32, x: i32, y: i32) -> bool {
    let (left, top, right, bottom) = (pr.left as f32, pr.top as f32, pr.right as f32, pr.bottom as f32);
    let radius = radius.clamp(0.0, ((right - left) / 2.0).min((bottom - top) / 2.0).max(0.0));
    // The pixel's middle, and the point nearest to it of the picture less its rounding all round: in a corner
    // that is the middle of the corner's circle.
    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
    let (cx, cy) = (px.clamp(left + radius, right - radius), py.clamp(top + radius, bottom - radius));
    (px - cx).powi(2) + (py - cy).powi(2) <= radius * radius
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

/// Ctrl+], or the header's button: take control of the session on screen, or hand it back.
fn toggle_control(s: &mut State) {
    if s.ctl.on {
        leave(&mut s.ctl);
    } else if s.shown.as_ref().is_some_and(|(_, _, l)| l.session != 0) && s.frame.is_some() {
        // Only a session on screen that names itself (older helpers do not check where input goes).
        s.ctl.on = true;
        s.ctl.say.turn(true);
        s.ctl.problem = None;
        s.ctl.pending_for = s.shown.as_ref().map(|(_, d, l)| (d.clone(), l.session));
        s.ctl.since = Some(Instant::now());
    } else {
        s.ctl.problem = Some(W::NoScreenToControl.s().into());
    }
    // The camera stops with the key, not with the next tick: a paint between the two would show it farther on.
    s.cam.freeze(s.ctl.on || s.lost.is_some(), Instant::now());
}

/// Keyboard and mouse messages: Ctrl+] toggles control; in control, everything becomes input for the agent desktop.
/// True when the message was used (not passed on, so alt+f4 closes the agent's window, not this one).
fn input(s: &mut State, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> bool {
    let (ctrl, shift, alt) = (held(VK_CONTROL), held(VK_SHIFT), held(VK_MENU));
    if (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN) && wp.0 == 0xDD && ctrl {
        toggle_control(s);
        return true;
    }
    // The settings sheet is closed with Esc; while it is open the wheel turns nothing under it.
    if s.sheet.is_some() && (msg == WM_MOUSEWHEEL || (msg == WM_KEYDOWN && wp.0 == 0x1B)) {
        if msg == WM_KEYDOWN {
            close_sheet(s, false); // a key: at once
        }
        return true;
    }
    let point = || ((lp.0 & 0xFFFF) as u16 as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as u16 as i16 as i32);
    if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDBLCLK | WM_MBUTTONDBLCLK) {
        let (x, y) = point();
        let session = shown_id(&s.shown);
        let pressed = button_pressed(&s.buttons.borrow(), session, x, y);
        let on_button = pressed.is_some();
        let on_sheet = matches!(pressed, Some(Pressed::More | Pressed::Camera | Pressed::Tile(_) | Pressed::Sheet));
        // A press anywhere but in the sheet or on its button closes the sheet, and does nothing else: the
        // button it is on (the header's, "done", the switch) is not pressed.
        if s.sheet.is_some() && !on_sheet {
            close_sheet(s, true);
            return true;
        }
        // A button as it was drawn. Only a press of the left mouse button presses it (the second press of a
        // double click does not: one double click is one turn, not there and back); whichever button was
        // pressed on it, that is not a press on the picture under it.
        match pressed {
            Some(Pressed::Control(take)) if msg == WM_LBUTTONDOWN && control_pressed(take, s.ctl.on, s.ctl.say.acked) => toggle_control(s),
            Some(Pressed::Follow(on)) if msg == WM_LBUTTONDOWN => s.cam.set_follow(on, Instant::now()),
            Some(Pressed::More) if msg == WM_LBUTTONDOWN => {
                if s.sheet.is_some() {
                    close_sheet(s, true);
                } else {
                    (s.sheet, s.mv.gone) = (Some(tiles_of(&s.wic, &s.backdrop)), None);
                    s.mv.sheet.set(true, Instant::now(), true);
                }
            }
            Some(Pressed::Camera) if msg == WM_LBUTTONDOWN => set_camera(s, hwnd, !s.camera),
            Some(Pressed::Tile(i)) if msg == WM_LBUTTONDOWN => {
                s.mv.pressed = Some((i, Instant::now()));
                pick(s, hwnd, i);
            }
            // "Done" without taking control: the person dealt with it some other way, or has nothing to do.
            Some(Pressed::Done(shown)) if msg == WM_LBUTTONDOWN && asked(s).is_some() => {
                // The button was drawn for one request of one session. Look again now: when that is no longer what
                // the session asks, nothing is answered and the window is drawn anew with what it does ask.
                let here = s.shown.as_ref().map(|(_, d, l)| (d.clone(), l.session));
                let fresh = here.as_ref().and_then(|(d, session)| read_hold(d, *session));
                if s.ctl.hold_of == here && done_answers(Some(&shown), fresh.as_ref()) {
                    s.ctl.say.release = true;
                    s.ctl.pending_for = here;
                } else {
                    (s.ctl.hold, s.ctl.hold_of, s.ctl.hold_read) = (fresh, here, Some(Instant::now()));
                    unsafe { let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, false); }
                }
            }
            _ => {}
        }
        if on_button {
            return true;
        }
    }
    if !s.ctl.on {
        // Watching: the wheel over the picture zooms, a double click goes between all of the desktop and
        // following the agent. (In control both are the agent desktop's.)
        let Some((pr, _)) = seen_now(s) else { return false };
        let corner = s.corner.get();
        let on = |x: i32, y: i32| x >= pr.left && x < pr.right && y >= pr.top && y < pr.bottom && on_card(pr, corner, x, y);
        match msg {
            WM_MOUSEWHEEL => {
                let mut p = POINT { x: point().0, y: point().1 };
                let _ = unsafe { ScreenToClient(hwnd, &mut p) };
                if !on(p.x, p.y) {
                    return false;
                }
                let notches = wheel_notches(&mut s.turned, ((wp.0 >> 16) & 0xFFFF) as u16 as i16 as i32);
                let at = ((p.x - pr.left) as f64 / (pr.right - pr.left) as f64, (p.y - pr.top) as f64 / (pr.bottom - pr.top) as f64);
                s.cam.wheel(at, notches, Instant::now());
                return true;
            }
            WM_LBUTTONDBLCLK if on(point().0, point().1) => {
                // A camera that is turned off only goes back out: it follows nothing.
                let now = Instant::now();
                if s.camera || s.cam.zoom(now) > cam::ZOOMED {
                    let (front, unit) = front_unit(s, hwnd);
                    s.cam.toggle(front, unit, now);
                }
                return true;
            }
            _ => return false,
        }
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
        // A character the IME composed comes as WM_IME_CHAR when the key that ends the composition (Enter, an
        // arrow, a space) is handled; left to DefWindowProc it would come back as a WM_CHAR posted behind that key
        // (measured 2026-11-29: "가" then Enter reached the agent desktop as Enter then "가"). Sent as it comes.
        WM_CHAR | WM_IME_CHAR => {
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
            // Another button during a drag that is being passed on is not a new press, wherever it is: the
            // drag goes on, and ends with its own button.
            if matches!(s.ctl.press, Some((.., Some(_)))) {
                return true;
            }
            // A minimized window's button: bring it back (there is no taskbar on the agent desktop). The button
            // as it was drawn, while the guest has confirmed this window's control (the same as its input).
            let session = shown_id(&s.shown);
            let pressed = chip_pressed(&s.chips.borrow(), session, s.ctl.on && s.ctl.say.acked, x, y).map(|c| c.cloned());
            if let Some(chip) = pressed {
                // Only a first press: the second of a double click would be on the button that moved there
                // when the first brought its window back.
                if let (Some(c), WM_LBUTTONDOWN) = (chip, msg) {
                    ctl(s, Action::Window { window: c.title, hwnd: Some(c.hwnd), owner: Some(c.owner), op: doppel_proto::WindowOp::Restore, rect: None });
                }
                let_go(&mut s.ctl);
                s.ctl.clicked = None;
                return true;
            }
            let again = matches!(msg, WM_LBUTTONDBLCLK | WM_RBUTTONDBLCLK | WM_MBUTTONDBLCLK);
            let on = seen_now(s);
            let second = again && second_press(s.ctl.clicked.take(), button, on);
            s.ctl.clicked = None;
            if let Some(at) = to_agent(s, x, y) {
                s.ctl.press = Some((button, at, (x, y), second, None));
                s.ctl.grip = pointer_shape(Some(at), s.ctl.say.over);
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
            // The pointer rests where the last button was let go, over what the press left there: asked anew
            // (no move comes to ask it), after what was just sent.
            if wp.0 & ANY_BUTTON == 0 {
                s.ctl.hover = None;
                hover(s, x, y);
            }
            true
        }
        WM_MOUSEMOVE => {
            // A left press that has moved is passed on while it moves, so that a window dragged by its title bar
            // or border follows the pointer. Only a move with that button down is of the press.
            let Some((Button::Left, at, (x0, y0), _, passed)) = s.ctl.press else {
                // With no button down at all: one pressed outside the picture and held is no pointer at rest.
                if s.ctl.press.is_none() && wp.0 & ANY_BUTTON == 0 {
                    let (x, y) = point();
                    hover(s, x, y);
                }
                return false;
            };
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
        s.ctl.problem = Some(W::BackToWatching.s().into());
    }
    if s.ctl.pending_for != here {
        s.ctl.say.release = false; // the session to hand back to is not the one on screen any more
    }
    if !s.ctl.on {
        s.ctl.pending.clear();
        // Nothing half done is carried into the next control (of this session or another): a part of a wheel
        // notch, half a character, a click waiting for its second press, a button still held down (its
        // release would be a click at the place it was pressed, on whatever is controlled by then).
        (s.ctl.wheel, s.ctl.high, s.ctl.clicked, s.ctl.hover) = (0, None, None, None);
        let_go(&mut s.ctl);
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
    // The bar that says where input goes shows its time from when the guest confirmed the control, however
    // long that took.
    if s.ctl.on && s.ctl.say.acked && !before.1 {
        s.ctl.since = Some(Instant::now());
    }
    if s.ctl.on && s.ctl.problem.is_some() {
        // An input failed or got no answer: what came after it would land somewhere unexpected. Control is lost,
        // not handed back: the guest notices the silence.
        s.ctl.on = false;
        s.ctl.say.clear();
        s.ctl.pending.clear();
        let_go(&mut s.ctl);
    }
    before != (s.ctl.on, s.ctl.say.acked, s.ctl.problem.clone())
}

fn pointer_now(s: &State, now: Instant) -> (f64, f64) {
    let Some(to) = s.to else { return s.from.unwrap_or((0.0, 0.0)) };
    let Some(from) = s.from else { return to };
    // Slow, fast, slow, as what moves across a screen; there at once where nothing moves.
    let e = mv::IN_OUT.at(mv::share(s.glide_start, now, GLIDE.as_millis() as u64)) as f64;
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
        Some(Frame::new(w as i32, h as i32, bgra))
    }
}

/// The picture's place in the window: in the middle of its room (`Layout::room`), with the shape of the agent
/// desktop (`desk`, its size).
fn picture_rect(room: RECT, desk: (i32, i32)) -> RECT {
    let f = Frame { w: desk.0.max(1), h: desk.1.max(1), bgra: Vec::new(), n: 0 };
    // Never less than nothing: a window too small for its header and status line has no room for the picture.
    let (aw, ah) = ((room.right - room.left).max(0) as f64, (room.bottom - room.top).max(0) as f64);
    let k = (aw / f.w as f64).min(ah / f.h as f64);
    // At least a pixel each way where there is room at all: a picture much wider than high (a part of the
    // desktop one pixel high) would round to nothing, and then it has no place and no point of it can be clicked.
    let least = if aw >= 1.0 && ah >= 1.0 { 1 } else { 0 };
    let (w, h) = (((f.w as f64 * k) as i32).max(least).min(aw as i32), ((f.h as f64 * k) as i32).max(least).min(ah as i32));
    let (x, y) = (room.left + (aw as i32 - w) / 2, room.top + (ah as i32 - h) / 2);
    RECT { left: x, top: y, right: x + w, bottom: y + h }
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

/// What was done to a window, in the viewer's words.
fn window_op(op: &str) -> &str {
    match op {
        "restore" => W::OpRestore.s(),
        "minimize" => W::OpMinimize.s(),
        "maximize" => W::OpMaximize.s(),
        "front" => W::OpFront.s(),
        "close" => W::OpClose.s(),
        "move" => W::OpMove.s(),
        other => other,
    }
}

fn ago(d: Duration) -> String {
    match d.as_secs() {
        0 => W::AgoNow.s().into(),
        s if s < 60 => W::AgoSecs.with(&[("n", &s.to_string())]),
        s => W::AgoMins.with(&[("n", &(s / 60).to_string())]),
    }
}

fn short(s: &str, n: usize) -> String {
    let one: String = s.replace(['\r'], "").replace('\n', " ⏎ ").replace('\t', " ⇥ ");
    let cut: String = one.chars().take(n).collect();
    if cut.chars().count() < one.chars().count() { format!("{cut}…") } else { cut }
}

/// The status line's words for an action, for the person watching.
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
        "click" => W::DescClick.with(&[("target", &target)]),
        "right_click" => W::DescRightClick.with(&[("target", &target)]),
        "double_click" => W::DescDoubleClick.with(&[("target", &target)]),
        "type" => W::DescType.with(&[("text", &short(&a.text, 40))]),
        "key" => W::DescKey.with(&[("key", &a.text)]),
        "scroll" => W::DescScroll.with(&[("way", if a.text == "down" { W::Down } else { W::Up }.s())]),
        "drag" => W::DescDrag.with(&[("target", &target)]),
        "launch" => W::DescLaunch.with(&[("program", a.text.rsplit(['\\', '/']).next().unwrap_or(&a.text))]),
        "set_value" => W::DescSetValue.with(&[("target", &target), ("value", &short(value, 40))]),
        "window" => W::DescWindow.with(&[("target", &target), ("op", window_op(value))]),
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
    fn the_pointer_has_sizing_arrows_where_the_guest_says_a_border_is() {
        let over = |x, y, part| Some(doppel_proto::Over { at: [x, y], part });
        // Left and right borders, top and bottom, the corners two by two; anything else is the arrow.
        let shapes: Vec<Shape> = (10..=17).map(Shape::of).collect();
        use Shape::*;
        assert_eq!(shapes, [WestEast, WestEast, NorthSouth, NorthwestSoutheast, NortheastSouthwest, NorthSouth, NortheastSouthwest, NorthwestSoutheast]);
        for part in [0, 1, 2, 8, 9, 18, 20, -1] {
            assert_eq!(Shape::of(part), Arrow, "{part}");
        }
        assert!(Arrow.cursor().is_none() && WestEast.cursor().is_some());
        // The guest's answer counts while the pointer is still near the point it is about.
        assert_eq!(pointer_shape(Some((500, 300)), over(500, 300, 11)), WestEast);
        assert_eq!(pointer_shape(Some((500, 308)), over(500, 300, 11)), WestEast);
        assert_eq!(pointer_shape(Some((500, 309)), over(500, 300, 11)), Arrow, "the pointer has gone on");
        assert_eq!(pointer_shape(Some((i32::MAX, 0)), over(i32::MIN, 0, 11)), Arrow);
        assert_eq!(pointer_shape(None, over(500, 300, 11)), Arrow, "not over the picture any more");
        assert_eq!(pointer_shape(Some((500, 300)), None), Arrow, "not answered yet");
        assert_eq!(pointer_shape(Some((500, 300)), over(500, 300, 2)), Arrow, "a title bar");
        // While the left button is held: the shape it went down with; with another button, the arrow.
        assert_eq!(pressed_shape(Button::Left, NorthSouth), NorthSouth);
        assert_eq!(pressed_shape(Button::Left, Arrow), Arrow);
        assert_eq!((pressed_shape(Button::Right, WestEast), pressed_shape(Button::Middle, WestEast)), (Arrow, Arrow));
        // Of the questions that wait to be sent, only the one about where the pointer is now.
        let mut pending = vec![];
        for a in [Action::Hover { x: 1, y: 1 }, Action::Hover { x: 2, y: 2 }, Action::Scroll { x: 2, y: 2, dy: 1 }, Action::Hover { x: 3, y: 3 }] {
            queue(&mut pending, a);
        }
        assert_eq!(pending, [Action::Scroll { x: 2, y: 2, dy: 1 }, Action::Hover { x: 3, y: 3 }]);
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
        let thin = picture_rect(RECT { left: 0, top: 0, right: 800, bottom: 600 }, (1280, 1));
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
        assert_eq!(part_shown(&live(None), (1920, 1200)), [0, 0, 1920, 1200]);
        assert_eq!(part_shown(&live(Some([100, 100, 400, 300])), (1920, 1200)), [100, 100, 400, 300]);
        // What the file says is cut to the desktop; a part with nothing on it is all of the desktop.
        assert_eq!(part_shown(&live(Some([1800, 1100, 400, 300])), (1920, 1200)), [1800, 1100, 120, 100]);
        assert_eq!(part_shown(&live(Some([5000, 0, 10, 10])), (1920, 1200)), [0, 0, 1920, 1200]);
        assert_eq!(part_shown(&live(Some([0, 0, -5, i32::MIN])), (1920, 1200)), [0, 0, 1920, 1200]);
        // The middle of a 400 x 300 picture of the part at (100, 100) is (300, 250) on the desktop, not the
        // middle of the desktop.
        let pr = RECT { left: 0, top: 0, right: 800, bottom: 600 };
        assert_eq!(on_picture(pr, [100, 100, 400, 300], 400, 300, false), Some((300, 250)));
        assert_eq!(on_picture(pr, [100, 100, 400, 300], 0, 0, false), Some((100, 100)));
        assert_eq!(on_picture(pr, [100, 100, 400, 300], 9000, 9000, true), Some((499, 399)), "never past the part that shows");
    }

    #[test]
    fn a_press_is_judged_by_the_buttons_that_were_drawn() {
        let room = RECT { left: 0, top: 0, right: 640, bottom: 400 };
        let told = |ws: &[(u64, &str)]| ws.iter().map(|&(hwnd, t)| doppel_proto::Minimized { hwnd, title: t.into(), pid: hwnd as u32 + 1, began: hwnd * 10 }).collect::<Vec<_>>();
        let list = chips(room, 1.0, &told(&[(11, "A"), (22, "B"), (33, "C"), (44, "D")]));
        // Each button carries its own window's handle, in order, as many as fit.
        assert_eq!(list.iter().map(|c| (c.hwnd, c.title.as_str())).collect::<Vec<_>>(), [(11, "A"), (22, "B"), (33, "C")]);
        assert_eq!(list.iter().map(|c| c.at).collect::<Vec<_>>(), chip_rects(room, 1.0, 3));
        let long = "x".repeat(500);
        assert!(chips(room, 1.0, &told(&[(1, long.as_str())]))[0].title.chars().count() == doppel_proto::MINIMIZED_TITLE);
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
        let room = RECT { left: 0, top: 0, right: 640, bottom: 400 };
        let r = chip_rects(room, 1.0, 8);
        assert_eq!(r.len(), 3, "three of 200 fit in 640");
        assert!(r.iter().all(|c| c.bottom <= room.bottom && c.top >= 0 && c.right <= room.right));
        assert!(r.windows(2).all(|p| p[0].right < p[1].left));
        assert!(chip_rects(room, 1.0, 0).is_empty() && chip_rects(RECT::default(), 1.0, 3).is_empty());
        // On a screen at 150 % they are half as big again, so fewer fit.
        assert_eq!(chip_rects(room, 1.5, 8).len(), 2);
        assert_eq!(chip_rects(room, 1.5, 8)[0], RECT { left: 9, top: 349, right: 309, bottom: 391 });
    }

    #[test]
    fn the_picture_has_no_place_in_a_window_without_room() {
        let f = Frame { w: 1920, h: 1080, bgra: Vec::new(), n: 0 };
        // Minimized (no client area at all), and lower than its header and status line.
        for area in [RECT::default(), RECT { left: 0, top: 0, right: 400, bottom: 30 }, RECT { left: 0, top: 0, right: 400, bottom: 100 }] {
            let r = picture_rect(layout(area, 1.0).room, (f.w, f.h));
            assert!(r.right == r.left && r.bottom == r.top, "{area:?}: {r:?}");
        }
        let r = picture_rect(RECT { left: 0, top: 0, right: 960, bottom: 540 }, (f.w, f.h));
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
            let ko = problem_text(en);
            assert!(!ko.is_ascii() && !ko.contains("viewer") && !ko.contains("control"), "{en} -> {ko}");
        }
        assert_eq!(problem_text("could not write to the agent desktop's input file (ctl.json): 지정된 경로를 찾을 수 없습니다. (os error 3)"),
                   "에이전트 화면에 입력을 보내지 못함: 지정된 경로를 찾을 수 없습니다. (os error 3)");
        // A batch the agent desktop stopped at one of its inputs: those before it went through (doppel-guest
        // run_inputs), so a batch stopped after the first says so, not why (which says nothing was run); one
        // stopped at its first is said as why.
        assert_eq!(problem_text("input 2 of 4 failed, the rest skipped: the viewer had already given up on it (the agent desktop was busy)"),
                   "입력 4개 중 앞의 1개만 실행됨, 나머지는 안 됨");
        assert_eq!(problem_text("input 1 of 3 failed, the rest skipped: expired before it could run (the agent desktop was busy); nothing was done"),
                   "에이전트 화면이 바빠서 입력이 실행되지 못함");
        assert_eq!(problem_text("input 1 of 3 failed, the rest skipped: the window did not answer"), "the window did not answer");
        assert_eq!(problem_text("조작할 에이전트 화면이 아직 없음"), "조작할 에이전트 화면이 아직 없음");
        assert_eq!(problem_text("something new"), "something new");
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
        LastAction { n: 1, kind: kind.into(), x, y: x, rect: None, text: text.into(), failed: Vec::new() }
    }

    #[test]
    fn agents_get_their_own_colour_and_name() {
        assert_eq!(agent_style("claude-code"), ("Claude Code".to_string(), (217, 119, 87)));
        assert_eq!(agent_style("codex-mcp-client").0, "Codex");
        assert_eq!(agent_style("codex-mcp-client").1, (127, 119, 221));
        assert_eq!(agent_style("").0, "에이전트");
        // What a client calls itself is not trusted: line breaks are spaces, other control characters (a NUL would
        // end a notice's title there) and the marks that turn text around are left out.
        assert_eq!(agent_style("Demo\u{0}Beta").0, "DemoBeta");
        assert_eq!(agent_style("Demo\nAgent\u{7}").0, "Demo Agent");
        assert_eq!(agent_style("abc\u{202e}fed\u{2066}").0, "abcfed");
        // All of Unicode's Bidi_Control: U+061C, U+200E-200F, U+202A-202E, U+2066-2069.
        let turns: String = ['\u{61c}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}', '\u{202e}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}'].iter().map(|c| format!("{c}x")).collect();
        assert_eq!(agent_style(&turns).0, "x".repeat(12));
        assert_eq!(agent_style("\u{0}\u{1b} ").0, "에이전트");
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
    fn the_picture_keeps_its_aspect_in_the_middle_of_its_room() {
        let f = Frame { w: 1920, h: 1200, bgra: Vec::new(), n: 0 };
        // A window 1270 x 708: the room is 950 x 600 at (15, 59) (the log takes 290 at the right), and the width
        // is what limits the picture.
        let l = layout(RECT { left: 0, top: 0, right: 1270, bottom: 708 }, 1.0);
        let r = picture_rect(l.room, (f.w, f.h));
        assert_eq!((r.right - r.left, r.bottom - r.top), (950, 593));
        assert_eq!((r.left, r.top), (15, 59 + (600 - 593) / 2));
        assert!(r.top >= l.head.bottom && r.bottom <= l.foot.top);
    }

    #[test]
    fn a_corner_beyond_the_pictures_rounding_is_not_the_picture() {
        let pr = RECT { left: 100, top: 50, right: 300, bottom: 150 };
        // Square corners: every pixel of its place.
        assert!(on_card(pr, 0.0, 100, 50) && on_card(pr, 0.0, 299, 149));
        // Rounded by 10: the corner's own pixel and the one a pixel in and down are ground; further in, picture.
        for (x, y) in [(100, 50), (101, 51), (299, 50), (298, 51), (100, 149), (299, 149), (298, 148)] {
            assert!(!on_card(pr, 10.0, x, y), "({x}, {y})");
        }
        for (x, y) in [(103, 53), (296, 53), (103, 146), (296, 146), (100, 60), (110, 50), (299, 100), (200, 149), (200, 100)] {
            assert!(on_card(pr, 10.0, x, y), "({x}, {y})");
        }
        // A rounding larger than the picture is as large as fits; a picture of no size has no pixel.
        assert!(on_card(RECT { left: 0, top: 0, right: 8, bottom: 4 }, 100.0, 4, 2) && !on_card(RECT { left: 0, top: 0, right: 8, bottom: 4 }, 100.0, 0, 0));
    }

    #[test]
    fn an_action_that_failed_says_so_and_the_session_on_screen_is_looked_at_first() {
        let now = Instant::now();
        let mut log = std::collections::VecDeque::new();
        for n in 1..=3 {
            logged(&mut log, Event::Did(LastAction { n, ..act("launch", None, "a.exe") }), now);
        }
        failed(&mut log, 2);
        failed(&mut log, 2);
        failed(&mut log, 9); // no row of it: nothing
        assert_eq!(log.iter().map(|(e, _)| row_of(e).1).collect::<Vec<_>>(), ["실행", "실행 실패", "실행"]);
        // An action that tells of one before it that failed is not one that failed.
        logged(&mut log, Event::Did(LastAction { n: 4, failed: vec![2], ..act("key", None, "a") }), now);
        assert_eq!(row_of(&log[0].0).1, "키");
        // A scroll says where.
        let scroll = LastAction { y: Some(200), ..act("scroll", Some(100), "down") };
        assert_eq!(row_of(&Event::Did(scroll)).2, "(100, 200) 아래로");
        assert_eq!(row_of(&Event::Did(act("scroll", None, "up"))).2, "위로");

        let (a, b, c) = (PathBuf::from("a"), PathBuf::from("b"), PathBuf::from("c"));
        assert_eq!(look_order(&[&a, &b, &c], Some(&c)), [2, 0, 1]);
        assert_eq!(look_order(&[&a, &b, &c], None), [0, 1, 2]);
        assert_eq!(look_order(&[&a, &b], Some(&c)), [0, 1]);
        assert!(look_order(&[], Some(&c)).is_empty());
    }

    #[test]
    fn what_was_drawn_for_one_desktop_is_not_of_another_with_the_same_session_number() {
        let live = Live { session: 7, ..Default::default() };
        let (a, b) = (Some(("a".to_string(), PathBuf::from("a"), live.clone())), Some(("b".to_string(), PathBuf::from("b"), live.clone())));
        assert_ne!(shown_id(&a), shown_id(&b));
        assert_eq!(shown_id(&a), shown_id(&Some(("another name".to_string(), PathBuf::from("a"), live.clone()))));
        assert_ne!(shown_id(&a), shown_id(&Some(("a".to_string(), PathBuf::from("a"), Live { session: 8, ..live }))));
        assert!(shown_id(&a) != 0 && shown_id(&None) == 0);
        // A button and a picture drawn for the one are nothing of the other.
        let drawn = Buttons { session: shown_id(&a), control: Some(RECT { left: 0, top: 0, right: 10, bottom: 10 }), ..Default::default() };
        assert_eq!(button_pressed(&drawn, shown_id(&a), 5, 5), Some(Pressed::Control(true)));
        assert_eq!(button_pressed(&drawn, shown_id(&b), 5, 5), Some(Pressed::Nothing));
        let pictured = Some((RECT { left: 0, top: 0, right: 10, bottom: 10 }, [0, 0, 10, 10], shown_id(&a)));
        assert!(seen(pictured, Some(shown_id(&a))).is_some() && seen(pictured, Some(shown_id(&b))).is_none());
    }

    #[test]
    fn a_button_turns_the_control_only_as_it_said() {
        // "Take": only while this window only watches.
        assert!(control_pressed(true, false, false));
        assert!(!control_pressed(true, true, false) && !control_pressed(true, true, true));
        // "Hand back": only while its control is confirmed, not one that is only asked for (again).
        assert!(control_pressed(false, true, true));
        assert!(!control_pressed(false, true, false) && !control_pressed(false, false, false));
    }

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
    fn what_says_how_long_ago_is_drawn_anew_with_each_whole_second() {
        let t = Instant::now();
        let at = |ms| ages([Some(t), None, None], t + Duration::from_millis(ms));
        // Two ticks in one second say the same; a tick that comes late, a second on, says another.
        assert_eq!(at(1001), at(1034));
        assert_ne!(at(2998), at(3051));
        assert_eq!(at(3051)[0], Some(3));
    }

    #[test]
    fn a_press_on_a_button_is_judged_by_what_was_drawn() {
        let r = |left, top| RECT { left, top, right: left + 100, bottom: top + 30 };
        let asked = doppel_proto::Hold { person: false, reason: Some("sign in".into()), since_ms: 5 };
        let drawn = Buttons { session: 7, follow: None, all: None, more: None, sheet: None, held: false, control: Some(r(1000, 7)), back: Some(r(700, 70)), done: Some((r(400, 200), asked.clone())) };
        assert_eq!(button_pressed(&drawn, 7, 1000, 7), Some(Pressed::Control(true)));
        assert_eq!(button_pressed(&drawn, 7, 1099, 36), Some(Pressed::Control(true)));
        assert_eq!(button_pressed(&drawn, 7, 1100, 36), None, "beside it");
        // "Back to watching" in the bar is the same as the header's button; the rest of the bar only covers
        // the picture: a press there does nothing, and is not a press on the picture.
        assert_eq!(button_pressed(&drawn, 7, 750, 80), Some(Pressed::Control(false)), "it only hands back");
        // Drawn while this window had control: the header's button hands back too.
        let held = Buttons { session: 7, held: true, control: Some(r(1000, 7)), ..Default::default() };
        assert_eq!(button_pressed(&held, 7, 1000, 7), Some(Pressed::Control(false)));
        // The bar that says where input goes is drawn round "back": a press on the rest of it is on the picture.
        assert_eq!(button_pressed(&drawn, 7, 699, 80), None);
        assert_eq!(button_pressed(&drawn, 7, 320, 80), None);
        // "Done" carries the request it was drawn for.
        assert_eq!(button_pressed(&drawn, 7, 450, 210), Some(Pressed::Done(asked)));
        // Drawn for another session than the one on screen now: a press on any of them does nothing.
        for (x, y) in [(1000, 7), (750, 80), (450, 210)] {
            assert_eq!(button_pressed(&drawn, 8, x, y), Some(Pressed::Nothing));
        }
        assert_eq!(button_pressed(&Buttons::default(), 0, 5, 5), None);
        // The camera's switch: its two sides.
        // The settings sheet lies over what is under it: a press in it is its camera row, one of its tiles,
        // or the sheet itself, never the button or the bar it covers; beside it, what is there.
        let more = RECT { left: 1116, top: 7, right: 1148, bottom: 37 };
        let sheet = look::sheet_rects(RECT { left: 0, top: 0, right: 1160, bottom: 44 }, more, 1.0, 2);
        let drawn = Buttons { session: 7, more: Some(more), sheet: Some(sheet), control: Some(r(1100, 50)), ..Default::default() };
        assert_eq!(button_pressed(&drawn, 7, 1130, 20), Some(Pressed::More));
        assert_eq!(button_pressed(&drawn, 7, sheet.camera.left + 5, sheet.camera.top + 5), Some(Pressed::Camera));
        assert_eq!(button_pressed(&drawn, 7, 1105, 55), Some(Pressed::Sheet), "the control button drawn under the sheet is not pressed");
        for (i, t) in sheet.tiles.iter().enumerate() {
            assert_eq!(button_pressed(&drawn, 7, t.left, t.top), Some(Pressed::Tile(i)));
            assert_eq!(button_pressed(&drawn, 7, t.right - 1, t.bottom - 1), Some(Pressed::Tile(i)));
        }
        assert_eq!(button_pressed(&drawn, 7, sheet.tiles[0].right + 2, sheet.tiles[0].top + 5), Some(Pressed::Sheet), "between two tiles");
        assert_eq!(button_pressed(&drawn, 7, sheet.at.left - 1, sheet.at.top + 50), None);
        // Drawn for another session: nothing of it is pressed.
        assert_eq!(button_pressed(&drawn, 8, sheet.tiles[3].left + 5, sheet.tiles[3].top + 5), Some(Pressed::Nothing));
        // Without the sheet, what was under it is pressed again.
        let closed = Buttons { sheet: None, ..drawn };
        assert_eq!(button_pressed(&closed, 7, 1105, 55), Some(Pressed::Control(true)));
        assert_eq!(button_pressed(&closed, 7, sheet.tiles[5].left + 5, sheet.tiles[5].top + 5), None);
        let drawn = Buttons { session: 7, follow: Some(r(800, 7)), all: Some(r(900, 7)), ..Default::default() };
        assert_eq!((button_pressed(&drawn, 7, 850, 20), button_pressed(&drawn, 7, 950, 20)), (Some(Pressed::Follow(true)), Some(Pressed::Follow(false))));
        assert_eq!(button_pressed(&drawn, 8, 850, 20), Some(Pressed::Nothing));
    }

    #[test]
    fn the_log_says_what_was_done_newest_first() {
        let row = |kind: &str, x: Option<i32>, text: &str| {
            let (_, what, detail) = row_of(&Event::Did(act(kind, x, text)));
            format!("{what} | {detail}")
        };
        assert_eq!(row("click", Some(10), ""), "클릭 | (10, 10)");
        assert_eq!(row("double_click", Some(10), "Save"), "더블클릭 | \"Save\"");
        assert_eq!(row("type", None, "hi\nthere"), "입력 | \"hi ⏎ there\"");
        assert_eq!(row("set_value", Some(1), "Field\u{1f}값"), "입력 | \"Field\" 칸에 \"값\"");
        assert_eq!(row("key", None, "ctrl+s"), "키 | ctrl+s");
        assert_eq!(row("scroll", Some(1), "down"), "스크롤 | (1, 1) 아래로");
        assert_eq!(row("launch", None, r"C:\Program Files\Edge\msedge.exe"), "실행 | msedge.exe");
        assert_eq!(row("window", None, "메모\u{1f}minimize"), "창 | \"메모\" 최소화");
        assert_eq!(row("something new", Some(3), ""), "something new | (3, 3)");
        // The first row of a session: when it started, or (that is not known) when this window began to show it.
        let began = |started| row_of(&Event::Began { desk: "숨은 데스크탑 1280×800".into(), started });
        assert_eq!((began(true).1.as_str(), began(true).2.as_str()), ("세션 시작", "숨은 데스크탑 1280×800"));
        assert_eq!(began(false).1, "보기 시작");
        let now = Instant::now() + Duration::from_secs(3600);
        assert_eq!(began_at(Some(Duration::from_secs(90)), now), (true, now - Duration::from_secs(90)));
        assert_eq!(began_at(None, now), (false, now));
        // Longer ago than this computer's clock goes back: as if not known.
        assert_eq!(began_at(Some(Duration::from_secs(u64::MAX / 4)), now), (false, now));
        // Kinds of one sort share a sign; a click and typing do not.
        assert_eq!(row_of(&Event::Did(act("click", None, ""))).0, row_of(&Event::Did(act("drag", None, ""))).0);
        assert_ne!(row_of(&Event::Did(act("click", None, ""))).0, row_of(&Event::Did(act("type", None, "a"))).0);

        // The newest is at the head, and no more than LOG_MAX are kept.
        let (mut log, now) = (std::collections::VecDeque::new(), Instant::now());
        for n in 0..LOG_MAX as u64 + 5 {
            logged(&mut log, Event::Did(LastAction { n, ..act("key", None, "a") }), now);
        }
        assert_eq!(log.len(), LOG_MAX);
        assert!(matches!(&log[0].0, Event::Did(a) if a.n == LOG_MAX as u64 + 4));
        assert!(matches!(&log[LOG_MAX - 1].0, Event::Did(a) if a.n == 5));
    }

    #[test]
    fn a_session_is_lost_while_its_guest_does_not_beat() {
        let (t0, t1) = (Instant::now(), Instant::now() + Duration::from_secs(3));
        // Heard from all along: nothing to say.
        assert_eq!(hearing(None, true, t1), (None, false));
        // It stops beating: lost since then, and still since then while it stays silent.
        assert_eq!(hearing(None, false, t0), (Some(t0), false));
        assert_eq!(hearing(Some(t0), false, t1), (Some(t0), false));
        // It beats again: back, once.
        assert_eq!(hearing(Some(t0), true, t1), (None, true));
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

    #[test]
    fn agents_are_registered_when_their_settings_name_doppeldesk() {
        // Claude Code: for every project, or for one; by the server's name or by what it runs.
        assert!(claude_registered(r#"{"mcpServers":{"doppeldesk":{"command":"x.exe","args":["mcp"]}}}"#));
        assert!(claude_registered(r#"{"mcpServers":{"desk":{"command":"C:\\Programs\\doppeldesk\\doppel.exe"}}}"#));
        assert!(claude_registered(r#"{"projects":{"C:/a":{"mcpServers":{}},"C:/b":{"mcpServers":{"Doppeldesk":{}}}}}"#));
        assert!(!claude_registered(r#"{"mcpServers":{"other":{"command":"other.exe"}},"note":"doppeldesk"}"#));
        assert!(!claude_registered("{}") && !claude_registered("not json") && !claude_registered(r#"{"mcpServers":7}"#));
        // Codex: a table of an MCP server, by its name or by a line in it.
        assert!(codex_registered("model = \"x\"\n[mcp_servers.doppeldesk]\ncommand = \"doppel.exe\"\n"));
        assert!(codex_registered("[mcp_servers.desk]\nargs = [\"mcp\"]\ncommand = 'C:\\p\\doppel.exe'\n[other]\n"));
        assert!(!codex_registered("# doppeldesk\nnote = \"doppeldesk\"\n[mcp_servers.other]\ncommand = \"o.exe\"\n[notes]\nx = \"doppel\"\n"));
        assert!(!codex_registered("[mcp_servers.other]\n# command = \"doppel.exe\"\n") && !codex_registered(""));
        // A comment after a value is not what the table says; a table's name may be in quotes.
        assert!(!codex_registered("[mcp_servers.other]\ncommand = \"other.exe\" # replaces doppeldesk\n"));
        assert!(codex_registered("[\"mcp_servers\".doppeldesk]\ncommand = \"d.exe\"\n"));
        assert!(codex_registered("[ mcp_servers . 'desk' ] # one\ncommand = \"C:\\\\p\\\\doppel.exe\" # two\n"));
        assert!(!codex_registered("[\"not mcp_servers\".doppeldesk]\ncommand = \"doppel.exe\"\n"));
        // One key with a dot in it is not a table under mcp_servers; nor is a longer name, or an array of tables.
        assert!(!codex_registered("[\"mcp_servers.doppeldesk\"]\ncommand = \"other.exe\"\n"));
        assert!(!codex_registered("[mcp_servers_old.doppeldesk]\nx = 1\n") && !codex_registered("[[mcp_servers.doppeldesk]]\nx = 1\n"));
        assert!(names_server("'mcp_servers' . desk]") && names_server("mcp_servers.a.env]") && !names_server("mcp_servers]"));
        assert_eq!(uncommented("a = 'x # y' # z"), "a = 'x # y' ");
        assert_eq!(uncommented("a = \"q\\\" # r\" # s"), "a = \"q\\\" # r\" ");
        assert_eq!((uncommented("# all"), uncommented("no = 1")), ("", "no = 1"));
    }
}
