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
    CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationCacheRequest, IUIAutomationCondition, IUIAutomationElement,
    IUIAutomationElementArray, IUIAutomationTreeWalker, IUIAutomationValuePattern, TreeScope_Subtree, UIA_AutomationIdPropertyId,
    UIA_BoundingRectanglePropertyId, UIA_ControlTypePropertyId, UIA_IsEnabledPropertyId, UIA_IsOffscreenPropertyId,
    UIA_EditControlTypeId, UIA_IsPasswordPropertyId, UIA_IsValuePatternAvailablePropertyId, UIA_MenuControlTypeId, UIA_NamePropertyId,
    UIA_NativeWindowHandlePropertyId, UIA_ValuePatternId, UIA_ValueValuePropertyId,
};

/// Lines in tree mode: enough for a busy dialog; for more, the agent narrows with depth or find.
const MAX_NODES: usize = 800;
/// Of those, what open popups may use: the rest is kept for the window asked for.
const POPUP_LINES: usize = 600;
/// Find mode prints little, so it may look at far more of the tree.
const FIND_NODES: usize = 5000;
/// Controls either mode may look at when the window came in one cached copy: the copy is already in hand, so this
/// bounds the reply's work, not the provider's (Wikipedia's 7,010 controls came in under 0.6 s).
const CACHED_NODES: usize = 20_000;
/// Popup windows in front of the window that are checked at most, front-most first.
const POPUP_CHECKS: usize = 32;
/// Controls tree mode looks at: offscreen ones left out still cost a look, so this is apart from the line limit
/// (800 hidden controls ahead of a visible one must not use it up).
const WALK_NODES: usize = 3000;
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
        // Needs CUIAutomation8: the older CUIAutomation has no IUIAutomation2.
        let Ok(u2) = windows::core::Interface::cast::<IUIAutomation2>(u) else { return };
        // How long a provider may take to answer at all, and one call to it: Windows' own 2 s and 20 s let one
        // app that hangs hold a tool for 20 s per call. Past these the call fails with UIA_E_TIMEOUT.
        unsafe {
            let _ = u2.SetConnectionTimeout(CONNECTION_MS);
            let _ = u2.SetTransactionTimeout(TRANSACTION_MS);
        }
        // Pattern calls (Invoke, SetValue...) move focus to the element first by default; on the hidden desktop that
        // held the app for 2 s before it acted.
        if crate::HIDDEN.load(std::sync::atomic::Ordering::Relaxed) {
            let _ = unsafe { u2.SetAutoSetFocus(false) };
        }
    });
}

/// The guest's UI Automation client.
pub fn uia() -> Option<IUIAutomation> {
    UIA.with(|u| u.clone())
}

/// UI Automation's time limits (`IUIAutomation2`), in milliseconds.
const CONNECTION_MS: u32 = 1000;
const TRANSACTION_MS: u32 = 3000;
/// How long a window's program has to answer WM_NULL before it is taken as not answering.
const ANSWER_MS: u32 = 1000;

/// Whether the thread of the window `h` takes messages now: WM_NULL, answered at once when Windows already knows
/// the thread hangs (SMTO_ABORTIFHUNG), after `ms` at most otherwise.
fn thread_answers_within(h: HWND, ms: u32) -> bool {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_NULL};
    unsafe { SendMessageTimeoutW(h, WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, ms, None).0 != 0 }
}

fn thread_answers(h: HWND) -> bool {
    thread_answers_within(h, ANSWER_MS)
}

/// Of the windows `all` (each with its thread), the first of each thread, in their order: one question per
/// thread tells whether it takes messages, however many windows it has.
fn one_of_each_thread<T: Copy>(all: &[(T, u32)]) -> Vec<T> {
    let mut seen: Vec<u32> = Vec::new();
    all.iter().filter(|(_, thread)| if seen.contains(thread) { false } else { seen.push(*thread); true }).map(|(w, _)| *w).collect()
}

/// Whether what UI Automation would ask about the window `h` takes messages now: its top-level window's thread,
/// and its own when that is another one (a child window of another UI thread hangs by itself). Asked before
/// UI Automation is: its first call into a thread that hangs waits out the whole time limit.
pub fn answers(h: HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, GetWindowThreadProcessId};
    let root = unsafe { GetAncestor(h, GA_ROOT) };
    let root = if root.is_invalid() { h } else { root };
    let thread = |w: HWND| unsafe { GetWindowThreadProcessId(w, None) };
    one_of_each_thread(&[(root, thread(root)), (h, thread(h))]).into_iter().all(thread_answers)
}

/// Whether the whole window `root` takes messages now: its own thread and every other thread that has a child
/// window in it, each asked once.
pub fn answers_all(root: HWND) -> bool {
    answers_all_within(root, ANSWER_MS)
}

/// `answers_all` with each thread given `ms` at most.
pub fn answers_all_within(root: HWND, ms: u32) -> bool {
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::UI::WindowsAndMessaging::{EnumChildWindows, GetWindowThreadProcessId};
    unsafe extern "system" fn collect(h: HWND, out: LPARAM) -> windows::core::BOOL {
        let out = unsafe { &mut *(out.0 as *mut Vec<(HWND, u32)>) };
        out.push((h, unsafe { GetWindowThreadProcessId(h, None) }));
        // What is told apart is threads, and no window has thousands of those; a window with very many children
        // is not walked to its end.
        (out.len() < 4096).into()
    }
    let mut all = vec![(root, unsafe { GetWindowThreadProcessId(root, None) })];
    unsafe {
        let _ = EnumChildWindows(Some(root), Some(collect), LPARAM(&mut all as *mut _ as isize));
    }
    one_of_each_thread(&all).into_iter().all(|h| thread_answers_within(h, ms))
}

/// The element of the window `h`. None also when its program does not answer (`answers`).
pub fn element_of(h: HWND) -> Option<IUIAutomationElement> {
    let uia = uia()?;
    if !answers(h) {
        return None;
    }
    unsafe { uia.ElementFromHandle(h) }.ok()
}

/// The element at the screen point (x, y). None also when the program of the window there does not answer.
pub fn element_at(x: i32, y: i32) -> Option<IUIAutomationElement> {
    use windows::Win32::Foundation::POINT;
    let uia = uia()?;
    let there = if crate::HIDDEN.load(std::sync::atomic::Ordering::Relaxed) {
        crate::hidden_input::window_at(x, y)
    } else {
        Some(unsafe { windows::Win32::UI::WindowsAndMessaging::WindowFromPoint(POINT { x, y }) }).filter(|h| !h.is_invalid())
    };
    if there.is_some_and(|h| !answers(h)) {
        return None;
    }
    unsafe { uia.ElementFromPoint(POINT { x, y }) }.ok()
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
        let desktop = uia.GetRootElement().ok();
        let mut cur = el.clone();
        let mut first = None;
        // Up to the desktop's own element (the count only stops a provider whose parents never reach it).
        for step in 0..4096 {
            if step > 0 && desktop.as_ref().is_some_and(|d| uia.CompareElements(d, &cur).is_ok_and(|b| b.as_bool())) {
                break;
            }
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
        let mut cur = element_at(x, y)?;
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
    /// A box that hides what it holds (`refs::keeps_secret`): its value is not read, the line says why.
    password: bool,
    /// It has a value that was not asked for yet (a copy of a window is made without the values, so that no
    /// password box is asked for its own): `TreeSource::value` reads it for a line that is written.
    value_later: bool,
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
                // Whether it hides what it holds is asked first: a password box says "password" with or without
                // anything in it, and nothing of what is in it.
                // The value itself is read for a line that is written (`value_later`), as from a cached copy.
                let has_value = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).is_ok();
                n.password = crate::refs::secret(el, has_value);
                n.value_later = has_value && !n.password;
                n.disabled = el.CurrentIsEnabled().is_ok_and(|b| !b.as_bool());
                n.offscreen = el.CurrentIsOffscreen().is_ok_and(|b| b.as_bool());
                n.rect = el.CurrentBoundingRectangle().ok().map(|r| (r.left, r.top, r.right - r.left, r.bottom - r.top));
            }
            n
        }
    }

    /// The same as read(el, true), from the element's cached properties (see `cache_request`): no cross-process
    /// call. The value is not among them: `value_later`.
    unsafe fn read_cached(el: &IUIAutomationElement) -> Node {
        unsafe {
            use windows::Win32::System::Variant::VT_BOOL;
            let role = el.CachedControlType().ok().and_then(|t| ROLES.get((t.0 - 50000) as usize).copied());
            // Asked without the default (Custom): a control that does not say its type counts as an edit box.
            let kind = el
                .GetCachedPropertyValueEx(UIA_ControlTypePropertyId, true)
                .ok()
                .filter(|v| v.vt() == windows::Win32::System::Variant::VT_I4)
                .and_then(|v| i32::try_from(&v).ok());
            let says = |id| el.GetCachedPropertyValueEx(id, true).ok().filter(|v| v.vt() == VT_BOOL).and_then(|v| bool::try_from(&v).ok());
            let has_value = says(UIA_IsValuePatternAvailablePropertyId) == Some(true);
            // As `refs::secret`, from the copy: what the control says (no default: see `refs::says_password`), and
            // for an edit box with a window of its own that window's class and style (asked of the system, not
            // the program).
            let password = {
                let edit = kind.is_none_or(|t| t == UIA_EditControlTypeId.0);
                let own = el.CachedNativeWindowHandle().ok().filter(|h| edit && !h.is_invalid());
                let by_style = own.is_some_and(|h| crate::refs::password_edit(HWND(h.0)));
                crate::refs::keeps_secret(edit, by_style, says(UIA_IsPasswordPropertyId).or((!has_value).then_some(false)))
            };
            Node {
                role: role.unwrap_or("Unknown"),
                name: el.CachedName().map(|b| b.to_string()).unwrap_or_default(),
                id: el.CachedAutomationId().map(|b| b.to_string()).unwrap_or_default(),
                value: None,
                password,
                value_later: has_value && !password,
                disabled: el.CachedIsEnabled().is_ok_and(|b| !b.as_bool()),
                offscreen: el.CachedIsOffscreen().is_ok_and(|b| b.as_bool()),
                rect: el.CachedBoundingRectangle().ok().map(|r| (r.left, r.top, r.right - r.left, r.bottom - r.top)),
            }
        }
    }

    fn is_empty_container(&self) -> bool {
        matches!(self.role, "Pane" | "Group" | "Custom") && self.name.is_empty() && self.id.is_empty() && self.value.is_none() && !self.value_later && !self.password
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
        if self.password {
            o.push_str(" password");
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

/// Where a walk takes its controls from: UI Automation, or a made-up tree in the tests.
trait TreeSource {
    type El;
    /// Role, name, id, value, state and rectangle.
    fn read(&self, el: &Self::El) -> Node;
    /// Role, name and id at least (what `find` matches and paths show); read() when that costs nothing more.
    fn brief(&self, el: &Self::El) -> Node {
        self.read(el)
    }
    /// The value of a control that read() left for later (`Node::value_later`); None: it has none, or an empty one.
    /// Err: it turned out to be a password box (nothing of it is told; its line says so).
    fn value(&self, _el: &Self::El) -> Result<Option<String>, ()> {
        Ok(None)
    }
    fn first_child(&self, el: &Self::El) -> Option<Self::El>;
    fn next_sibling(&self, el: &Self::El) -> Option<Self::El>;
    /// A ref for the line about to be printed ("@4.12").
    fn add_ref(&self, el: &Self::El) -> String;
}

/// A control as a walk meets it.
#[derive(Clone)]
enum UEl {
    /// From one cached copy of a window's control view: the element, and its place among its cached siblings (none
    /// for the top of the copy).
    Cached(IUIAutomationElement, Option<(IUIAutomationElementArray, i32)>),
    /// Read live, control by control; `true`: its siblings come from the raw view.
    Live(IUIAutomationElement, bool),
}

impl UEl {
    fn el(&self) -> &IUIAutomationElement {
        match self {
            UEl::Cached(e, _) | UEl::Live(e, _) => e,
        }
    }
}

/// UI Automation's control view, read with one cache request per window when the provider answers it (F4: control
/// by control costs ~1 ms per control on a Chromium page), else live. A menu that lists nothing in the control view
/// is read live from the raw view (legacy WinForms tool strip drop-downs list their items only there), and one that
/// lists nothing in either is noted.
struct UiaSource {
    walker: IUIAutomationTreeWalker,
    raw: IUIAutomationTreeWalker,
    snap: u32,
    blind_menu: std::cell::Cell<bool>,
    /// The properties a line shows, for the whole control view under an element; None: read live.
    request: Option<IUIAutomationCacheRequest>,
    /// Controls a cached try may still read live, under a menu read from the raw view (a live try is bound by its
    /// walk's own limit).
    live_left: std::cell::Cell<usize>,
    /// There were more than that: the rest were not read.
    live_cut: std::cell::Cell<bool>,
}

impl UiaSource {
    /// The top of a walk as the whole control view under `el` in one cached request; None: it has to be read live.
    fn cached(&self, el: &IUIAutomationElement) -> Option<UEl> {
        let c = unsafe { el.BuildUpdatedCache(self.request.as_ref()?) }.ok()?;
        Some(UEl::Cached(c, None))
    }

    /// The first raw-view child of a menu that lists none in the control view; none in either: a blind menu.
    fn raw_menu_child(&self, el: &IUIAutomationElement) -> Option<UEl> {
        if self.live_spent() {
            return None;
        }
        let raw = unsafe { self.raw.GetFirstChildElement(el) }.ok().map(|c| UEl::Live(c, true));
        if raw.is_none() {
            self.blind_menu.set(true);
        }
        raw.filter(|_| self.live_one())
    }

    /// Nothing more may be read live: UI Automation is not even asked (each such call can be slow, and there may be
    /// thousands of menus left). The reply is marked as cut, since what was not looked at may have held something.
    fn live_spent(&self) -> bool {
        let spent = self.live_left.get() == 0;
        self.live_cut.set(self.live_cut.get() || spent);
        spent
    }

    /// Whether one more control may be read live; past the limit the reply is marked as cut.
    fn live_one(&self) -> bool {
        let left = self.live_left.get();
        self.live_cut.set(self.live_cut.get() || left == 0);
        self.live_left.set(left.saturating_sub(1));
        left > 0
    }
}

/// The cache request for one walk: the control view, with what Node::read reads.
fn cache_request(uia: &IUIAutomation, view: &IUIAutomationCondition) -> Option<IUIAutomationCacheRequest> {
    unsafe {
        let cr = uia.CreateCacheRequest().ok()?;
        for id in [
            UIA_ControlTypePropertyId,
            UIA_NamePropertyId,
            UIA_AutomationIdPropertyId,
            // Not the values: asking for them would ask every password box for its own before it is known to
            // be one. Whether there is one to ask for, and whether the control is a password box.
            UIA_IsValuePatternAvailablePropertyId,
            UIA_IsPasswordPropertyId,
            UIA_NativeWindowHandlePropertyId,
            UIA_IsEnabledPropertyId,
            UIA_IsOffscreenPropertyId,
            UIA_BoundingRectanglePropertyId,
        ] {
            cr.AddProperty(id).ok()?;
        }
        cr.SetTreeScope(TreeScope_Subtree).ok()?;
        cr.SetTreeFilter(view).ok()?;
        Some(cr)
    }
}

impl TreeSource for UiaSource {
    type El = UEl;

    fn read(&self, el: &UEl) -> Node {
        match el {
            UEl::Cached(e, _) => unsafe { Node::read_cached(e) },
            UEl::Live(e, _) => unsafe { Node::read(e, true) },
        }
    }

    fn value(&self, el: &UEl) -> Result<Option<String>, ()> {
        let (UEl::Cached(e, _) | UEl::Live(e, _)) = el;
        // Asked of the control as it is now, not of the copy: it may have become a password box since.
        crate::refs::unless_secret(e, || {
            unsafe { e.GetCurrentPropertyValueEx(UIA_ValueValuePropertyId, true) }
                .ok()
                .filter(|v| v.vt() == windows::Win32::System::Variant::VT_BSTR)
                .and_then(|v| windows::core::BSTR::try_from(&v).ok())
                .map(|b| b.to_string())
        })
        .map(|v| v.filter(|v| !v.is_empty()))
    }

    fn brief(&self, el: &UEl) -> Node {
        match el {
            UEl::Cached(e, _) => unsafe { Node::read_cached(e) },
            UEl::Live(e, _) => unsafe { Node::read(e, false) },
        }
    }

    fn first_child(&self, el: &UEl) -> Option<UEl> {
        match el {
            UEl::Cached(e, _) => {
                if let Ok(kids) = unsafe { e.GetCachedChildren() }
                    && unsafe { kids.Length() }.is_ok_and(|n| n > 0)
                    && let Ok(c) = unsafe { kids.GetElement(0) }
                {
                    return Some(UEl::Cached(c, Some((kids, 0))));
                }
                if !unsafe { e.CachedControlType() }.is_ok_and(|t| t == UIA_MenuControlTypeId) {
                    return None;
                }
                self.raw_menu_child(e)
            }
            UEl::Live(e, _) => {
                if self.live_spent() {
                    return None;
                }
                if let Ok(c) = unsafe { self.walker.GetFirstChildElement(e) } {
                    return self.live_one().then_some(UEl::Live(c, false));
                }
                if !unsafe { e.CurrentControlType() }.is_ok_and(|t| t == UIA_MenuControlTypeId) {
                    return None;
                }
                self.raw_menu_child(e)
            }
        }
    }

    fn next_sibling(&self, el: &UEl) -> Option<UEl> {
        match el {
            UEl::Cached(_, Some((kids, i))) => {
                let next = i + 1;
                if next >= unsafe { kids.Length() }.unwrap_or(0) {
                    return None;
                }
                unsafe { kids.GetElement(next) }.ok().map(|c| UEl::Cached(c, Some((kids.clone(), next))))
            }
            UEl::Cached(_, None) => None,
            UEl::Live(e, raw) => {
                if self.live_spent() {
                    return None;
                }
                let w = if *raw { &self.raw } else { &self.walker };
                unsafe { w.GetNextSiblingElement(e) }.ok().map(|c| UEl::Live(c, *raw)).filter(|_| self.live_one())
            }
        }
    }

    fn add_ref(&self, el: &UEl) -> String {
        crate::refs::add(self.snap, el.el())
    }
}

/// The open popups in front of a window, front-most first.
struct Popups<E> {
    tops: Vec<E>,
    /// There were more popup windows than POPUP_CHECKS: the rest were not looked at.
    unread: bool,
}

/// The popup windows that get checked, front-most first, and whether some are left unchecked.
fn checked_popups<T>(mut all: Vec<T>) -> (Vec<T>, bool) {
    let unread = all.len() > POPUP_CHECKS;
    all.truncate(POPUP_CHECKS);
    (all, unread)
}

/// Of `n` controls or matches, what open popups may use: a quarter (rounded up) is kept for the window asked for.
fn popup_share(n: usize) -> usize {
    n - n.div_ceil(4)
}

/// The controls one request has looked at so far, over all its tries (a Chromium window may be read several times).
struct Spent {
    all: usize,
    popups: usize,
}

impl Spent {
    /// What the next try may look at under `limit` (which depends on how that try reads): in all, and of that in
    /// popups. Popups get three quarters of the limit over the whole request, and of what this try has left.
    fn left(&self, limit: usize) -> (usize, usize) {
        let all = limit.saturating_sub(self.all);
        (all, popup_share(limit).saturating_sub(self.popups).min(popup_share(all)))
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
    /// Of max_nodes, what open popups may use.
    max_popup_nodes: usize,
    out: String,
    /// Lines printed, `...` lines included.
    lines: usize,
    /// Controls looked at.
    nodes: usize,
    /// Of those, in open popups.
    popup_nodes: usize,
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
            max_popup_nodes: popup_share(WALK_NODES),
            out: String::new(),
            lines: 0,
            nodes: 0,
            popup_nodes: 0,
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
    /// get at most POPUP_LINES of the lines and max_popup_nodes of the controls looked at, so a long drop-down never
    /// leaves the window asked for out; whatever is cut (popups not read at all included) marks the reply as stopped
    /// at the node limit.
    fn window<S: TreeSource>(&mut self, s: &S, popups: &Popups<S::El>, root: &S::El) {
        let top = Pos { indent: 0, level: 0 };
        let (all, all_nodes) = (self.max_lines, self.max_nodes);
        self.max_lines = all.min(POPUP_LINES);
        self.max_nodes = all_nodes.min(self.max_popup_nodes);
        let mut cut = popups.unread;
        for p in &popups.tops {
            // A popup shows only with room for its heading and its top line; without, it and the rest are cut.
            if self.lines + 2 > self.max_lines || self.nodes >= self.max_nodes {
                cut = true;
                break;
            }
            self.print(0, "(open popup in front of the window:)");
            self.visit(s, p, top, 0);
            if self.truncated {
                cut = true;
                break;
            }
        }
        self.truncated = false;
        self.popup_nodes = self.nodes;
        self.max_lines = all;
        self.max_nodes = all_nodes;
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
            (n.value, n.value_later) = (None, false);
        }
        // A value left for later is read now, unless the control gets no line whatever it holds (offscreen and
        // not asked for). A nameless container is asked all the same: whether it has a value decides whether it
        // folds away (its children take its place) or is left out (they go one level down).
        let nameless_box = matches!(n.role, "Pane" | "Group" | "Custom") && n.name.is_empty() && n.id.is_empty();
        let unseen = real > 0 && n.offscreen && !self.offscreen && !nameless_box;
        if std::mem::take(&mut n.value_later) && !unseen {
            match s.value(el) {
                Ok(v) => n.value = v,
                Err(()) => n.password = true,
            }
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
        if !answers_all(hwnd) {
            // Only the hidden desktop's picture is made of each window's own drawing; the Sandbox's is the screen.
            let shot = if crate::HIDDEN.load(std::sync::atomic::Ordering::Relaxed) { "; a screenshot shows it as a grey box until it answers" } else { "" };
            return Err(format!(
                "\"{}\" does not answer (its program is busy or hangs); nothing was read. Wait and try again \
                 (wait_for with control= waits for it), or close it with the window tool{shot}",
                crate::windows_list::title_of(hwnd)
            ));
        }
        let root = uia.ElementFromHandle(HWND(hwnd.0)).map_err(|e| format!("window: {e}"))?;
        let walker = uia.ControlViewWalker().map_err(|e| e.to_string())?;
        let raw = uia.RawViewWalker().map_err(|e| e.to_string())?;
        let desktop = uia.GetRootElement().map_err(|e| e.to_string())?;
        // Popups UI Automation does not already place under the window (it does for owned WinForms drop-downs),
        // and only ones with something in them: the IME indicator and menu shadows are empty panes. At most
        // POPUP_CHECKS, front-most first; each checked one counts toward the walk limit like a control looked at,
        // and any left unchecked make the reply say it stopped.
        let (candidates, unread) = checked_popups(crate::windows_list::popups_of(hwnd));
        let checked = candidates.len();
        let popups: Vec<IUIAutomationElement> = candidates
            .into_iter()
            .filter_map(element_of)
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
        let view = uia.ControlViewCondition().map_err(|e| e.to_string())?;
        let src = UiaSource {
            walker,
            raw,
            snap: 0,
            blind_menu: std::cell::Cell::new(false),
            request: cache_request(&uia, &view),
            live_left: std::cell::Cell::new(0),
            live_cut: std::cell::Cell::new(false),
        };
        let mut tries = 0;
        // The limits are per request: every try takes what the earlier ones looked at off its own limit.
        let live = if find.is_some() { FIND_NODES } else { WALK_NODES };
        let mut spent = Spent { all: checked, popups: checked };
        let snap = crate::refs::begin();
        let src = UiaSource { snap, ..src };
        loop {
            crate::refs::clear(snap);
            src.blind_menu.set(false);
            // One try reads the window and its popups the same way: all from cached copies, or (when one of the
            // requests fails) all live, under the live limit.
            let cached = src.cached(&root).and_then(|top| Some((top, popups.iter().map(|p| src.cached(p)).collect::<Option<Vec<_>>>()?)));
            let from_cache = cached.is_some();
            let (top, tops, limit) = match cached {
                Some((top, tops)) => (top, tops, CACHED_NODES),
                None => (UEl::Live(root.clone(), false), popups.iter().map(|p| UEl::Live(p.clone(), false)).collect(), live),
            };
            let pops = Popups { tops, unread };
            let (left, popup_left) = spent.left(limit);
            // Controls read live inside a cached try (under a raw-view menu): no more than a live try could read.
            src.live_left.set(if from_cache { live.saturating_sub(spent.all) } else { usize::MAX });
            src.live_cut.set(false);
            tries += 1;
            let minimized = windows::Win32::UI::WindowsAndMessaging::IsIconic(hwnd).as_bool();
            // A try that ran into a limit is the last, and so is one after which the next might read live past the
            // live limit.
            let last = |saw_document: bool, truncated: bool, spent: &Spent| {
                !chromium || saw_document || truncated || spent.all >= live || tries >= CHROMIUM_TRIES
            };
            if let Some(f) = &find {
                let mut w = FindWalk::new(f.clone());
                (w.max_nodes, w.max_popup_nodes) = (left, popup_left);
                w.window(&src, &pops, &top);
                spent = Spent { all: spent.all + w.nodes, popups: spent.popups + w.popup_nodes };
                let truncated = w.truncated || src.live_cut.get();
                if last(w.saw_document, truncated, &spent) {
                    let blind_menu = src.blind_menu.get();
                    return Ok(Tree { text: w.out, nodes: w.nodes, truncated, minimized, blind_menu, left_out: 0, too_deep: w.too_deep });
                }
            } else {
                let mut t = TreeWalk::new(depth, offscreen);
                (t.max_nodes, t.max_popup_nodes) = (left, popup_left);
                t.window(&src, &pops, &top);
                spent = Spent { all: spent.all + t.nodes, popups: spent.popups + t.popup_nodes };
                let truncated = t.truncated || src.live_cut.get();
                if last(t.saw_document, truncated, &spent) {
                    let blind_menu = src.blind_menu.get();
                    return Ok(Tree {
                        text: t.out,
                        nodes: t.nodes,
                        truncated,
                        minimized,
                        blind_menu,
                        left_out: t.left_out,
                        too_deep: t.too_deep,
                    });
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }
}

/// Find mode: every match as one line, followed by its named ancestors nearest first.
struct FindWalk {
    find: String,
    max_nodes: usize,
    /// Of max_nodes, what open popups may use.
    max_popup_nodes: usize,
    max_matches: usize,
    out: String,
    /// Controls looked at.
    nodes: usize,
    /// Of those, in open popups.
    popup_nodes: usize,
    matches: usize,
    truncated: bool,
    /// Stopped going down at the nesting limit (HARD_DEPTH) somewhere.
    too_deep: bool,
    path: Vec<String>,
    saw_document: bool,
}

impl FindWalk {
    fn new(find: String) -> FindWalk {
        FindWalk {
            find,
            max_nodes: FIND_NODES,
            max_popup_nodes: popup_share(FIND_NODES),
            max_matches: MAX_MATCHES,
            out: String::new(),
            nodes: 0,
            popup_nodes: 0,
            matches: 0,
            truncated: false,
            too_deep: false,
            path: Vec::new(),
            saw_document: false,
        }
    }

    /// The open popups first (usually what the agent just opened), then the window. Popups may use max_popup_nodes
    /// of the controls looked at and three quarters of the matches, so the window is always searched too; whatever
    /// is cut (popups not read at all included) marks the reply as stopped at the node limit.
    fn window<S: TreeSource>(&mut self, s: &S, popups: &Popups<S::El>, root: &S::El) {
        let (all, all_matches) = (self.max_nodes, self.max_matches);
        self.max_nodes = all.min(self.max_popup_nodes);
        self.max_matches = popup_share(all_matches);
        let mut cut = popups.unread;
        for p in &popups.tops {
            self.search(s, p, 0);
            if self.truncated {
                cut = true;
                break;
            }
        }
        self.truncated = false;
        self.popup_nodes = self.nodes;
        self.max_nodes = all;
        self.max_matches = all_matches;
        self.search(s, root, 0);
        self.truncated |= cut;
    }

    fn search<S: TreeSource>(&mut self, s: &S, el: &S::El, real: u32) {
        if self.nodes >= self.max_nodes {
            self.truncated = true;
            return;
        }
        self.nodes += 1;
        let n = s.brief(el);
        self.saw_document |= n.role == "Document";
        if n.matches(&self.find) {
            // The match limit stops the search at a match there is no room for, not at whatever comes next.
            if self.matches >= self.max_matches {
                self.truncated = true;
                return;
            }
            let mut full = s.read(el);
            if std::mem::take(&mut full.value_later) {
                match s.value(el) {
                    Ok(v) => full.value = v,
                    Err(()) => full.password = true,
                }
            }
            let r = s.add_ref(el);
            let _ = write!(self.out, "{r} {}", full.line());
            if !self.path.is_empty() {
                let near: Vec<&str> = self.path.iter().rev().take(3).map(String::as_str).collect();
                let _ = write!(self.out, "  in {}", near.join(" < "));
            }
            self.out.push('\n');
            self.matches += 1;
        }
        if real >= HARD_DEPTH {
            self.too_deep |= s.first_child(el).is_some();
            return;
        }
        let named = !n.name.is_empty();
        if named {
            self.path.push(n.label());
        }
        // One sibling at a time, so the limits stop the walk before the rest is even listed.
        let mut child = s.first_child(el);
        while let Some(c) = child {
            self.search(s, &c, real + 1);
            if self.truncated {
                break;
            }
            child = s.next_sibling(&c);
        }
        if named {
            self.path.pop();
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn each_thread_of_a_window_is_asked_once() {
        // The top-level window's thread first, then each other thread at its first window; never one twice.
        assert_eq!(super::one_of_each_thread(&[("root", 7), ("a", 7), ("b", 9), ("c", 7), ("d", 9), ("e", 3)]), ["root", "b", "e"]);
        assert_eq!(super::one_of_each_thread(&[("root", 7), ("root", 7)]), ["root"]);
        assert_eq!(super::one_of_each_thread::<&str>(&[]), Vec::<&str>::new());
    }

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
        /// Values asked for after read().
        asked: std::cell::Cell<usize>,
    }

    impl Fake {
        fn new(root: Node) -> Fake {
            Fake { nodes: vec![(root, None, Vec::new())], siblings: std::cell::Cell::new(0), asked: std::cell::Cell::new(0) }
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
            Node { role: n.role, name: n.name.clone(), id: n.id.clone(), value: n.value.clone(), offscreen: n.offscreen, password: n.password, value_later: n.value_later, ..Default::default() }
        }
        fn value(&self, el: &usize) -> Result<Option<String>, ()> {
            self.asked.set(self.asked.get() + 1);
            match self.nodes[*el].0.name.as_str() {
                "turns secret" => Err(()),
                "" => Ok(Some("box value".into())),
                _ => Ok(Some("read late".into())),
            }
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

    fn pops(tops: &[usize]) -> super::Popups<usize> {
        super::Popups { tops: tops.to_vec(), unread: false }
    }

    /// A popup's top beside the window `f` already has (walked from there on its own, not a child of the window).
    fn popup(f: &mut Fake, role: &'static str, name: &str) -> usize {
        let p = f.add(0, node(role, name, ""));
        f.nodes[0].2.retain(|k| *k != p);
        p
    }

    fn walk(f: &Fake, depth: u32, offscreen: bool) -> super::TreeWalk {
        let mut t = super::TreeWalk::new(depth, offscreen);
        t.visit(f, &0, super::Pos { indent: 0, level: 0 }, 0);
        t
    }

    #[test]
    fn a_value_left_for_later_is_asked_for_a_line_that_is_written_and_never_of_a_password_box() {
        let mut f = Fake::new(node("Window", "W", ""));
        f.add(0, Node { value_later: true, ..node("Edit", "user", "") });
        // A password box: marked, not asked. One with no name is still a line (it does not fold away).
        f.add(0, Node { password: true, ..node("Edit", "secret", "") });
        f.add(0, Node { password: true, ..node("Custom", "", "") });
        // Offscreen and left out: not asked, a named container either. A link: its value is not shown in a tree.
        f.add(0, Node { value_later: true, ..Fake::off("Edit", "far") });
        f.add(0, Node { value_later: true, ..Fake::off("Custom", "far box") });
        f.add(0, Node { value_later: true, ..node("Hyperlink", "more", "") });
        // One that became a password box when its value was asked: marked so.
        f.add(0, Node { value_later: true, ..node("Edit", "turns secret", "") });
        // A nameless container offscreen with a value: asked (it is left out, not folded), its child a level down.
        let boxed = f.add(0, Node { value_later: true, ..Fake::off("Custom", "") });
        f.add(boxed, node("Button", "inside", ""));
        let t = walk(&f, 6, false);
        assert_eq!(
            t.out,
            "@1.0 Window \"W\"\n  @1.1 Edit \"user\" value=\"read late\"\n  @1.2 Edit \"secret\" password\n  @1.3 Custom \"\" password\n  @1.6 Hyperlink \"more\"\n  @1.7 Edit \"turns secret\" password\n  @1.9 Button \"inside\"\n"
        );
        assert_eq!((f.asked.get(), t.left_out), (3, 3));
        // At depth 1 the child of the left-out box is past the depth either way.
        let t = walk(&f, 1, false);
        assert!(!t.out.contains("inside") && t.out.contains("..."), "{}", t.out);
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
        t.window(&f, &pops(&[p]), &0);
        assert!(t.truncated, "the popup was cut, so the reply says it stopped");
        assert!(t.out.contains("Window \"W\"") && t.out.contains("Button \"Save\""), "{}", &t.out[t.out.len() - 200..]);
        assert!(t.lines <= super::MAX_NODES);
        // A short popup and the window both fit, nothing cut.
        let mut g = Fake::new(node("Window", "W", ""));
        let q = g.add(0, node("Menu", "Short", ""));
        g.nodes[0].2.retain(|k| *k != q);
        g.add(q, node("MenuItem", "one", ""));
        let mut t = super::TreeWalk::new(6, false);
        t.window(&g, &pops(&[q]), &0);
        assert!(!t.truncated);
        assert_eq!(t.out, "(open popup in front of the window:)\n@1.1 Menu \"Short\"\n  @1.2 MenuItem \"one\"\n@1.0 Window \"W\"\n");
    }

    #[test]
    fn a_popup_cannot_use_up_the_walk_limit() {
        // A popup with thousands of offscreen controls (no lines, but each one looked at).
        let mut f = Fake::new(node("Window", "W", ""));
        f.add(0, node("Button", "Save", ""));
        let p = f.add(0, node("Menu", "Long", ""));
        f.nodes[0].2.retain(|k| *k != p);
        for _ in 0..5000 {
            f.add(p, Fake::off("MenuItem", "hidden"));
        }
        let mut t = super::TreeWalk::new(6, false);
        t.max_nodes = 3000;
        t.window(&f, &pops(&[p]), &0);
        assert!(t.truncated);
        assert!(t.out.contains("Window \"W\"") && t.out.contains("Button \"Save\""), "{}", t.out);
        assert!(t.nodes <= 3000);
    }

    #[test]
    fn find_lists_matches_with_their_named_ancestors_and_keeps_room_for_the_window() {
        let mut f = Fake::new(node("Window", "W", ""));
        let g = f.add(0, node("Group", "Tools", ""));
        f.add(g, node("Button", "Save as", "saveAs"));
        f.add(0, node("Button", "Save", ""));
        let p = f.add(0, node("Menu", "Recent", ""));
        f.nodes[0].2.retain(|k| *k != p);
        for i in 0..100 {
            f.add(p, node("MenuItem", &format!("file {i}"), ""));
        }
        f.add(p, node("MenuItem", "Save all", ""));
        let mut w = super::FindWalk::new("save".into());
        w.window(&f, &pops(&[p]), &0);
        assert_eq!(
            w.out,
            "@1.105 MenuItem \"Save all\"  in Menu \"Recent\"\n@1.2 Button \"Save as\" id=\"saveAs\"  in Group \"Tools\" < Window \"W\"\n@1.3 Button \"Save\"  in Window \"W\"\n"
        );
        assert!(!w.truncated);
        // A popup that would take the whole limit leaves a quarter of it for the window.
        let mut w = super::FindWalk::new("save".into());
        (w.max_nodes, w.max_popup_nodes) = (40, 30);
        w.window(&f, &pops(&[p]), &0);
        assert!(w.truncated && w.out.contains("Button \"Save as\"") && w.out.contains("Button \"Save\""), "{}", w.out);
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

    #[test]
    fn popups_left_unread_make_both_modes_say_they_stopped() {
        // More popup windows than are checked: the first POPUP_CHECKS are kept, the rest flagged.
        let (kept, unread) = super::checked_popups((0..super::POPUP_CHECKS + 1).collect());
        assert!(unread && kept == (0..super::POPUP_CHECKS).collect::<Vec<_>>());
        let (kept, unread) = super::checked_popups((0..super::POPUP_CHECKS).collect());
        assert!(!unread && kept.len() == super::POPUP_CHECKS);
        // Whatever is in the unread ones is not in the reply, so the reply has to say it stopped: tree mode, and
        // find mode even with no match at all.
        let mut f = Fake::new(node("Window", "W", ""));
        let p = popup(&mut f, "Menu", "Front");
        let some_unread = super::Popups { tops: vec![p], unread: true };
        let mut t = super::TreeWalk::new(6, false);
        t.window(&f, &some_unread, &0);
        assert!(t.truncated && t.out.contains("Menu \"Front\"") && t.out.contains("Window \"W\""));
        let mut w = super::FindWalk::new("only in popup 33".into());
        w.window(&f, &some_unread, &0);
        assert!(w.truncated && w.out.is_empty() && w.nodes == 2);
        let mut w = super::FindWalk::new("only in popup 33".into());
        w.window(&f, &pops(&[p]), &0);
        assert!(!w.truncated && w.out.is_empty());
    }

    #[test]
    fn a_popup_with_no_room_gets_no_heading() {
        // The first popup ends on line POPUP_LINES - 1 (heading, top, items): the second has room for a heading but
        // not for its top line, so neither is printed and the window comes next.
        let mut f = Fake::new(node("Window", "W", ""));
        let p = popup(&mut f, "Menu", "First");
        for i in 0..super::POPUP_LINES - 3 {
            f.add(p, node("MenuItem", &format!("item {i}"), ""));
        }
        let q = popup(&mut f, "Menu", "Second");
        f.add(q, node("MenuItem", "x", ""));
        let mut t = super::TreeWalk::new(6, false);
        t.window(&f, &pops(&[p, q]), &0);
        let lines: Vec<&str> = t.out.lines().collect();
        assert_eq!(lines.len(), super::POPUP_LINES);
        assert_eq!(lines[super::POPUP_LINES - 2], format!("  @1.{} MenuItem \"item {}\"", super::POPUP_LINES - 2, super::POPUP_LINES - 4));
        assert_eq!(lines[super::POPUP_LINES - 1], "@1.0 Window \"W\"");
        assert_eq!(t.out.matches("(open popup").count(), 1);
        assert!(t.truncated && !t.out.contains("Second"));
        // One line shorter and the second popup fits: heading and top line, its item cut.
        let mut g = Fake::new(node("Window", "W", ""));
        let p = popup(&mut g, "Menu", "First");
        for i in 0..super::POPUP_LINES - 4 {
            g.add(p, node("MenuItem", &format!("item {i}"), ""));
        }
        let q = popup(&mut g, "Menu", "Second");
        g.add(q, node("MenuItem", "x", ""));
        let mut t = super::TreeWalk::new(6, false);
        t.window(&g, &pops(&[p, q]), &0);
        let end = format!("(open popup in front of the window:)\n@1.{q} Menu \"Second\"\n@1.0 Window \"W\"\n");
        assert!(t.truncated && t.out.ends_with(&end), "{}", &t.out[t.out.len() - 200..]);
        // No controls left for popups (earlier tries used their share): no heading either.
        let mut t = super::TreeWalk::new(6, false);
        t.max_popup_nodes = 0;
        t.window(&g, &pops(&[p, q]), &0);
        assert!(t.truncated && t.popup_nodes == 0);
        assert_eq!(t.out, "@1.0 Window \"W\"\n");
    }

    #[test]
    fn find_keeps_matches_for_the_window() {
        // A popup with more matches than there is room for, and one in the window asked for.
        let mut f = Fake::new(node("Window", "W", ""));
        f.add(0, node("Button", "Save document", ""));
        let p = popup(&mut f, "Menu", "Recent");
        for i in 0..super::MAX_MATCHES {
            f.add(p, node("MenuItem", &format!("Save {i}"), ""));
        }
        let mut w = super::FindWalk::new("save".into());
        w.window(&f, &pops(&[p]), &0);
        assert!(w.truncated, "the popup had more matches than it may give");
        assert_eq!(w.out.matches("MenuItem").count(), super::popup_share(super::MAX_MATCHES));
        assert_eq!(w.matches, super::popup_share(super::MAX_MATCHES) + 1);
        assert!(w.out.ends_with("@1.1 Button \"Save document\"  in Window \"W\"\n"), "{}", w.out);
        // A popup whose matches all fit is not cut, whatever follows them.
        let mut g = Fake::new(node("Window", "W", ""));
        g.add(0, node("Button", "Save document", ""));
        let p = popup(&mut g, "Menu", "Recent");
        for i in 0..super::popup_share(super::MAX_MATCHES) {
            g.add(p, node("MenuItem", &format!("Save {i}"), ""));
        }
        g.add(p, node("MenuItem", "Cancel", ""));
        let mut w = super::FindWalk::new("save".into());
        w.window(&g, &pops(&[p]), &0);
        assert!(!w.truncated && w.matches == super::popup_share(super::MAX_MATCHES) + 1);
    }

    #[test]
    fn the_limits_hold_over_all_the_tries_of_a_request() {
        let cached = super::CACHED_NODES;
        // First try: everything, three quarters of it for popups.
        assert_eq!(super::Spent { all: 0, popups: 0 }.left(cached), (cached, cached - cached / 4));
        // Popups that used 10,000 in an earlier try get the rest of their three quarters, not three more quarters.
        assert_eq!(super::Spent { all: 10_200, popups: 10_000 }.left(cached), (cached - 10_200, cached - cached / 4 - 10_000));
        // A later try that reads live gets the live limit less what was looked at before, so no request reads more
        // than the live limit live; popups get three quarters of what the try has left at most.
        assert_eq!(super::Spent { all: 2_000, popups: 100 }.left(super::WALK_NODES), (1_000, 750));
        assert_eq!(super::Spent { all: 4_000, popups: 0 }.left(super::WALK_NODES), (0, 0));
        // The window asked for is never left with nothing while the try has anything.
        assert_eq!(super::Spent { all: super::WALK_NODES - 1, popups: 0 }.left(super::WALK_NODES), (1, 0));
    }

    #[test]
    fn find_says_when_it_did_not_go_all_the_way_down() {
        // Save sits `groups` named groups under the window.
        let chain = |groups: usize| {
            let mut f = Fake::new(node("Window", "W", ""));
            let mut at = 0;
            for i in 0..groups {
                at = f.add(at, node("Group", &format!("g{i}"), ""));
            }
            f.add(at, node("Button", "Save", ""));
            f
        };
        // At the last level searched: found, nothing below it.
        let mut w = super::FindWalk::new("save".into());
        w.search(&chain(super::HARD_DEPTH as usize - 1), &0, 0);
        assert!(w.matches == 1 && !w.too_deep && !w.truncated);
        // One level deeper: not reached, and the walk says so instead of a plain "no control".
        let mut w = super::FindWalk::new("save".into());
        w.search(&chain(super::HARD_DEPTH as usize), &0, 0);
        assert!(w.matches == 0 && w.too_deep);
    }

    #[test]
    fn the_match_limit_stops_only_at_a_further_match() {
        let mut f = Fake::new(node("Window", "W", ""));
        for i in 0..super::MAX_MATCHES {
            f.add(0, node("Button", &format!("Save {i}"), ""));
        }
        f.add(0, node("Button", "Cancel", ""));
        let mut w = super::FindWalk::new("save".into());
        w.search(&f, &0, 0);
        assert!(w.matches == super::MAX_MATCHES && !w.truncated, "all the matches are in the reply");
        f.add(0, node("Button", "Save more", ""));
        let mut w = super::FindWalk::new("save".into());
        w.search(&f, &0, 0);
        assert!(w.matches == super::MAX_MATCHES && w.truncated && !w.out.contains("Save more"));
    }
}
