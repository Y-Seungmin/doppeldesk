//! The tray's menu: a Win32 popup menu (TrackPopupMenu) whose items doppeldesk draws itself (owner-drawn) in the
//! viewer's dark look, on a dark background (MENUINFO `hbrBack`, for its submenu too). Windows does all the rest as
//! for any menu: where it opens on which monitor, the keys, closing on a click elsewhere, the submenu, and what a
//! screen reader reads: each item's name is given in an MSAAMENUINFO at the start of its item data, Microsoft's
//! documented way to name owner-drawn items; checks and greyed items are the menu's own states. With a contrast theme
//! on, the items are drawn in Windows' own menu colours instead (`Colours`).

use std::cell::RefCell;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_MENU, COLOR_MENUTEXT, CreateSolidBrush, DeleteObject, ExcludeClipRect, GetSysColor,
    MONITOR_DEFAULTTONEAREST, MonitorFromPoint,
};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW, MSAA_MENU_SIG, MSAAMENUINFO};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_SELECTED, ODT_MENU};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, HMENU, MENU_ITEM_FLAGS, MENUINFO, MF_CHECKED, MF_GRAYED, MF_OWNERDRAW, MF_POPUP, MF_SEPARATOR,
    MIM_APPLYTOSUBMENUS, MIM_BACKGROUND, PostMessageW, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetForegroundWindow, SetMenuInfo,
    SystemParametersInfoW, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_NULL,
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

/// The colours the items are drawn in: the viewer's dark look, or, with a contrast theme on, Windows' own menu colours
/// (an app that draws its own items takes the system's colours then; Microsoft, "High-contrast mode").
#[derive(Clone, Copy, Debug, PartialEq)]
struct Colours {
    bg: Rgb,
    text: Rgb,
    /// What is said beside the text: a session's work and when, a value, an icon.
    muted: Rgb,
    /// A heading.
    faint: Rgb,
    /// A greyed command's text.
    off: Rgb,
    /// The lit item, and its text.
    hot: Rgb,
    hot_text: Rgb,
    line: Rgb,
    /// A contrast theme's: the lit item is all its place, square, as Windows lights a menu item, its text and marks
    /// in `hot_text`; a session's dot in the text's colour (its agent's colour is in the menu's look only).
    system: bool,
}

impl Colours {
    /// The dark look, or (`system`: COLOR_MENU, COLOR_MENUTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT and COLOR_GRAYTEXT
    /// as GetSysColor gives them) a contrast theme's.
    fn of(system: Option<[u32; 5]>) -> Colours {
        let rgb = |c: u32| ((c & 0xFF) as u8, (c >> 8 & 0xFF) as u8, (c >> 16 & 0xFF) as u8); // a COLORREF is 0x00BBGGRR
        match system {
            None => Colours { bg: BG, text: FG, muted: MUT, faint: DIM, off: DIM, hot: mix(BG, FG, 0.08), hot_text: FG, line: mix(BG, FG, 0.12), system: false },
            Some([menu, text, hot, hot_text, grey]) => {
                Colours { bg: rgb(menu), text: rgb(text), muted: rgb(text), faint: rgb(text), off: rgb(grey), hot: rgb(hot), hot_text: rgb(hot_text), line: rgb(grey), system: true }
            }
        }
    }

    /// As Windows is set when the menu opens: a contrast theme on (SPI_GETHIGHCONTRAST, HCF_HIGHCONTRASTON) or not.
    fn now() -> Colours {
        let mut hc = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
        let read = unsafe { SystemParametersInfoW(SPI_GETHIGHCONTRAST, hc.cbSize, Some(&mut hc as *mut HIGHCONTRASTW as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
        let on = read.is_ok() && hc.dwFlags.contains(HCF_HIGHCONTRASTON);
        Colours::of(on.then(|| [COLOR_MENU, COLOR_MENUTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_GRAYTEXT].map(|i| unsafe { GetSysColor(i) })))
    }
}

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
    look: Colours,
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
        entries.push(Box::new(Entry { msaa: MSAAMENUINFO { dwMSAASignature: MSAA_MENU_SIG as u32, cchWText: cch, pszWText: PWSTR::null() }, name, item: item.clone() }));
        // The address the menu keeps is taken once the entry is in the list: its box is not moved after that (the
        // list growing copies its boxes' pointers, not what they point at), so that address stays the entry's.
        let entry = entries.last_mut().expect("just put in");
        entry.msaa.pszWText = PWSTR(entry.name.as_mut_ptr());
        let data = &**entry as *const Entry;
        let sub = match item {
            Item::Cmd { more, .. } if !more.is_empty() => {
                let Ok(sub) = (unsafe { CreatePopupMenu() }) else {
                    entries.pop();
                    continue;
                };
                fill(sub, more, entries);
                Some(sub)
            }
            _ => None,
        };
        let id = match (sub, item) {
            (Some(sub), _) => sub.0 as usize,
            (None, Item::Session { id, .. } | Item::Cmd { id, .. }) => *id,
            _ => 0,
        };
        // With MF_OWNERDRAW the last argument is the item's data (dwItemData), not a text.
        let added = unsafe { AppendMenuW(menu, item.flags(), id, PCWSTR(data as *const u16)) };
        // A submenu not put into the menu is not destroyed with it.
        if added.is_err()
            && let Some(sub) = sub
        {
            let _ = unsafe { DestroyMenu(sub) };
        }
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
        let look = Colours::now();
        let brush = CreateSolidBrush(COLORREF(look.bg.0 as u32 | (look.bg.1 as u32) << 8 | (look.bg.2 as u32) << 16));
        let info = MENUINFO { cbSize: size_of::<MENUINFO>() as u32, fMask: MIM_BACKGROUND | MIM_APPLYTOSUBMENUS, hbrBack: brush, ..Default::default() };
        let _ = SetMenuInfo(menu, &info);
        // Laid out at the DPI of the monitor it opens on (the process is per-monitor aware).
        let (mut x, mut y) = (96u32, 96u32);
        let _ = GetDpiForMonitor(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), MDT_EFFECTIVE_DPI, &mut x, &mut y);
        let k = x.max(96) as f32 / 96.0;
        let chosen = match Canvas::new() {
            Ok(mut canvas) => {
                canvas.scale = k;
                OPEN.set(Some(Open { entries, canvas, k, look }));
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
///
/// # Safety
/// `lp` is the LPARAM of a WM_MEASUREITEM the owner's window procedure got: null, or a MEASUREITEMSTRUCT that is
/// valid and not used elsewhere while this runs.
pub unsafe fn measure(lp: LPARAM) -> bool {
    // SAFETY: the caller's promise above.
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
///
/// # Safety
/// `lp` is the LPARAM of a WM_DRAWITEM the owner's window procedure got: null, or a DRAWITEMSTRUCT that is valid
/// while this runs.
pub unsafe fn draw(lp: LPARAM) -> bool {
    // SAFETY: the caller's promise above.
    let Some(d) = (unsafe { (lp.0 as *const DRAWITEMSTRUCT).as_ref() }) else { return false };
    if d.CtlType != ODT_MENU {
        return false;
    }
    OPEN.with_borrow_mut(|open| {
        let Some(open) = open else { return false };
        let Some(e) = entry_of(open, d.itemData) else { return false };
        let (item, k, r, look) = (e.item.clone(), open.k, d.rcItem, open.look);
        let size = RECT { left: 0, top: 0, right: r.right - r.left, bottom: r.bottom - r.top };
        if open.canvas.begin_dc(d.hDC, r, k) {
            draw_item(&open.canvas, &item, size, (d.itemState.0 & ODS_SELECTED.0) != 0, k, &look);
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

/// The bar at the left of a lit item in `r` (the dark look): 3 px wide, 2 px in from the lit fill, three fifths high.
fn bar(r: RECT, k: f32) -> RECT {
    let px = |v: f32| (v * k).round() as i32;
    let h = (r.bottom - r.top) * 3 / 5;
    let top = r.top + (r.bottom - r.top - h) / 2;
    RECT { left: r.left + px(INSET + 2.0), top, right: r.left + px(INSET + 5.0), bottom: top + h }
}

/// One item in `r` (its own place, from its top-left corner), lit when `hot`, at scale `k`, in `look`'s colours.
fn draw_item(c: &Canvas, item: &Item, r: RECT, hot: bool, k: f32, look: &Colours) {
    let px = |v: f32| (v * k).round() as i32;
    c.fill(r, look.bg, 1.0);
    let lit = hot && !matches!(item, Item::Heading(_) | Item::Line);
    if lit && look.system {
        c.fill(r, look.hot, 1.0);
    } else if lit {
        // The fill alone is 1.24:1 against the menu: a bar at its left in the text's colour (13.26:1) says which item is
        // lit (WCAG 2.2, non-text contrast at least 3:1; the user's choice, 2026-12-01).
        c.fill_round(RECT { left: r.left + px(INSET), right: r.right - px(INSET), ..r }, 4.0 * k, look.hot, 1.0);
        c.fill_round(bar(r, k), 1.5 * k, look.text, 1.0);
    }
    // On a contrast theme's lit item, what is drawn on it is in its text colour.
    let on_hot = |c: Rgb| if lit && look.system { look.hot_text } else { c };
    let (text, muted, faint) = (on_hot(look.text), on_hot(look.muted), on_hot(look.faint));
    let on = if matches!(item, Item::Cmd { on: false, .. }) { look.off } else { text };
    let icon_at = RECT { left: r.left + px(ICON_X), top: r.top, right: r.left + px(ICON_X + 16.0), bottom: r.bottom };
    let text_x = r.left + px(TEXT_X);
    match item {
        Item::Heading(t) => c.text(RECT { left: r.left + px(ICON_X), top: r.top + px(6.0), ..r }, t, SMALL, faint, false),
        Item::Line => c.fill(RECT { left: r.left + px(INSET), top: r.top + px(4.0), right: r.right - px(INSET), bottom: r.top + px(4.0) + 1.max(px(1.0)) }, look.line, 1.0),
        Item::Session { dot, name, sub, when, .. } => {
            let dot = if look.system { text } else { *dot };
            c.disc(((icon_at.left + icon_at.right) as f32 / 2.0, (r.top + r.bottom) as f32 / 2.0), 3.5 * k, dot, 1.0);
            let when_w = c.width(when, SMALL);
            let right = r.right - px(RIGHT);
            c.text(RECT { left: right - when_w, right, ..r }, when, SMALL, muted, false);
            let room = right - when_w - px(8.0);
            let mid = (r.top + r.bottom) / 2;
            c.text(RECT { left: text_x, top: mid - px(19.0), right: room, bottom: mid + px(1.0) }, name, BODY, text, false);
            c.text(RECT { left: text_x, top: mid, right: room, bottom: mid + px(17.0) }, sub, SMALL, muted, false);
        }
        Item::Cmd { icon, text: label, check, value, more, .. } => {
            let glyph = if *check { Some(CHECK) } else { *icon };
            if let Some(g) = glyph {
                c.text(icon_at, &g.to_string(), Font::icon(13.0), if *check { text } else { muted }, true);
            }
            let mut right = r.right - px(RIGHT);
            if !more.is_empty() {
                // In the muted colour: 4.52:1 on the lit fill, 5.62:1 on the menu (a dim one was 2.39:1 lit).
                c.text(RECT { left: right - px(12.0), right, ..r }, &CHEVRON.to_string(), Font::icon(10.0), muted, true);
                right -= px(18.0);
            }
            if !value.is_empty() {
                let vw = c.width(value, SMALL);
                c.text(RECT { left: right - vw, right, ..r }, value, SMALL, muted, false);
                right -= vw + px(8.0);
            }
            c.text(RECT { left: text_x, right, ..r }, label, BODY, on, false);
        }
    }
}

/// A picture of the items one under the other (`hot` lit), as wide as the widest, at scale `k`: width, height
/// and BGRA rows, top first (`tray::menu_preview`; the menu's own frame and margins are not in it).
#[cfg(test)]
pub fn picture(items: &[Item], hot: Option<usize>, k: f32) -> Option<(u32, u32, Vec<u8>)> {
    picture_in(items, hot, k, &Colours::of(None))
}

#[cfg(test)]
fn picture_in(items: &[Item], hot: Option<usize>, k: f32, look: &Colours) -> Option<(u32, u32, Vec<u8>)> {
    let mut c = Canvas::new().ok()?;
    c.scale = k;
    let w = items.iter().map(|i| width(&c, i, k)).fold(0.0f32, f32::max).round() as i32;
    let bitmap = c.begin_picture(w as u32, items.iter().map(|i| (i.height() * k).round() as u32).sum(), k)?;
    let mut y = 0;
    for (n, item) in items.iter().enumerate() {
        let bottom = y + (item.height() * k).round() as i32;
        draw_item(&c, item, RECT { left: 0, top: y, right: w, bottom }, hot == Some(n), k, look);
        y = bottom;
    }
    c.picture_end(&bitmap)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{GetMenuItemInfoW, MENUITEMINFOW, MIIM_DATA, MIIM_SUBMENU};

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
        // The submenu's item is kept too.
        assert_eq!(entries.len(), 4);
        // The data the menu keeps for each item, its submenu's too, is the address of an entry in the list.
        let data = |m: HMENU, at: u32| {
            let mut info = MENUITEMINFOW { cbSize: size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_DATA | MIIM_SUBMENU, ..Default::default() };
            unsafe { GetMenuItemInfoW(m, at, true, &mut info) }.unwrap();
            (info.dwItemData, info.hSubMenu)
        };
        let (_, sub) = data(menu, 2);
        let mut kept: Vec<usize> = (0..3).map(|at| data(menu, at).0).chain([data(sub, 0).0]).collect();
        let mut theirs: Vec<usize> = entries.iter().map(|e| &**e as *const Entry as usize).collect();
        kept.sort();
        theirs.sort();
        assert_eq!(kept, theirs);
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
    fn the_lit_item_has_a_bar_that_stands_out_and_the_arrow_is_not_dim() {
        let dark = Colours::of(None);
        let at = |px: &[u8], w: u32, x: i32, y: i32| {
            let i = ((y as u32 * w + x as u32) * 4) as usize;
            (px[i + 2], px[i + 1], px[i]) // BGRA
        };
        let near = |a: Rgb, b: Rgb| a.0.abs_diff(b.0) <= 2 && a.1.abs_diff(b.1) <= 2 && a.2.abs_diff(b.2) <= 2;
        for k in [1.0, 1.5] {
            let b = bar(RECT { left: 0, top: 0, right: 300, bottom: (28.0 * k) as i32 }, k);
            let mid = ((b.left + b.right) / 2, (b.top + b.bottom) / 2);
            // Lit: the bar in the text's colour; its left the lit fill.
            let (w, _, px) = picture_in(&[Item::cmd(1, None, "Quit")], Some(0), k, &dark).unwrap();
            assert!(near(at(&px, w, mid.0, mid.1), FG), "{k}: {:?}", at(&px, w, mid.0, mid.1));
            // Not lit: no bar.
            let (w, _, px) = picture_in(&[Item::cmd(1, None, "Quit")], None, k, &dark).unwrap();
            assert_eq!(at(&px, w, mid.0, mid.1), BG, "{k}");
        }
        // The submenu's arrow: brighter than the dim colour it was (its brightest pixel), not brighter than the muted one.
        let language = Item::Cmd { id: 5, icon: None, text: "Language".into(), check: false, value: String::new(), more: vec![Item::cmd(6, None, "English")], on: true };
        for (k, hot) in [(1.0, None), (1.0, Some(0)), (1.5, None), (1.5, Some(0))] {
            let (w, h, px) = picture_in(std::slice::from_ref(&language), hot, k, &dark).unwrap();
            let right = w as i32 - (RIGHT * k).round() as i32;
            let arrow = right - (12.0 * k).round() as i32..right;
            let brightest = arrow.flat_map(|x| (0..h as i32).map(move |y| (x, y))).map(|(x, y)| at(&px, w, x, y).0).max().unwrap();
            assert!(brightest > DIM.0 + 10 && brightest <= MUT.0 + 2, "{k} {hot:?}: {brightest}");
        }
    }

    #[test]
    fn with_a_contrast_theme_the_menu_takes_windows_colours() {
        // GetSysColor's COLORREFs (0x00BBGGRR): a menu of black, white text, a cyan highlight with black text, green grey.
        let look = Colours::of(Some([0x0000_0000, 0x00FF_FFFF, 0x00FF_FF00, 0x0000_0000, 0x0000_FF00]));
        assert_eq!((look.bg, look.text, look.hot, look.hot_text, look.off), ((0, 0, 0), (255, 255, 255), (0, 255, 255), (0, 0, 0), (0, 255, 0)));
        assert!(look.system && !Colours::of(None).system);
        assert_eq!(Colours::of(None).bg, BG, "no contrast theme: the dark look");
        // A lit command: its whole place in the highlight, its corners too (square, as Windows lights a menu item).
        let (w, h, px) = picture_in(&[Item::cmd(1, None, "Quit")], Some(0), 1.0, &look).unwrap();
        let at = |x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            (px[i + 2], px[i + 1], px[i]) // BGRA
        };
        assert_eq!(at(0, 0), (0, 255, 255));
        assert_eq!(at(w - 1, h - 1), (0, 255, 255));
        // No bar on a contrast theme: the lit item is Windows' own highlight, nothing more.
        let b = bar(RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 }, 1.0);
        assert_eq!(at(((b.left + b.right) / 2) as u32, ((b.top + b.bottom) / 2) as u32), (0, 255, 255));
        // Not lit: the menu's colour.
        let (w, _, px) = picture_in(&[Item::cmd(1, None, "Quit")], None, 1.0, &look).unwrap();
        assert_eq!((px[2], px[1], px[0]), (0, 0, 0));
        assert!(w > 0);
    }

    #[test]
    fn a_menu_asked_for_while_one_is_open_is_not_opened() {
        let menu = unsafe { CreatePopupMenu() }.unwrap();
        let mut entries = Vec::new();
        fill(menu, &[Item::cmd(1, None, "Open the viewer")], &mut entries);
        let first = &*entries[0] as *const Entry as usize;
        OPEN.set(Some(Open { entries, canvas: Canvas::new().unwrap(), k: 1.0, look: Colours::of(None) }));
        assert_eq!(show(HWND::default(), POINT::default(), &[Item::cmd(2, None, "Quit")]), None);
        // The open one's items are where they were: not let go of, not replaced.
        assert!(OPEN.with_borrow(|o| o.as_ref().is_some_and(|o| o.entries.len() == 1 && &*o.entries[0] as *const Entry as usize == first)));
        OPEN.set(None);
        unsafe {
            let _ = DestroyMenu(menu);
        }
    }
}
