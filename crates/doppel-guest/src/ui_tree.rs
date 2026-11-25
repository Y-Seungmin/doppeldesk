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
/// Of those, what open popups may use: the rest is kept for the window asked for.
const POPUP_LINES: usize = 600;
/// Find mode prints little, so it may look at far more of the tree.
const FIND_NODES: usize = 5000;
/// Controls tree mode looks at: offscreen ones left out still cost a look, so this is apart from the line limit
/// (800 hidden controls ahead of a visible one must not use it up).
const WALK_NODES: usize = 3000;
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
/// its own). Not the window at its middle, which may be another program's window covering it. The control's own
/// window is taken as it is; among ancestors' windows, one inside a shown top-level window comes first (see below).
pub fn native_window_of(el: &IUIAutomationElement) -> Option<HWND> {
    let uia = UIA.with(|u| u.clone())?;
    unsafe {
        let walker = uia.RawViewWalker().ok()?;
        let mut cur = el.clone();
        let mut first = None;
        // Up to the desktop (a bound only against a provider whose parents never end).
        for step in 0..1024 {
            // A window that is part of a shown top-level window first. Edge can leave a page's element pointing at a
            // render window it has parked in a hidden, disabled top-level window (after offering to translate the
            // page, 2026-11-25): taking that one made a ref click "blocked by a modal" with nothing modal open.
            // When no such window is found, the first one (so a really disabled window still blocks the click).
            if let Ok(h) = cur.CurrentNativeWindowHandle()
                && !h.is_invalid()
            {
                // The control's own window is the one a click on it is judged by, shown or not: only a window
                // borrowed from an ancestor (a page element has none of its own) can be a parked one.
                if step == 0 {
                    return Some(HWND(h.0));
                }
                let root = windows::Win32::UI::WindowsAndMessaging::GetAncestor(
                    HWND(h.0),
                    windows::Win32::UI::WindowsAndMessaging::GA_ROOT,
                );
                if crate::windows_list::shown(root) {
                    return Some(HWND(h.0));
                }
                first.get_or_insert(HWND(h.0));
            }
            match walker.GetParentElement(&cur) {
                Ok(p) => cur = p,
                Err(_) => break,
            }
        }
        first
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
    /// Tree mode stopped going down at the nesting limit somewhere (a `...` line marks each place).
    pub too_deep: bool,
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
    find: Option<String>,
    out: String,
    nodes: usize,
    matches: usize,
    truncated: bool,
    path: Vec<String>,
    saw_document: bool,
    /// Saw a menu that lists no items to UI Automation (legacy WinForms tool strip drop-downs).
    blind_menu: bool,
    snap: u32,
}

/// Where tree mode takes its controls from: UI Automation, or a made-up tree in the tests.
trait TreeSource {
    type El;
    /// Role, name, id, value, state and rectangle.
    fn read(&self, el: &Self::El) -> Node;
    fn first_child(&self, el: &Self::El) -> Option<Self::El>;
    fn next_sibling(&self, el: &Self::El) -> Option<Self::El>;
    /// A ref for the line about to be printed ("@4.12").
    fn add_ref(&self, el: &Self::El) -> String;
}

/// UI Automation's control view; a menu that lists nothing there is read from the raw view (legacy WinForms tool
/// strip drop-downs list their items only there), and one that lists nothing in either is noted.
struct UiaSource {
    walker: IUIAutomationTreeWalker,
    raw: IUIAutomationTreeWalker,
    snap: u32,
    blind_menu: std::cell::Cell<bool>,
}

impl TreeSource for UiaSource {
    /// The element, and whether its siblings come from the raw view.
    type El = (IUIAutomationElement, bool);

    fn read(&self, el: &Self::El) -> Node {
        unsafe { Node::read(&el.0, true) }
    }

    fn first_child(&self, el: &Self::El) -> Option<Self::El> {
        if let Ok(c) = unsafe { self.walker.GetFirstChildElement(&el.0) } {
            return Some((c, false));
        }
        if !unsafe { el.0.CurrentControlType() }.is_ok_and(|t| t == UIA_MenuControlTypeId) {
            return None;
        }
        let raw = unsafe { self.raw.GetFirstChildElement(&el.0) }.ok().map(|c| (c, true));
        if raw.is_none() {
            self.blind_menu.set(true);
        }
        raw
    }

    fn next_sibling(&self, el: &Self::El) -> Option<Self::El> {
        let w = if el.1 { &self.raw } else { &self.walker };
        unsafe { w.GetNextSiblingElement(&el.0) }.ok().map(|c| (c, el.1))
    }

    fn add_ref(&self, el: &Self::El) -> String {
        crate::refs::add(self.snap, &el.0)
    }
}

/// Where a control sits in tree mode: `indent`, the printed indentation (a folded container or a left-out
/// offscreen control gives its place to its children), and `level`, what the depth limit counts (a left-out
/// offscreen control is a level, as it is with offscreen: true; a folded container is not).
#[derive(Clone, Copy)]
struct Pos {
    indent: u32,
    level: u32,
}

/// Tree mode: one line per control, offscreen ones left out unless asked for.
struct TreeWalk {
    max_depth: u32,
    /// List offscreen controls too.
    offscreen: bool,
    max_lines: usize,
    max_nodes: usize,
    out: String,
    /// Lines printed, `...` lines included.
    lines: usize,
    /// Controls looked at.
    nodes: usize,
    truncated: bool,
    /// Offscreen controls that would have had a line and were left out.
    left_out: usize,
    saw_document: bool,
    /// Stopped going down at the nesting limit (HARD_DEPTH) somewhere.
    too_deep: bool,
    /// The indentation of the `...` line printed last, while no other line came after it: left-out siblings that
    /// all reach the depth limit share one.
    last_more: Option<u32>,
}

impl TreeWalk {
    fn new(max_depth: u32, offscreen: bool) -> TreeWalk {
        TreeWalk {
            max_depth,
            offscreen,
            max_lines: MAX_NODES,
            max_nodes: WALK_NODES,
            out: String::new(),
            lines: 0,
            nodes: 0,
            truncated: false,
            left_out: 0,
            saw_document: false,
            too_deep: false,
            last_more: None,
        }
    }

    fn print(&mut self, indent: u32, text: &str) -> bool {
        if self.lines >= self.max_lines {
            self.truncated = true;
            return false;
        }
        self.lines += 1;
        let _ = writeln!(self.out, "{}{text}", "  ".repeat(indent as usize));
        true
    }

    /// The open popups in front of a window (they are usually what the agent just opened), then the window. Popups
    /// get at most POPUP_LINES of the lines, so a long drop-down never leaves the window asked for out; whatever
    /// stops at a limit marks the reply as stopped at the node limit.
    fn window<S: TreeSource>(&mut self, s: &S, popups: &[S::El], root: &S::El) {
        let top = Pos { indent: 0, level: 0 };
        let all = self.max_lines;
        self.max_lines = all.min(POPUP_LINES);
        let mut cut = false;
        for p in popups {
            // No room left for this popup (or its heading): it is cut too.
            if !self.print(0, "(open popup in front of the window:)") {
                cut = true;
                break;
            }
            self.visit(s, p, top, 0);
            cut |= self.truncated;
            self.truncated = false;
        }
        self.max_lines = all;
        self.visit(s, root, top, 0);
        self.truncated |= cut;
    }

    /// `real` is the actual nesting.
    fn visit<S: TreeSource>(&mut self, s: &S, el: &S::El, pos: Pos, real: u32) {
        if self.lines >= self.max_lines || self.nodes >= self.max_nodes {
            self.truncated = true;
            return;
        }
        self.nodes += 1;
        let mut n = s.read(el);
        self.saw_document |= n.role == "Document";
        // A link's value is its URL: long, and rarely what the agent needs from a whole tree (find still shows it).
        if n.role == "Hyperlink" {
            n.value = None;
        }
        // Offscreen (scrolled away or hidden): left out unless asked for, counted, its children still walked. The
        // window itself always shows.
        let fold = real > 0 && n.is_empty_container();
        let hide = real > 0 && n.offscreen && !self.offscreen && !fold;
        if hide {
            self.left_out += 1;
        }
        let kids = if fold {
            Pos { indent: pos.indent, level: pos.level }
        } else if hide {
            Pos { indent: pos.indent, level: pos.level + 1 }
        } else {
            let line = format!("{} {}", s.add_ref(el), n.line());
            if !self.print(pos.indent, &line) {
                return;
            }
            self.last_more = None;
            Pos { indent: pos.indent + 1, level: pos.level + 1 }
        };
        let mut child = s.first_child(el);
        // Past the depth asked for, or nested deeper than this walk goes at all: a `...` line says there is more.
        let too_deep = real >= HARD_DEPTH;
        if too_deep || kids.level > self.max_depth {
            if child.is_some() {
                self.too_deep |= too_deep;
                if self.last_more != Some(kids.indent) {
                    if !self.print(kids.indent, "...") {
                        return;
                    }
                    self.last_more = Some(kids.indent);
                }
            }
            return;
        }
        // One sibling at a time, so the limits stop the walk before the rest is even listed.
        while let Some(c) = child {
            self.visit(s, &c, kids, real + 1);
            if self.truncated {
                return;
            }
            child = s.next_sibling(&c);
        }
    }
}

/// `window`: case-insensitive title substring, front-most match first; None = the foreground window.
/// `offscreen`: tree mode also lists controls UI Automation reports as offscreen (by default they are left out and
/// counted; their children are still walked, so an onscreen child shows).
pub fn tree(window: Option<&str>, depth: u32, find: Option<&str>, offscreen: bool) -> Result<Tree, String> {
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
        let candidates = crate::windows_list::popups_of(hwnd);
        // Each candidate checked costs a few reads: they count toward the walk limit like controls looked at.
        let checked = candidates.len();
        let popups: Vec<IUIAutomationElement> = candidates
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
        // Controls tree mode may still look at in this request, over all tries.
        let mut budget = WALK_NODES.saturating_sub(checked);
        let snap = crate::refs::begin();
        loop {
            crate::refs::clear(snap);
            if find.is_none() {
                let src = UiaSource { walker: walker.clone(), raw: raw.clone(), snap, blind_menu: std::cell::Cell::new(false) };
                let mut t = TreeWalk::new(depth, offscreen);
                t.max_nodes = budget;
                let pops: Vec<_> = popups.iter().map(|p| (p.clone(), false)).collect();
                t.window(&src, &pops, &(root.clone(), false));
                tries += 1;
                budget -= t.nodes.min(budget);
                // A walk that ran into a limit is not tried again: the limits are per request, not per try.
                if !chromium || t.saw_document || t.truncated || budget == 0 || tries >= CHROMIUM_TRIES {
                    let minimized = windows::Win32::UI::WindowsAndMessaging::IsIconic(hwnd).as_bool();
                    let blind_menu = src.blind_menu.get();
                    return Ok(Tree {
                        text: t.out,
                        nodes: t.nodes,
                        truncated: t.truncated,
                        minimized,
                        blind_menu,
                        left_out: t.left_out,
                        too_deep: t.too_deep,
                    });
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
                continue;
            }
            let mut w = Walk {
                walker: walker.clone(),
                raw: raw.clone(),
                find: find.clone(),
                out: String::new(),
                nodes: 0,
                matches: 0,
                truncated: false,
                path: Vec::new(),
                saw_document: false,
                blind_menu: false,
                snap,
            };
            // Its open menus and drop-downs first: they are in front, and usually what the agent just opened.
            for pe in &popups {
                w.search(pe, 0);
            }
            w.search(&root, 0);
            tries += 1;
            if !chromium || w.saw_document || tries >= CHROMIUM_TRIES {
                let minimized = windows::Win32::UI::WindowsAndMessaging::IsIconic(hwnd).as_bool();
                return Ok(Tree { text: w.out, nodes: w.nodes, truncated: w.truncated, minimized, blind_menu: w.blind_menu, left_out: 0, too_deep: false });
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

    /// A made-up tree: each control's node, its parent, its children; counts sibling lookups.
    struct Fake {
        nodes: Vec<(Node, Option<usize>, Vec<usize>)>,
        siblings: std::cell::Cell<usize>,
    }

    impl Fake {
        fn new(root: Node) -> Fake {
            Fake { nodes: vec![(root, None, Vec::new())], siblings: std::cell::Cell::new(0) }
        }
        fn add(&mut self, parent: usize, n: Node) -> usize {
            self.nodes.push((n, Some(parent), Vec::new()));
            let i = self.nodes.len() - 1;
            self.nodes[parent].2.push(i);
            i
        }
        fn off(role: &'static str, name: &str) -> Node {
            Node { offscreen: true, ..node(role, name, "") }
        }
    }

    impl super::TreeSource for Fake {
        type El = usize;
        fn read(&self, el: &usize) -> Node {
            let n = &self.nodes[*el].0;
            Node { role: n.role, name: n.name.clone(), id: n.id.clone(), value: n.value.clone(), offscreen: n.offscreen, ..Default::default() }
        }
        fn first_child(&self, el: &usize) -> Option<usize> {
            self.nodes[*el].2.first().copied()
        }
        fn next_sibling(&self, el: &usize) -> Option<usize> {
            self.siblings.set(self.siblings.get() + 1);
            let kids = &self.nodes[self.nodes[*el].1?].2;
            kids.get(kids.iter().position(|k| k == el)? + 1).copied()
        }
        fn add_ref(&self, el: &usize) -> String {
            format!("@1.{el}")
        }
    }

    fn walk(f: &Fake, depth: u32, offscreen: bool) -> super::TreeWalk {
        let mut t = super::TreeWalk::new(depth, offscreen);
        t.visit(f, &0, super::Pos { indent: 0, level: 0 }, 0);
        t
    }

    /// Visible group A, offscreen group B, onscreen button C inside B.
    fn a_b_c() -> Fake {
        let mut f = Fake::new(node("Window", "W", ""));
        f.add(0, node("Group", "A", ""));
        let b = f.add(0, Fake::off("Group", "B"));
        f.add(b, node("Button", "C", ""));
        f
    }

    #[test]
    fn a_child_of_a_left_out_parent_takes_its_place_not_the_sibling_above() {
        let t = walk(&a_b_c(), 6, false);
        assert_eq!(t.out, "@1.0 Window \"W\"\n  @1.1 Group \"A\"\n  @1.3 Button \"C\"\n");
        assert_eq!(t.left_out, 1);
        // With offscreen: true, B shows and C is under it.
        let t = walk(&a_b_c(), 6, true);
        assert_eq!(t.out, "@1.0 Window \"W\"\n  @1.1 Group \"A\"\n  @1.2 Group \"B\" offscreen\n    @1.3 Button \"C\"\n");
    }

    #[test]
    fn at_the_depth_limit_a_left_out_parent_still_says_there_is_more() {
        // depth 1: B is a level, so C (level 2) is past it, as with offscreen: true; the `...` takes B's place.
        let t = walk(&a_b_c(), 1, false);
        assert_eq!(t.out, "@1.0 Window \"W\"\n  @1.1 Group \"A\"\n  ...\n");
        let t = walk(&a_b_c(), 1, true);
        assert_eq!(t.out, "@1.0 Window \"W\"\n  @1.1 Group \"A\"\n  @1.2 Group \"B\" offscreen\n    ...\n");
    }

    #[test]
    fn left_out_siblings_at_the_depth_limit_share_one_more_line() {
        let mut f = Fake::new(node("Window", "W", ""));
        f.add(0, node("Group", "A", ""));
        for i in 0..5 {
            let b = f.add(0, Fake::off("Group", &format!("B{i}")));
            f.add(b, node("Button", "x", ""));
        }
        let d = f.add(0, node("Group", "D", ""));
        f.add(d, node("Button", "y", ""));
        let b = f.add(0, Fake::off("Group", "E"));
        f.add(b, node("Button", "z", ""));
        let t = walk(&f, 1, false);
        // One `...` for B0-B4 (in their place, after A), D's own under D, one for E after D's.
        assert_eq!(t.out, "@1.0 Window \"W\"\n  @1.1 Group \"A\"\n  ...\n  @1.12 Group \"D\"\n    ...\n  ...\n");
        assert_eq!(t.left_out, 6);
    }

    #[test]
    fn nesting_past_the_hard_limit_is_marked_not_dropped() {
        // Window, then nameless groups (folded, so shown depth stays 1), then Save.
        let chain = |groups: usize| {
            let mut f = Fake::new(node("Window", "W", ""));
            let mut at = 0;
            for _ in 0..groups {
                at = f.add(at, node("Group", "", ""));
            }
            f.add(at, node("Button", "Save", ""));
            f
        };
        let t = walk(&chain(super::HARD_DEPTH as usize - 1), 1, false);
        assert_eq!(t.out, "@1.0 Window \"W\"\n  @1.100 Button \"Save\"\n");
        assert!(!t.too_deep);
        let t = walk(&chain(super::HARD_DEPTH as usize), 1, false);
        assert_eq!(t.out, "@1.0 Window \"W\"\n  ...\n");
        assert!(t.too_deep && t.lines == 2);
        // The `...` is a line like any other: with no room left, the walk says it stopped.
        let mut t = super::TreeWalk::new(1, false);
        t.max_lines = 1;
        t.visit(&chain(super::HARD_DEPTH as usize), &0, super::Pos { indent: 0, level: 0 }, 0);
        assert!(t.truncated && t.lines == 1);
    }

    #[test]
    fn a_long_popup_leaves_room_for_the_window() {
        let mut f = Fake::new(node("Window", "W", ""));
        f.add(0, node("Button", "Save", ""));
        let p = f.add(0, node("Menu", "Long", "")); // stands for a popup's top: walked from here on its own
        f.nodes[0].2.retain(|k| *k != p); // not a child of the window
        for i in 0..2000 {
            f.add(p, node("MenuItem", &format!("item {i}"), ""));
        }
        let mut t = super::TreeWalk::new(6, false);
        t.window(&f, &[p], &0);
        assert!(t.truncated, "the popup was cut, so the reply says it stopped");
        assert!(t.out.contains("Window \"W\"") && t.out.contains("Button \"Save\""), "{}", &t.out[t.out.len() - 200..]);
        assert!(t.lines <= super::MAX_NODES);
        // A short popup and the window both fit, nothing cut.
        let mut g = Fake::new(node("Window", "W", ""));
        let q = g.add(0, node("Menu", "Short", ""));
        g.nodes[0].2.retain(|k| *k != q);
        g.add(q, node("MenuItem", "one", ""));
        let mut t = super::TreeWalk::new(6, false);
        t.window(&g, &[q], &0);
        assert!(!t.truncated);
        assert_eq!(t.out, "(open popup in front of the window:)\n@1.1 Menu \"Short\"\n  @1.2 MenuItem \"one\"\n@1.0 Window \"W\"\n");
    }

    #[test]
    fn the_top_line_shows_even_when_offscreen() {
        // The window (or an open popup's top) is context for what follows: printed, marked, not counted as left out.
        let mut f = Fake::new(Fake::off("Window", "W"));
        let b = f.add(0, Fake::off("Group", "B"));
        f.add(b, node("Button", "C", ""));
        let t = walk(&f, 6, false);
        assert_eq!(t.out, "@1.0 Window \"W\" offscreen\n  @1.2 Button \"C\"\n");
        assert_eq!(t.left_out, 1);
    }

    #[test]
    fn more_lines_count_toward_the_line_limit() {
        let mut f = Fake::new(node("Window", "W", ""));
        for i in 0..20 {
            let g = f.add(0, node("Group", &format!("G{i}"), ""));
            f.add(g, node("Button", "x", ""));
        }
        let mut t = super::TreeWalk::new(1, false);
        t.max_lines = 10;
        t.visit(&f, &0, super::Pos { indent: 0, level: 0 }, 0);
        assert!(t.truncated);
        assert_eq!(t.out.lines().count(), 10);
    }

    #[test]
    fn the_walk_limit_stops_before_listing_the_rest_of_the_siblings() {
        let mut f = Fake::new(node("Window", "W", ""));
        for _ in 0..10_000 {
            f.add(0, Fake::off("Button", "hidden"));
        }
        f.add(0, node("Button", "Save", ""));
        let mut t = super::TreeWalk::new(6, false);
        t.max_nodes = 3000;
        t.visit(&f, &0, super::Pos { indent: 0, level: 0 }, 0);
        assert!(t.truncated);
        assert_eq!(t.nodes, 3000);
        assert!(f.siblings.get() <= 3000, "{} sibling lookups", f.siblings.get());
        // Hidden controls do not use up the line limit: with room to walk, Save shows after 10,000 left out.
        let mut t = super::TreeWalk::new(6, false);
        t.max_nodes = 20_000;
        t.visit(&f, &0, super::Pos { indent: 0, level: 0 }, 0);
        assert!(!t.truncated && t.out.contains("Button \"Save\"") && t.lines == 2);
    }
}
