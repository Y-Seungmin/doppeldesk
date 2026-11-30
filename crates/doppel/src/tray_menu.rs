//! The tray's menu, drawn by doppeldesk itself in the viewer's dark look (Windows has no documented way to make a
//! popup menu dark). Like `TrackPopupMenu` it runs its own message loop and returns what was chosen. It opens where
//! `CalculatePopupWindowPosition` puts it (inside the work area of the monitor it opens on, flipped where there is no
//! room), at that monitor's DPI; the arrow keys, Enter and Escape work it, and it closes when another window is
//! activated (a click anywhere else). Its window text lists the items, one per line, for tests and screen readers.

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{BeginPaint, ClientToScreen, EndPaint, InvalidateRect, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE, VK_UP};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_DROPSHADOW, CalculatePopupWindowPosition, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA,
    GetForegroundWindow, GetMessageW, GetWindowLongPtrW, HWND_TOPMOST, MSG, PostQuitMessage, RegisterClassW, SWP_SHOWWINDOW, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, TPM_LEFTALIGN, TPM_TOPALIGN, TPM_WORKAREA, TranslateMessage, WM_ACTIVATE, WM_CANCELMODE, WM_CLOSE,
    WM_GETTEXT, WM_GETTEXTLENGTH, WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_QUIT, WNDCLASSW, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::watch_draw::{Canvas, Font, Rgb};
use crate::watch_look::{BODY, DIM, EDGE, FG, MUT, SMALL, WIN2, mix};

/// One line of the menu.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// A small heading over the lines after it ("Sessions").
    Heading(String),
    /// A session: its dot's colour, the agent's name, what it is doing, and on the right when it last acted.
    Session { id: usize, dot: Rgb, name: String, sub: String, when: String },
    /// A thin line between groups.
    Line,
    /// A command: a glyph of Segoe Fluent Icons in the icon column (or a check mark when `check`), its text,
    /// a value on the right (the language chosen), and the items of a smaller menu it opens instead of being chosen.
    Cmd { id: usize, icon: Option<char>, text: String, check: bool, value: String, more: Vec<Item>, on: bool },
}

impl Item {
    pub fn cmd(id: usize, icon: Option<char>, text: &str) -> Item {
        Item::Cmd { id, icon, text: text.into(), check: false, value: String::new(), more: Vec::new(), on: true }
    }

    /// A command with a check mark when `yes`.
    pub fn checked(self, yes: bool) -> Item {
        match self {
            Item::Cmd { id, icon, text, value, more, on, .. } => Item::Cmd { id, icon, text, check: yes, value, more, on },
            other => other,
        }
    }

    /// A command that is shown greyed and cannot be chosen.
    pub fn off(self) -> Item {
        match self {
            Item::Cmd { id, icon, text, check, value, more, .. } => Item::Cmd { id, icon, text, check, value, more, on: false },
            other => other,
        }
    }

    fn selectable(&self) -> bool {
        matches!(self, Item::Session { .. } | Item::Cmd { on: true, .. })
    }

    /// Its height in pixels of a 96 DPI screen.
    fn height(&self) -> f32 {
        match self {
            Item::Heading(_) => 24.0,
            Item::Session { .. } => 44.0,
            Item::Line => 9.0,
            Item::Cmd { .. } => 28.0,
        }
    }

    /// The item as one line of the window's text: what kind it is, then its words.
    fn said(&self) -> String {
        match self {
            Item::Heading(t) => format!("heading\t{t}"),
            Item::Session { name, sub, when, .. } => format!("session\t{name} · {sub} · {when}"),
            Item::Line => "line".into(),
            Item::Cmd { text, check, value, on, .. } => {
                format!("{}{}\t{text}{}", if *on { "command" } else { "off" }, if *check { " checked" } else { "" }, if value.is_empty() { String::new() } else { format!(" · {value}") })
            }
        }
    }
}

/// How the menu was left: an item chosen, given up with Escape or Left (a smaller menu goes back to the one it
/// came from), or closed by a click somewhere else.
#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    Chosen(usize),
    Back,
    Away,
}

/// Glyphs of Segoe Fluent Icons (also in Segoe MDL2 Assets).
pub const EYE: char = '\u{E890}';
pub const DOWNLOAD: char = '\u{E896}';
const CHECK: char = '\u{E73E}';
const CHEVRON: char = '\u{E76C}';

const PAD: f32 = 5.0; // around all the items
const ICON_X: f32 = 12.0; // where the 16 px icon column begins, from the item's left
const TEXT_X: f32 = 36.0;
const RIGHT: f32 = 12.0; // room after the value or the chevron
const MIN_W: f32 = 236.0;
const MAX_W: f32 = 420.0;
const BG: Rgb = WIN2;
/// The pointer left the window (asked for with TrackMouseEvent).
const WM_MOUSELEAVE: u32 = 0x02A3;

struct Menu {
    items: Vec<Item>,
    /// Each item's place in the window, in its pixels.
    places: Vec<RECT>,
    hot: Option<usize>,
    end: Option<End>,
    canvas: Canvas,
    k: f32,
    /// A smaller menu of this one is open: its activation does not close this one.
    child: bool,
    sub: bool,
}

/// Show the menu at `at` (screen pixels: where the icon was clicked) and wait until it is left. The id of what was
/// chosen, if anything.
pub fn show(at: POINT, items: Vec<Item>) -> Option<usize> {
    match open(RECT { left: at.x, top: at.y, right: at.x, bottom: at.y }, items, false) {
        End::Chosen(id) => Some(id),
        _ => None,
    }
}

fn class() -> PCWSTR {
    static DONE: std::sync::Once = std::sync::Once::new();
    let name = w!("DoppeldeskMenu");
    DONE.call_once(|| unsafe {
        let Ok(instance) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSW { style: CS_DROPSHADOW, lpfnWndProc: Some(wndproc), hInstance: instance.into(), lpszClassName: name, ..Default::default() };
        RegisterClassW(&wc);
    });
    name
}

/// Each item's place, the whole size, and the width that fits the widest line: in pixels for scale `k`.
fn places(c: &Canvas, items: &[Item], k: f32) -> (Vec<RECT>, SIZE) {
    let px = |v: f32| (v * k).round() as i32;
    let mut wide = MIN_W * k;
    for item in items {
        let need = match item {
            Item::Heading(t) => ICON_X * k + c.width(t, SMALL) as f32,
            Item::Session { name, sub, when, .. } => TEXT_X * k + (c.width(name, BODY).max(c.width(sub, SMALL)) + c.width(when, SMALL)) as f32 + (16.0 + RIGHT) * k,
            Item::Line => 0.0,
            Item::Cmd { text, value, more, .. } => {
                let right = if more.is_empty() { 0.0 } else { 16.0 * k } + if value.is_empty() { 0.0 } else { c.width(value, SMALL) as f32 + 8.0 * k };
                TEXT_X * k + c.width(text, BODY) as f32 + 24.0 * k + right + RIGHT * k
            }
        };
        wide = wide.max(need + 2.0 * PAD * k);
    }
    let wide = wide.min(MAX_W * k).round() as i32;
    let mut y = px(PAD);
    let out = items
        .iter()
        .map(|item| {
            let r = RECT { left: px(PAD), top: y, right: wide - px(PAD), bottom: y + px(item.height()) };
            y = r.bottom;
            r
        })
        .collect();
    (out, SIZE { cx: wide, cy: y + px(PAD) })
}

/// Open a menu next to `anchor` (screen pixels) and run it until it is left.
fn open(anchor: RECT, items: Vec<Item>, sub: bool) -> End {
    unsafe {
        let Ok(canvas) = Canvas::new() else { return End::Away };
        let instance = GetModuleHandleW(None).ok();
        let Ok(hwnd) = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, class(), w!("doppeldesk"), WS_POPUP, anchor.right, anchor.top, 1, 1, None, None, instance.map(Into::into), None) else {
            return End::Away;
        };
        // Laid out at the DPI of the monitor the window opens on.
        let k = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
        let mut menu = Box::new(Menu { items, places: Vec::new(), hot: None, end: None, canvas, k, child: false, sub });
        menu.canvas.scale = k;
        let (places, size) = places(&menu.canvas, &menu.items, k);
        menu.places = places;
        if sub {
            menu.hot = menu.items.iter().position(Item::selectable);
        }
        let menu = Box::into_raw(menu);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, menu as isize);
        // Round corners and a quiet edge where Windows 11 draws them (Windows 10 ignores both).
        let round = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as _, size_of_val(&round) as u32);
        let edge = COLORREF(EDGE.0 as u32 | (EDGE.1 as u32) << 8 | (EDGE.2 as u32) << 16);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &edge as *const _ as _, size_of_val(&edge) as u32);
        // Beside the anchor (a smaller menu: right of its item, kept off it), inside the work area.
        let mut place = RECT::default();
        let point = if sub { POINT { x: anchor.right, y: anchor.top } } else { POINT { x: anchor.left, y: anchor.top } };
        let exclude = sub.then_some(anchor);
        if CalculatePopupWindowPosition(&point, &size, (TPM_LEFTALIGN | TPM_TOPALIGN | TPM_WORKAREA).0, exclude.as_ref().map(|r| r as *const RECT), &mut place).is_err() {
            place = RECT { left: point.x, top: point.y, right: point.x + size.cx, bottom: point.y + size.cy };
        }
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), place.left, place.top, size.cx, size.cy, SWP_SHOWWINDOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
        let mut msg = MSG::default();
        let end = loop {
            if let Some(end) = (*menu).end {
                break end;
            }
            if !GetMessageW(&mut msg, None, 0, 0).as_bool() {
                PostQuitMessage(msg.wParam.0 as i32); // for the loop outside this one
                break End::Away;
            }
            if msg.message == WM_QUIT {
                break End::Away;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        };
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        let _ = DestroyWindow(hwnd);
        drop(Box::from_raw(menu));
        end
    }
}

/// The selectable item under a point of the window.
fn hit(menu: &Menu, x: i32, y: i32) -> Option<usize> {
    menu.places.iter().position(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom).filter(|&i| menu.items[i].selectable())
}

/// The next selectable item from `from`, down (`step` 1) or up (-1), round the ends.
fn next(items: &[Item], from: Option<usize>, step: isize) -> Option<usize> {
    let n = items.len() as isize;
    let start = from.map_or(if step > 0 { -1 } else { n }, |i| i as isize);
    (1..=n).map(|d| (start + d * step).rem_euclid(n) as usize).find(|&i| items[i].selectable())
}

/// Choose item `i`: a smaller menu opens; anything else ends the menu with its id.
fn choose(hwnd: HWND, menu: *mut Menu, i: usize) {
    unsafe {
        let m = &mut *menu;
        match &m.items[i] {
            Item::Session { id, .. } => m.end = Some(End::Chosen(*id)),
            Item::Cmd { id, more, on: true, .. } if more.is_empty() => m.end = Some(End::Chosen(*id)),
            Item::Cmd { more, on: true, .. } => {
                let mut anchor = m.places[i];
                let mut corner = POINT { x: anchor.left, y: anchor.top };
                let _ = ClientToScreen(hwnd, &mut corner);
                anchor = RECT { left: corner.x, top: corner.y, right: corner.x + anchor.right - anchor.left, bottom: corner.y + anchor.bottom - anchor.top };
                let more = more.clone();
                m.child = true;
                let end = open(anchor, more, true);
                let m = &mut *menu;
                m.child = false;
                match end {
                    End::Chosen(id) => m.end = Some(End::Chosen(id)),
                    // Clicked back onto this menu: it stays.
                    End::Away if GetForegroundWindow() != hwnd => m.end = Some(End::Away),
                    _ => {
                        let _ = SetForegroundWindow(hwnd);
                        let _ = SetFocus(Some(hwnd));
                    }
                }
            }
            _ => {}
        }
    }
}

fn paint(hwnd: HWND, m: &mut Menu) {
    let (w, h) = m.places.last().map_or((0, 0), |r| (r.right + r.left, r.bottom + r.left));
    if !m.canvas.begin(hwnd, w, h, m.k) {
        return;
    }
    draw(&m.canvas, &m.items, &m.places, m.hot, m.k);
    if let Err(true) = m.canvas.end() {
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

/// The menu's items in their places, `hot` lit, at scale `k`.
fn draw(c: &Canvas, items: &[Item], places: &[RECT], hot: Option<usize>, k: f32) {
    let px = |v: f32| (v * k).round() as i32;
    c.clear(BG);
    for (i, (item, r)) in items.iter().zip(places).enumerate() {
        let r = *r;
        let on = matches!(item, Item::Cmd { on: false, .. }).then_some(DIM).unwrap_or(FG);
        if hot == Some(i) {
            c.fill_round(r, 4.0 * k, mix(BG, FG, 0.08), 1.0);
        }
        let icon_at = RECT { left: r.left + px(ICON_X), top: r.top, right: r.left + px(ICON_X + 16.0), bottom: r.bottom };
        let text_x = r.left + px(TEXT_X);
        match item {
            Item::Heading(t) => c.text(RECT { left: r.left + px(ICON_X - 4.0), top: r.top + px(4.0), ..r }, t, SMALL, DIM, false),
            Item::Line => c.fill(RECT { left: r.left + px(4.0), top: r.top + px(4.0), right: r.right - px(4.0), bottom: r.top + px(4.0) + 1.max(px(1.0)) }, mix(BG, FG, 0.12), 1.0),
            Item::Session { dot, name, sub, when, .. } => {
                c.disc(((icon_at.left + icon_at.right) as f32 / 2.0, (r.top + r.bottom) as f32 / 2.0), 3.5 * k, *dot, 1.0);
                let when_w = c.width(when, SMALL);
                let right = r.right - px(RIGHT);
                c.text(RECT { left: right - when_w, right, ..r }, when, SMALL, MUT, false);
                let room = right - when_w - px(8.0);
                let mid = (r.top + r.bottom) / 2;
                c.text(RECT { left: text_x, top: mid - px(19.0), right: room, bottom: mid + px(1.0) }, name, BODY, FG, false);
                c.text(RECT { left: text_x, top: mid, right: room, bottom: mid + px(17.0) }, sub, SMALL, MUT, false);
            }
            Item::Cmd { icon, text, check, value, more, .. } => {
                let glyph = if *check { Some(CHECK) } else { *icon };
                if let Some(g) = glyph {
                    c.text(icon_at, &g.to_string(), Font::icon(13.0), if *check { FG } else { MUT }, true);
                }
                let mut right = r.right - px(RIGHT);
                if !more.is_empty() {
                    c.text(RECT { left: right - px(12.0), right, ..r }, &CHEVRON.to_string(), Font::icon(10.0), DIM, true);
                    right -= px(18.0);
                }
                if !value.is_empty() {
                    let vw = c.width(value, SMALL);
                    c.text(RECT { left: right - vw, right, ..r }, value, SMALL, MUT, false);
                    right -= vw + px(8.0);
                }
                c.text(RECT { left: text_x, right, ..r }, text, BODY, on, false);
            }
        }
    }
}

/// A picture of the menu as it would open (`hot` lit) at scale `k`, drawn without a window: width, height and
/// BGRA rows, top first (`tray::menu_preview`).
#[cfg(test)]
pub fn picture(items: &[Item], hot: Option<usize>, k: f32) -> Option<(u32, u32, Vec<u8>)> {
    let mut c = Canvas::new().ok()?;
    c.scale = k;
    let (places, size) = places(&c, items, k);
    let bitmap = c.begin_picture(size.cx as u32, size.cy as u32, k)?;
    draw(&c, items, &places, hot, k);
    c.picture_end(&bitmap)
}

/// The window's text: every item, one per line (`Item::said`).
fn said(items: &[Item]) -> Vec<u16> {
    items.iter().map(Item::said).collect::<Vec<_>>().join("\n").encode_utf16().collect()
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let menu = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Menu;
        if menu.is_null() {
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        let redraw = || {
            let _ = InvalidateRect(Some(hwnd), None, false);
        };
        let m = &mut *menu;
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(hwnd, &mut ps);
                paint(hwnd, m);
                let _ = EndPaint(hwnd, &ps);
            }
            WM_MOUSEMOVE => {
                let (x, y) = ((lp.0 & 0xffff) as i16 as i32, ((lp.0 >> 16) & 0xffff) as i16 as i32);
                let mut leave = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut leave);
                let hot = hit(m, x, y);
                if hot.is_some() && hot != m.hot {
                    m.hot = hot;
                    redraw();
                }
            }
            WM_MOUSELEAVE => {
                if m.hot.is_some() && !m.child {
                    m.hot = None;
                    redraw();
                }
            }
            WM_LBUTTONUP => {
                if let Some(i) = hit(m, (lp.0 & 0xffff) as i16 as i32, ((lp.0 >> 16) & 0xffff) as i16 as i32) {
                    m.hot = Some(i);
                    choose(hwnd, menu, i);
                    redraw();
                }
            }
            WM_KEYDOWN => {
                let key = wp.0 as u16;
                if key == VK_DOWN.0 || key == VK_UP.0 {
                    m.hot = next(&m.items, m.hot, if key == VK_DOWN.0 { 1 } else { -1 });
                    redraw();
                } else if key == VK_RETURN.0 || key == VK_SPACE.0 || (key == VK_RIGHT.0 && m.hot.is_some_and(|i| matches!(&m.items[i], Item::Cmd { more, .. } if !more.is_empty()))) {
                    if let Some(i) = m.hot {
                        choose(hwnd, menu, i);
                        redraw();
                    }
                } else if key == VK_ESCAPE.0 || (key == VK_LEFT.0 && m.sub) {
                    m.end = Some(End::Back);
                }
            }
            WM_ACTIVATE => {
                if wp.0 & 0xffff == 0 && !m.child && m.end.is_none() {
                    m.end = Some(End::Away);
                }
            }
            WM_CLOSE | WM_CANCELMODE => m.end = Some(End::Away),
            WM_GETTEXTLENGTH => return LRESULT(said(&m.items).len() as isize),
            WM_GETTEXT => {
                let text = said(&m.items);
                let room = wp.0;
                if room == 0 || lp.0 == 0 {
                    return LRESULT(0);
                }
                let n = text.len().min(room - 1);
                std::ptr::copy_nonoverlapping(text.as_ptr(), lp.0 as *mut u16, n);
                *(lp.0 as *mut u16).add(n) = 0;
                return LRESULT(n as isize);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keys_move_over_what_can_be_chosen_and_round_the_ends() {
        let mut off = Item::cmd(3, None, "c");
        if let Item::Cmd { on, .. } = &mut off {
            *on = false;
        }
        let items = vec![Item::Heading("h".into()), Item::cmd(1, None, "a"), Item::Line, off, Item::cmd(2, None, "b")];
        assert_eq!(next(&items, None, 1), Some(1));
        assert_eq!(next(&items, Some(1), 1), Some(4), "a line, a heading and an item that is off are passed over");
        assert_eq!(next(&items, Some(4), 1), Some(1));
        assert_eq!(next(&items, None, -1), Some(4));
        assert_eq!(next(&items, Some(1), -1), Some(4));
        assert_eq!(next(&[Item::Line], None, 1), None);
    }

    #[test]
    fn the_windows_text_lists_the_items() {
        let mut lang = Item::cmd(5, None, "Language");
        if let Item::Cmd { value, more, check, .. } = &mut lang {
            *value = "English".into();
            more.push(Item::cmd(6, None, "English"));
            *check = false;
        }
        let items = vec![
            Item::Heading("Sessions".into()),
            Item::Session { id: 100, dot: (1, 2, 3), name: "Codex".into(), sub: "Idle".into(), when: "3 min ago".into() },
            Item::Line,
            lang,
        ];
        assert_eq!(String::from_utf16(&said(&items)).unwrap(), "heading\tSessions\nsession\tCodex · Idle · 3 min ago\nline\ncommand\tLanguage · English");
    }
}
