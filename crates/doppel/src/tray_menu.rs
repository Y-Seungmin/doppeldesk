//! The tray's menu: a Win32 popup menu (TrackPopupMenu) whose items doppeldesk draws itself (owner-drawn) in the
//! viewer's dark look, on a dark background (MENUINFO `hbrBack`, for its submenu too). Windows does all the rest as
//! for any menu: where it opens on which monitor, the keys, closing on a click elsewhere, the submenu, and what a
//! screen reader reads: each item's name is given in an MSAAMENUINFO at the start of its item data, Microsoft's
//! documented way to name owner-drawn items; checks and greyed items are the menu's own states.

use std::cell::RefCell;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject, ExcludeClipRect, MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
use windows::Win32::UI::Accessibility::{MSAA_MENU_SIG, MSAAMENUINFO};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_SELECTED, ODT_MENU};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, HMENU, MENU_ITEM_FLAGS, MENUINFO, MF_CHECKED, MF_GRAYED, MF_OWNERDRAW, MF_POPUP, MF_SEPARATOR,
    MIM_APPLYTOSUBMENUS, MIM_BACKGROUND, PostMessageW, SetForegroundWindow, SetMenuInfo, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_NULL,
};
use windows::core::{PCWSTR, PWSTR};

use crate::watch_draw::{Canvas, Font, Rgb};
use crate::watch_look::{BODY, DIM, FG, MUT, SMALL, WIN2, mix};

/// One line of the menu.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// A small heading over the lines after it ("Sessions"): a separator to the menu (passed over by the keys).
    Heading(String),
    /// A session: its dot's colour, the agent's name, what it is doing, and on the right when it last acted.
    Session { id: usize, dot: Rgb, name: String, sub: String, when: String },
    /// A thin line between groups.
    Line,
    /// A command: a glyph of Segoe Fluent Icons in the icon column (or a check mark when `check`), its text,
    /// a value on the right (the language chosen), and the items of a submenu it opens instead of being chosen.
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

    /// Its height in pixels of a 96 DPI screen.
    fn height(&self) -> f32 {
        match self {
            Item::Heading(_) => 26.0,
            Item::Session { .. } => 44.0,
            Item::Line => 9.0,
            Item::Cmd { .. } => 28.0,
        }
    }

    /// What a screen reader reads for it (its check and greying are the menu's own states).
    fn name(&self) -> String {
        match self {
            Item::Heading(t) => t.clone(),
            Item::Session { name, sub, when, .. } if when.is_empty() => format!("{name}, {sub}"),
            Item::Session { name, sub, when, .. } => format!("{name}, {sub}, {when}"),
            Item::Line => String::new(),
            Item::Cmd { text, value, .. } if value.is_empty() => text.clone(),
            Item::Cmd { text, value, .. } => format!("{text}, {value}"),
        }
    }

    /// How it goes into the menu.
    fn flags(&self) -> MENU_ITEM_FLAGS {
        let none = MENU_ITEM_FLAGS(0);
        MF_OWNERDRAW
            | match self {
                Item::Heading(_) | Item::Line => MF_SEPARATOR,
                Item::Session { .. } => none,
                Item::Cmd { on, check, more, .. } => {
                    (if *on { none } else { MF_GRAYED }) | (if *check { MF_CHECKED } else { none }) | (if more.is_empty() { none } else { MF_POPUP })
                }
            }
    }
}

/// Glyphs of Segoe Fluent Icons (also in Segoe MDL2 Assets).
pub const EYE: char = '\u{E890}';
pub const DOWNLOAD: char = '\u{E896}';
const CHECK: char = '\u{E73E}';
const CHEVRON: char = '\u{E76C}';

const ICON_X: f32 = 14.0; // where the 16 px icon column begins, from the item's left
const TEXT_X: f32 = 38.0;
const RIGHT: f32 = 14.0; // room after the value or the chevron
const INSET: f32 = 4.0; // the lit line's distance from the menu's sides
const MIN_W: f32 = 228.0;
const MAX_W: f32 = 420.0;
const BG: Rgb = WIN2;

/// What each owner-drawn item's data points at: its name for screen readers first, as MSAAMENUINFO must be.
#[repr(C)]
struct Entry {
    msaa: MSAAMENUINFO,
    name: Vec<u16>,
    item: Item,
}

/// The menu while it is open: its items' data (kept until it closes), and what draws them at which scale. Each
/// entry is boxed: the menu holds its address, which must not move as the list grows.
#[allow(clippy::vec_box)]
struct Open {
    entries: Vec<Box<Entry>>,
    canvas: Canvas,
    k: f32,
}

thread_local! {
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
}

/// Append `items` to `menu` (a submenu made and filled the same way), keeping each item's data in `entries`.
#[allow(clippy::vec_box)]
fn fill(menu: HMENU, items: &[Item], entries: &mut Vec<Box<Entry>>) {
    for item in items {
        let mut name: Vec<u16> = item.name().encode_utf16().collect();
        let cch = name.len() as u32;
        name.push(0);
        let mut entry = Box::new(Entry { msaa: MSAAMENUINFO { dwMSAASignature: MSAA_MENU_SIG as u32, cchWText: cch, pszWText: PWSTR::null() }, name, item: item.clone() });
        entry.msaa.pszWText = PWSTR(entry.name.as_mut_ptr());
        let id = match item {
            Item::Cmd { more, .. } if !more.is_empty() => {
                let Ok(sub) = (unsafe { CreatePopupMenu() }) else { continue };
                fill(sub, more, entries);
                sub.0 as usize
            }
            Item::Session { id, .. } | Item::Cmd { id, .. } => *id,
            _ => 0,
        };
        // With MF_OWNERDRAW the last argument is the item's data (dwItemData), not a text.
        unsafe {
            let _ = AppendMenuW(menu, item.flags(), id, PCWSTR(&*entry as *const Entry as *const u16));
        }
        entries.push(entry);
    }
}

/// Show the menu at `at` (screen pixels: where the icon was clicked), owned by `owner` (which passes on
/// WM_MEASUREITEM and WM_DRAWITEM to `measure` and `draw`), and wait until it is left. The id chosen, if any.
pub fn show(owner: HWND, at: POINT, items: &[Item]) -> Option<usize> {
    // One at a time: asked again while one is open (the icon's message comes in its loop), its items' data, which it
    // still uses, must not be let go of.
    if OPEN.with_borrow(Option::is_some) {
        return None;
    }
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let mut entries = Vec::new();
        fill(menu, items, &mut entries);
        let brush = CreateSolidBrush(COLORREF(BG.0 as u32 | (BG.1 as u32) << 8 | (BG.2 as u32) << 16));
        let info = MENUINFO { cbSize: size_of::<MENUINFO>() as u32, fMask: MIM_BACKGROUND | MIM_APPLYTOSUBMENUS, hbrBack: brush, ..Default::default() };
        let _ = SetMenuInfo(menu, &info);
        // Laid out at the DPI of the monitor it opens on (the process is per-monitor aware).
        let (mut x, mut y) = (96u32, 96u32);
        let _ = GetDpiForMonitor(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), MDT_EFFECTIVE_DPI, &mut x, &mut y);
        let k = x.max(96) as f32 / 96.0;
        let chosen = match Canvas::new() {
            Ok(mut canvas) => {
                canvas.scale = k;
                OPEN.set(Some(Open { entries, canvas, k }));
                // Without this the menu stays open when the person clicks elsewhere.
                let _ = SetForegroundWindow(owner);
                let cmd = TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_RETURNCMD, at.x, at.y, Some(0), owner, None).0 as usize;
                let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));
                (cmd != 0).then_some(cmd)
            }
            Err(_) => None,
        };
        // The menu goes before its items' data: each item's dwItemData points into `entries`.
        let _ = DestroyMenu(menu); // and its submenu
        OPEN.set(None);
        let _ = DeleteObject(brush.into());
        chosen
    }
}

/// The data of an item of the menu that is open: only a pointer that one of its own entries has.
fn entry_of(open: &Open, data: usize) -> Option<&Entry> {
    open.entries.iter().map(|e| &**e).find(|e| *e as *const Entry as usize == data)
}

/// How wide `item` wants to be, in pixels for scale `k`.
fn width(c: &Canvas, item: &Item, k: f32) -> f32 {
    let need = match item {
        Item::Heading(t) => ICON_X * k + c.width(t, SMALL) as f32,
        Item::Session { name, sub, when, .. } => TEXT_X * k + (c.width(name, BODY).max(c.width(sub, SMALL)) + c.width(when, SMALL)) as f32 + (16.0 + RIGHT) * k,
        Item::Line => 0.0,
        Item::Cmd { text, value, more, .. } => {
            let right = if more.is_empty() { 0.0 } else { 16.0 * k } + if value.is_empty() { 0.0 } else { c.width(value, SMALL) as f32 + 8.0 * k };
            TEXT_X * k + c.width(text, BODY) as f32 + 24.0 * k + right + RIGHT * k
        }
    };
    need.clamp(MIN_W * k, MAX_W * k)
}

/// WM_MEASUREITEM from the menu's owner: true when it was one of this menu's items, measured.
pub fn measure(lp: LPARAM) -> bool {
    let Some(m) = (unsafe { (lp.0 as *mut MEASUREITEMSTRUCT).as_mut() }) else { return false };
    if m.CtlType != ODT_MENU {
        return false;
    }
    OPEN.with_borrow(|open| {
        let Some(open) = open else { return false };
        let Some(e) = entry_of(open, m.itemData) else { return false };
        m.itemWidth = width(&open.canvas, &e.item, open.k).round() as u32;
        m.itemHeight = (e.item.height() * open.k).round() as u32;
        true
    })
}

/// WM_DRAWITEM from the menu's owner: true when it was one of this menu's items, drawn.
pub fn draw(lp: LPARAM) -> bool {
    let Some(d) = (unsafe { (lp.0 as *const DRAWITEMSTRUCT).as_ref() }) else { return false };
    if d.CtlType != ODT_MENU {
        return false;
    }
    OPEN.with_borrow_mut(|open| {
        let Some(open) = open else { return false };
        let Some(e) = entry_of(open, d.itemData) else { return false };
        let (item, k, r) = (e.item.clone(), open.k, d.rcItem);
        let size = RECT { left: 0, top: 0, right: r.right - r.left, bottom: r.bottom - r.top };
        if open.canvas.begin_dc(d.hDC, r, k) {
            draw_item(&open.canvas, &item, size, (d.itemState.0 & ODS_SELECTED.0) != 0, k);
            let _ = open.canvas.end();
        }
        // A submenu's arrow is drawn by the menu after this, in the light theme's colour: ours is drawn already.
        if matches!(&item, Item::Cmd { more, .. } if !more.is_empty()) {
            unsafe {
                ExcludeClipRect(d.hDC, r.left, r.top, r.right, r.bottom);
            }
        }
        true
    })
}

/// One item in `r` (its own place, from its top-left corner), lit when `hot`, at scale `k`.
fn draw_item(c: &Canvas, item: &Item, r: RECT, hot: bool, k: f32) {
    let px = |v: f32| (v * k).round() as i32;
    c.fill(r, BG, 1.0);
    if hot && !matches!(item, Item::Heading(_) | Item::Line) {
        c.fill_round(RECT { left: r.left + px(INSET), right: r.right - px(INSET), ..r }, 4.0 * k, mix(BG, FG, 0.08), 1.0);
    }
    let on = if matches!(item, Item::Cmd { on: false, .. }) { DIM } else { FG };
    let icon_at = RECT { left: r.left + px(ICON_X), top: r.top, right: r.left + px(ICON_X + 16.0), bottom: r.bottom };
    let text_x = r.left + px(TEXT_X);
    match item {
        Item::Heading(t) => c.text(RECT { left: r.left + px(ICON_X), top: r.top + px(6.0), ..r }, t, SMALL, DIM, false),
        Item::Line => c.fill(RECT { left: r.left + px(INSET), top: r.top + px(4.0), right: r.right - px(INSET), bottom: r.top + px(4.0) + 1.max(px(1.0)) }, mix(BG, FG, 0.12), 1.0),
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

/// A picture of the items one under the other (`hot` lit), as wide as the widest, at scale `k`: width, height
/// and BGRA rows, top first (`tray::menu_preview`; the menu's own frame and margins are not in it).
#[cfg(test)]
pub fn picture(items: &[Item], hot: Option<usize>, k: f32) -> Option<(u32, u32, Vec<u8>)> {
    let mut c = Canvas::new().ok()?;
    c.scale = k;
    let w = items.iter().map(|i| width(&c, i, k)).fold(0.0f32, f32::max).round() as i32;
    let bitmap = c.begin_picture(w as u32, items.iter().map(|i| (i.height() * k).round() as u32).sum(), k)?;
    let mut y = 0;
    for (n, item) in items.iter().enumerate() {
        let bottom = y + (item.height() * k).round() as i32;
        draw_item(&c, item, RECT { left: 0, top: y, right: w, bottom }, hot == Some(n), k);
        y = bottom;
    }
    c.picture_end(&bitmap)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn language() -> Item {
        match Item::cmd(5, None, "Language") {
            Item::Cmd { id, icon, text, check, on, .. } => Item::Cmd { id, icon, text, check, value: "English".into(), more: vec![Item::cmd(6, None, "English").checked(true)], on },
            other => other,
        }
    }

    #[test]
    fn items_say_their_names_and_go_into_the_menu_as_they_are() {
        let session = |when: &str| Item::Session { id: 100, dot: (1, 2, 3), name: "Codex".into(), sub: "Idle".into(), when: when.into() };
        assert_eq!(session("3 min ago").name(), "Codex, Idle, 3 min ago");
        assert_eq!(session("").name(), "Codex, Idle");
        assert_eq!(session("").flags(), MF_OWNERDRAW);
        assert_eq!(language().name(), "Language, English");
        assert_eq!(language().flags(), MF_OWNERDRAW | MF_POPUP);
        assert_eq!(Item::cmd(7, None, "Quit").off().flags(), MF_OWNERDRAW | MF_GRAYED);
        assert_eq!(Item::cmd(8, None, "Notify").checked(true).flags(), MF_OWNERDRAW | MF_CHECKED);
        // A heading and a line are separators: the keys pass over them.
        assert_eq!(Item::Heading("Sessions".into()).flags(), MF_OWNERDRAW | MF_SEPARATOR);
        assert_eq!(Item::Line.flags(), MF_OWNERDRAW | MF_SEPARATOR);
    }

    #[test]
    fn each_item_is_named_for_screen_readers_in_its_data() {
        let menu = unsafe { CreatePopupMenu() }.unwrap();
        let mut entries = Vec::new();
        fill(menu, &[Item::Heading("Sessions".into()), Item::cmd(1, None, "Open the viewer"), language()], &mut entries);
        // The submenu's item is kept too, before the line that opens it.
        assert_eq!(entries.len(), 4);
        for e in &entries {
            assert_eq!(e.msaa.dwMSAASignature, 0xAA0D_F00D);
            let text = unsafe { std::slice::from_raw_parts(e.msaa.pszWText.0, e.msaa.cchWText as usize + 1) };
            assert_eq!(text[e.msaa.cchWText as usize], 0, "ends with its NUL");
            assert_eq!(String::from_utf16(&text[..e.msaa.cchWText as usize]).unwrap(), e.item.name());
            // The item data is the entry itself: its MSAAMENUINFO is at its start.
            assert_eq!(&e.msaa as *const MSAAMENUINFO as usize, &**e as *const Entry as usize);
        }
        unsafe {
            let _ = DestroyMenu(menu);
        }
    }

    #[test]
    fn a_menu_asked_for_while_one_is_open_is_not_opened() {
        let menu = unsafe { CreatePopupMenu() }.unwrap();
        let mut entries = Vec::new();
        fill(menu, &[Item::cmd(1, None, "Open the viewer")], &mut entries);
        let first = &*entries[0] as *const Entry as usize;
        OPEN.set(Some(Open { entries, canvas: Canvas::new().unwrap(), k: 1.0 }));
        assert_eq!(show(HWND::default(), POINT::default(), &[Item::cmd(2, None, "Quit")]), None);
        // The open one's items are where they were: not let go of, not replaced.
        assert!(OPEN.with_borrow(|o| o.as_ref().is_some_and(|o| o.entries.len() == 1 && &*o.entries[0] as *const Entry as usize == first)));
        OPEN.set(None);
        unsafe {
            let _ = DestroyMenu(menu);
        }
    }
}
