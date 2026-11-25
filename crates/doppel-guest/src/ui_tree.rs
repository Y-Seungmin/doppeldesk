//! UI Automation tree of one window, as indented text lines: cheaper for an agent to read than JSON.
//!   @4.12 Button "Save" id=btnSave [x,y,w,h]
//! The @ref names the element for click and set_value (see refs.rs). Coordinates are screen pixels, the same ones
//! click takes. Uses the control view.
//!
//! Empty containers (Pane, Group or Custom with no name, id or value) are folded: their children are shown in their
//! place and they do not use up depth. Browsers nest a page ten such layers deep. `find` instead searches the whole
//! window for controls whose name or id contains a string and prints only those, each with its named ancestors.

use std::fmt::Write;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::GetClassNameW;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationElement, IUIAutomationTreeWalker, IUIAutomationValuePattern,
    UIA_MenuControlTypeId, UIA_ValuePatternId,
};

/// Lines in tree mode: enough for a busy dialog; for more, the agent narrows with depth or find.
const MAX_NODES: usize = 800;
/// Find mode prints little, so it may look at far more of the tree.
const FIND_NODES: usize = 5000;
const FIND_DEPTH: u32 = 60;
const MAX_MATCHES: usize = 50;
/// Folded layers do not count towards depth; this bounds the real nesting.
const HARD_DEPTH: u32 = 100;
const MAX_VALUE: usize = 200;
const PATH_NAME: usize = 40;
/// Chromium and Electron windows build their accessibility tree only after the first UI Automation query, so the
/// first walk sees just the frame. Walk again until the page (a Document) is there.
const CHROMIUM_CLASS: &str = "Chrome_WidgetWin_1";
const CHROMIUM_TRIES: u32 = 4;

const ROLES: [&str; 41] = [
    "Button", "Calendar", "CheckBox", "ComboBox", "Edit", "Hyperlink", "Image", "ListItem", "List", "Menu", "MenuBar",
    "MenuItem", "ProgressBar", "RadioButton", "ScrollBar", "Slider", "Spinner", "StatusBar", "Tab", "TabItem", "Text",
    "ToolBar", "ToolTip", "Tree", "TreeItem", "Custom", "Group", "Thumb", "DataGrid", "DataItem", "Document",
    "SplitButton", "Window", "Pane", "Header", "HeaderItem", "Table", "TitleBar", "Separator", "SemanticZoom", "AppBar",
];

thread_local! {
    /// One UI Automation client for the life of the guest: elements kept as refs stay tied to the client that found
    /// them, and a fresh client per call made every later action on a kept element take seconds.
    static UIA: Option<IUIAutomation> = unsafe { CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER) }.ok().inspect(|u: &IUIAutomation| {
        // Pattern calls (Invoke, SetValue...) move focus to the element first by default; on the hidden desktop that
        // held the app for 2 s before it acted. Needs CUIAutomation8: the older CUIAutomation has no IUIAutomation2.
        if crate::HIDDEN.load(std::sync::atomic::Ordering::Relaxed)
            && let Ok(u2) = windows::core::Interface::cast::<IUIAutomation2>(u)
        {
            let _ = unsafe { u2.SetAutoSetFocus(false) };
        }
    });
}

/// The guest's UI Automation client.
pub fn uia() -> Option<IUIAutomation> {
    UIA.with(|u| u.clone())
}

/// How a control is named in a reply: its role and name, or its id when it has no name (`Edit id="lineText"`).
pub fn short_label(el: &IUIAutomationElement) -> String {
    let n = unsafe { Node::read(el, false) };
    let name: String = n.name.chars().take(PATH_NAME).collect();
    if name.is_empty() && !n.id.is_empty() {
        format!("{} id={}", n.role, serde_json::Value::from(n.id.as_str()))
    } else {
        format!("{} {}", n.role, serde_json::Value::from(name))
    }
}

/// The nearest window an element lives in: its own, else its closest ancestor's (a browser's DOM button has none of
/// its own). Not the window at its middle, which may be another program's window covering it.
pub fn native_window_of(el: &IUIAutomationElement) -> Option<HWND> {
    let uia = UIA.with(|u| u.clone())?;
    unsafe {
        let walker = uia.RawViewWalker().ok()?;
        let mut cur = el.clone();
        for _ in 0..64 {
            // Only a window that is part of a shown top-level window. Edge can leave a page's element pointing at a
            // render window it has parked in a hidden, disabled top-level window (after offering to translate the
            // page, 2026-11-25): taking that one made a ref click "blocked by a modal" with nothing modal open.
            if let Ok(h) = cur.CurrentNativeWindowHandle()
                && !h.is_invalid()
                && windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(windows::Win32::UI::WindowsAndMessaging::GetAncestor(
                    HWND(h.0),
                    windows::Win32::UI::WindowsAndMessaging::GA_ROOT,
                ))
                .as_bool()
            {
                return Some(HWND(h.0));
            }
            cur = walker.GetParentElement(&cur).ok()?;
        }
        None
    }
}

/// Whether the element UI Automation finds at (x, y) is `el` or inside it. None when it cannot tell.
pub fn element_at_is(el: &IUIAutomationElement, x: i32, y: i32) -> Option<bool> {
    let uia = UIA.with(|u| u.clone())?;
    unsafe {
        let mut cur = uia.ElementFromPoint(windows::Win32::Foundation::POINT { x, y }).ok()?;
        let walker = uia.RawViewWalker().ok()?;
        for _ in 0..64 {
            if uia.CompareElements(&cur, el).is_ok_and(|b| b.as_bool()) {
                return Some(true);
            }
            match walker.GetParentElement(&cur) {
                Ok(p) => cur = p,
                Err(_) => return Some(false),
            }
        }
        Some(false)
    }
}

pub struct Tree {
    pub text: String,
    pub nodes: usize,
    pub truncated: bool,
    /// The window is minimized: UI Automation shows only its title bar until it is restored.
    pub minimized: bool,
    /// An open menu lists no items to UI Automation: the agent has to read it on a screenshot and use the keys.
    pub blind_menu: bool,
    /// Offscreen controls left out of the tree (tree mode, unless asked for).
    pub left_out: usize,
}

#[derive(Default)]
struct Node {
    role: &'static str,
    name: String,
    id: String,
    value: Option<String>,
    disabled: bool,
    offscreen: bool,
    rect: Option<(i32, i32, i32, i32)>,
}

impl Node {
    /// `full`: also the value, state and rectangle (each is another cross-process call).
    unsafe fn read(el: &IUIAutomationElement, full: bool) -> Node {
        unsafe {
            let role = el.CurrentControlType().ok().and_then(|t| ROLES.get((t.0 - 50000) as usize).copied());
            let mut n = Node {
                role: role.unwrap_or("Unknown"),
                name: el.CurrentName().map(|b| b.to_string()).unwrap_or_default(),
                id: el.CurrentAutomationId().map(|b| b.to_string()).unwrap_or_default(),
                ..Default::default()
            };
            if full {
                if let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                    && let Ok(v) = p.CurrentValue()
                    && !v.is_empty()
                {
                    n.value = Some(v.to_string());
                }
                n.disabled = el.CurrentIsEnabled().is_ok_and(|b| !b.as_bool());
                n.offscreen = el.CurrentIsOffscreen().is_ok_and(|b| b.as_bool());
                n.rect = el.CurrentBoundingRectangle().ok().map(|r| (r.left, r.top, r.right - r.left, r.bottom - r.top));
            }
            n
        }
    }

    fn is_empty_container(&self) -> bool {
        matches!(self.role, "Pane" | "Group" | "Custom") && self.name.is_empty() && self.id.is_empty() && self.value.is_none()
    }

    /// `needle` is already lower case.
    fn matches(&self, needle: &str) -> bool {
        self.name.to_lowercase().contains(needle) || self.id.to_lowercase().contains(needle)
    }

    fn line(&self) -> String {
        let mut o = format!("{} {}", self.role, serde_json::Value::from(self.name.as_str()));
        if !self.id.is_empty() {
            let _ = write!(o, " id={}", serde_json::Value::from(self.id.as_str()));
        }
        if let Some(v) = &self.value {
            let cut: String = v.chars().take(MAX_VALUE).collect();
            let more = if cut.len() < v.len() { "..." } else { "" };
            let _ = write!(o, " value={}{more}", serde_json::Value::from(cut));
        }
        if self.disabled {
            o.push_str(" disabled");
        }
        if self.offscreen {
            o.push_str(" offscreen");
        }
        if let Some((x, y, w, h)) = self.rect {
            let _ = write!(o, " [{x},{y},{w},{h}]");
        }
        o
    }

    /// How an ancestor shows in a find result's path.
    fn label(&self) -> String {
        let name: String = self.name.chars().take(PATH_NAME).collect();
        let more = if name.len() < self.name.len() { "..." } else { "" };
        format!("{} {}{more}", self.role, serde_json::Value::from(name))
    }
}

struct Walk {
    walker: IUIAutomationTreeWalker,
    /// For elements the control view shows no children for: legacy menus (WinForms tool strip drop-downs) list
    /// their items only in the raw view.
    raw: IUIAutomationTreeWalker,
    max_depth: u32,
    find: Option<String>,
    out: String,
    nodes: usize,
    matches: usize,
    truncated: bool,
    path: Vec<String>,
    saw_document: bool,
    /// Saw a menu that lists no items to UI Automation (legacy WinForms tool strip drop-downs).
    blind_menu: bool,
    /// Tree mode: list offscreen controls too.
    offscreen: bool,
    /// Tree mode: offscreen controls that would have had a line and were left out.
    left_out: usize,
    /// Tree mode: every printed line, for a later `since` tree.
    entries: Vec<Entry>,
    snap: u32,
}

/// One printed line of a tree: who it is (role, name, id), its text without the ref, its ref's index, the control.
struct Entry {
    who: (String, String, String),
    text: String,
    idx: usize,
    el: IUIAutomationElement,
}

/// The last tree of a window with given options: its snapshot and lines.
struct Base {
    snap: u32,
    entries: Vec<Entry>,
}

/// (window handle, depth, offscreen) -> its last tree. Lives in this helper process, so it goes with the session.
type BaseKey = (usize, u32, bool);

thread_local! {
    static BASES: std::cell::RefCell<Vec<(BaseKey, Base)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The lines of `now` that appeared (+), went (-) or changed (~) since the base tree for `key`, matched by role,
/// name and id and, among equal ones, by order; lines left unmatched are paired when UI Automation says they are the
/// same element. Renews the base snapshot so unchanged controls keep their refs and
/// gone ones' refs are refused. None when there is no base, or its refs are no longer kept (then the caller shows
/// the whole tree).
fn diff_since(key: BaseKey, snap: u32, now: &[Entry]) -> Option<String> {
    BASES.with_borrow(|bases| {
        let (_, base) = bases.iter().find(|(k, _)| *k == key)?;
        if !crate::refs::kept(base.snap) {
            return None;
        }
        // Each line's identity: who it is plus how many equal ones came before it.
        let ident = |list: &[Entry]| -> Vec<((String, String, String), usize)> {
            let mut seen: Vec<((String, String, String), usize)> = Vec::new();
            list.iter()
                .map(|e| {
                    let n = seen.iter().filter(|(w, _)| *w == e.who).count();
                    seen.push((e.who.clone(), n));
                    (e.who.clone(), n)
                })
                .collect()
        };
        let (old_ids, new_ids) = (ident(&base.entries), ident(now));
        // Old line each new line matches: by identity first; for the rest, the same control by UI Automation's own
        // comparison (a control whose name changed, as a WinForms tool strip's does, is one changed line, not one
        // gone and one come).
        let mut pair: Vec<Option<usize>> = new_ids.iter().map(|id| old_ids.iter().position(|o| o == id)).collect();
        let uia = UIA.with(|u| u.clone());
        for i in 0..now.len() {
            if pair[i].is_some() {
                continue;
            }
            let taken: Vec<usize> = pair.iter().flatten().copied().collect();
            pair[i] = (0..base.entries.len()).find(|&j| {
                !taken.contains(&j)
                    && !new_ids.contains(&old_ids[j])
                    && uia.as_ref().is_some_and(|u| unsafe { u.CompareElements(&base.entries[j].el, &now[i].el) }.is_ok_and(|b| b.as_bool()))
            });
        }
        let mut out = String::new();
        let mut updates = Vec::new();
        let mut changed = 0;
        for (i, e) in now.iter().enumerate() {
            match pair[i] {
                None => {
                    let _ = writeln!(out, "+ @{snap}.{} {}", e.idx, e.text);
                    changed += 1;
                }
                Some(j) => {
                    let old = &base.entries[j];
                    updates.push((old.idx, Some(e.el.clone())));
                    if old.text != e.text {
                        let _ = writeln!(out, "~ @{snap}.{} {}", e.idx, e.text);
                        changed += 1;
                    }
                }
            }
        }
        for (j, e) in base.entries.iter().enumerate() {
            if !pair.contains(&Some(j)) {
                let _ = writeln!(out, "- @{}.{} {}", base.snap, e.idx, e.text);
                updates.push((e.idx, None));
                changed += 1;
            }
        }
        if !crate::refs::renew(base.snap, updates) {
            return None;
        }
        Some(if changed == 0 {
            format!("no change since @{}\n", base.snap)
        } else {
            format!("(since @{0}; unchanged left out, @{0} refs still work)\n{out}", base.snap)
        })
    })
}

/// `window`: case-insensitive title substring, front-most match first; None = the foreground window.
/// `offscreen`: tree mode also lists controls UI Automation reports as offscreen (by default they are left out and
/// counted; their children are still walked, so an onscreen child shows).
/// `since`: only the lines that changed since the previous tree of this window with the same options (see
/// `diff_since`).
pub fn tree(window: Option<&str>, depth: u32, find: Option<&str>, offscreen: bool, since: bool) -> Result<Tree, String> {
    let hwnd = match window {
        Some(t) => crate::windows_list::find(t)?,
        None => crate::windows_list::foreground().ok_or("no window on the agent desktop; pass window=<title>")?,
    };
    unsafe {
        let uia = UIA.with(|u| u.clone()).ok_or("UI Automation is not available")?;
        let root = uia.ElementFromHandle(HWND(hwnd.0)).map_err(|e| format!("window: {e}"))?;
        let walker = uia.ControlViewWalker().map_err(|e| e.to_string())?;
        let raw = uia.RawViewWalker().map_err(|e| e.to_string())?;
        let desktop = uia.GetRootElement().map_err(|e| e.to_string())?;
        // Popups UI Automation does not already place under the window (it does for owned WinForms drop-downs),
        // and only ones with something in them: the IME indicator and menu shadows are empty panes.
        let popups: Vec<IUIAutomationElement> = crate::windows_list::popups_of(hwnd)
            .into_iter()
            .filter_map(|p| uia.ElementFromHandle(p).ok())
            .filter(|e| {
                let top = walker.GetParentElement(e).ok().is_some_and(|parent| uia.CompareElements(&parent, &desktop).is_ok_and(|b| b.as_bool()));
                let named = e.CurrentName().is_ok_and(|n| !n.is_empty());
                let filled = walker.GetFirstChildElement(e).is_ok() || raw.GetFirstChildElement(e).is_ok();
                let menu = e.CurrentControlType().is_ok_and(|t| t == UIA_MenuControlTypeId); // may be blind (see note)
                top && (named || filled || menu)
            })
            .collect();
        let find = find.map(str::to_lowercase).filter(|f| !f.is_empty());
        let mut class = [0u16; 64];
        let n = GetClassNameW(hwnd, &mut class).max(0) as usize;
        let chromium = String::from_utf16_lossy(&class[..n]) == CHROMIUM_CLASS;
        let mut tries = 0;
        let snap = crate::refs::begin();
        loop {
            crate::refs::clear(snap);
            let mut w = Walk {
                walker: walker.clone(),
                raw: raw.clone(),
                max_depth: depth,
                find: find.clone(),
                out: String::new(),
                nodes: 0,
                matches: 0,
                truncated: false,
                path: Vec::new(),
                saw_document: false,
                blind_menu: false,
                offscreen,
                left_out: 0,
                entries: Vec::new(),
                snap,
            };
            // Its open menus and drop-downs first: they are in front, and usually what the agent just opened.
            for pe in &popups {
                if w.find.is_some() {
                    w.search(pe, 0);
                } else {
                    let _ = writeln!(w.out, "(open popup in front of the window:)");
                    w.visit(pe, 0, 0);
                }
            }
            if w.find.is_some() {
                w.search(&root, 0);
            } else {
                w.visit(&root, 0, 0);
            }
            tries += 1;
            if !chromium || w.saw_document || tries >= CHROMIUM_TRIES {
                let minimized = windows::Win32::UI::WindowsAndMessaging::IsIconic(hwnd).as_bool();
                let mut text = w.out;
                if w.find.is_none() {
                    let key = (hwnd.0 as usize, depth, offscreen);
                    if since {
                        text = diff_since(key, snap, &w.entries).unwrap_or_else(|| {
                            format!("(no earlier tree of this window with these options to compare: whole tree)\n{text}")
                        });
                    }
                    BASES.with_borrow_mut(|b| {
                        b.retain(|(k, _)| *k != key);
                        b.push((key, Base { snap, entries: w.entries }));
                    });
                }
                return Ok(Tree { text, nodes: w.nodes, truncated: w.truncated, minimized, blind_menu: w.blind_menu, left_out: w.left_out });
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }
}

impl Walk {
    unsafe fn children(&self, el: &IUIAutomationElement) -> Vec<IUIAutomationElement> {
        let walk = |w: &IUIAutomationTreeWalker| {
            let mut out = Vec::new();
            let mut child = unsafe { w.GetFirstChildElement(el) }.ok();
            while let Some(c) = child {
                child = unsafe { w.GetNextSiblingElement(&c) }.ok();
                out.push(c);
            }
            out
        };
        let out = walk(&self.walker);
        if out.is_empty() && unsafe { el.CurrentControlType() }.is_ok_and(|t| t == UIA_MenuControlTypeId) {
            return walk(&self.raw);
        }
        out
    }

    /// A menu with no items in either view: remember it, so the reply can say how to get past it.
    unsafe fn note_blind_menu(&mut self, el: &IUIAutomationElement, kids: &[IUIAutomationElement]) {
        if kids.is_empty() && unsafe { el.CurrentControlType() }.is_ok_and(|t| t == UIA_MenuControlTypeId) {
            self.blind_menu = true;
        }
    }

    /// Tree mode. `depth` is the shown depth (folded layers do not add to it), `real` the actual nesting.
    unsafe fn visit(&mut self, el: &IUIAutomationElement, depth: u32, real: u32) {
        if self.nodes >= MAX_NODES {
            self.truncated = true;
            return;
        }
        self.nodes += 1;
        let mut n = unsafe { Node::read(el, true) };
        self.saw_document |= n.role == "Document";
        // A link's value is its URL: long, and rarely what the agent needs from a whole tree (find still shows it).
        if n.role == "Hyperlink" {
            n.value = None;
        }
        // Offscreen (scrolled away or hidden): left out unless asked for, counted, its children still walked. The
        // window itself always shows.
        let hide = real > 0 && n.offscreen && !self.offscreen && !n.is_empty_container();
        if hide {
            self.left_out += 1;
        }
        let fold = real > 0 && (n.is_empty_container() || hide);
        if !fold {
            let r = crate::refs::add(self.snap, el);
            let text = n.line();
            let _ = writeln!(self.out, "{}{r} {text}", "  ".repeat(depth as usize));
            if let Some((_, idx)) = crate::refs::parse(&r) {
                self.entries.push(Entry { who: (n.role.to_string(), n.name.clone(), n.id.clone()), text, idx, el: el.clone() });
            }
        }
        if real >= HARD_DEPTH {
            return;
        }
        let child_depth = if fold { depth } else { depth + 1 };
        if child_depth > self.max_depth {
            if unsafe { self.walker.GetFirstChildElement(el) }.is_ok() {
                let _ = writeln!(self.out, "{}...", "  ".repeat(child_depth as usize));
            }
            return;
        }
        let kids = unsafe { self.children(el) };
        unsafe { self.note_blind_menu(el, &kids) };
        for c in kids {
            unsafe { self.visit(&c, child_depth, real + 1) };
            if self.truncated {
                return;
            }
        }
    }

    /// Find mode: every match as one line, followed by its named ancestors nearest first.
    unsafe fn search(&mut self, el: &IUIAutomationElement, real: u32) {
        if self.nodes >= FIND_NODES || self.matches >= MAX_MATCHES {
            self.truncated = true;
            return;
        }
        self.nodes += 1;
        let n = unsafe { Node::read(el, false) };
        self.saw_document |= n.role == "Document";
        if self.find.as_deref().is_some_and(|f| n.matches(f)) {
            let full = unsafe { Node::read(el, true) };
            let r = crate::refs::add(self.snap, el);
            let _ = write!(self.out, "{r} {}", full.line());
            if !self.path.is_empty() {
                let near: Vec<&str> = self.path.iter().rev().take(3).map(String::as_str).collect();
                let _ = write!(self.out, "  in {}", near.join(" < "));
            }
            self.out.push('\n');
            self.matches += 1;
        }
        if real >= FIND_DEPTH {
            return;
        }
        let named = !n.name.is_empty();
        if named {
            self.path.push(n.label());
        }
        let kids = unsafe { self.children(el) };
        unsafe { self.note_blind_menu(el, &kids) };
        for c in kids {
            unsafe { self.search(&c, real + 1) };
            if self.truncated {
                break;
            }
        }
        if named {
            self.path.pop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Node;

    fn node(role: &'static str, name: &str, id: &str) -> Node {
        Node { role, name: name.into(), id: id.into(), ..Default::default() }
    }

    #[test]
    fn only_nameless_layout_nodes_fold() {
        assert!(node("Pane", "", "").is_empty_container());
        assert!(node("Group", "", "").is_empty_container());
        assert!(!node("Pane", "Toolbar", "").is_empty_container());
        assert!(!node("Pane", "", "view_25").is_empty_container());
        assert!(!node("Button", "", "").is_empty_container());
        let mut with_value = node("Pane", "", "");
        with_value.value = Some("x".into());
        assert!(!with_value.is_empty_container());
    }

    #[test]
    fn find_matches_name_or_id_ignoring_case() {
        let n = node("Button", "Press me", "press");
        assert!(n.matches("press m") && n.matches("press") && !n.matches("double"));
        assert!(node("Edit", "", "FieldBox").matches("fieldbox"));
    }

    #[test]
    fn lines_and_labels() {
        let mut n = node("Button", "Save \"all\"", "btn");
        n.rect = Some((1, 2, 3, 4));
        n.disabled = true;
        assert_eq!(n.line(), r#"Button "Save \"all\"" id="btn" disabled [1,2,3,4]"#);
        let long = node("Document", &"x".repeat(60), "");
        assert_eq!(long.label(), format!("Document \"{}\"...", "x".repeat(40)));
    }
}
