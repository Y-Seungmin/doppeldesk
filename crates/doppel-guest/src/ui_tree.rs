//! UI Automation tree of one window, as indented text lines: cheaper for an agent to read than JSON.
//!   Button "Save" id=btnSave [x,y,w,h]
//! Coordinates are screen pixels, the same ones click takes. Uses the control view (no pure layout nodes).

use std::fmt::Write;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTreeWalker, IUIAutomationValuePattern,
    UIA_ValuePatternId,
};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

/// Enough for a busy dialog; a browser page can have thousands, so the agent narrows with depth instead.
const MAX_NODES: usize = 800;
const MAX_VALUE: usize = 200;

const ROLES: [&str; 41] = [
    "Button", "Calendar", "CheckBox", "ComboBox", "Edit", "Hyperlink", "Image", "ListItem", "List", "Menu", "MenuBar",
    "MenuItem", "ProgressBar", "RadioButton", "ScrollBar", "Slider", "Spinner", "StatusBar", "Tab", "TabItem", "Text",
    "ToolBar", "ToolTip", "Tree", "TreeItem", "Custom", "Group", "Thumb", "DataGrid", "DataItem", "Document",
    "SplitButton", "Window", "Pane", "Header", "HeaderItem", "Table", "TitleBar", "Separator", "SemanticZoom", "AppBar",
];

pub struct Tree {
    pub text: String,
    pub nodes: usize,
    pub truncated: bool,
}

struct Walk {
    walker: IUIAutomationTreeWalker,
    max_depth: u32,
    out: String,
    nodes: usize,
    truncated: bool,
}

/// `window`: case-insensitive title substring, front-most match first; None = the foreground window.
pub fn tree(window: Option<&str>, depth: u32) -> Result<Tree, String> {
    let hwnd = match window {
        Some(t) => crate::windows_list::find(t)?,
        None => unsafe { GetForegroundWindow() },
    };
    if hwnd.is_invalid() {
        return Err("no foreground window; pass window=<title>".into());
    }
    unsafe {
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
        let root = uia.ElementFromHandle(HWND(hwnd.0)).map_err(|e| format!("window: {e}"))?;
        let walker = uia.ControlViewWalker().map_err(|e| e.to_string())?;
        let mut w = Walk { walker, max_depth: depth, out: String::new(), nodes: 0, truncated: false };
        w.visit(&root, 0);
        Ok(Tree { text: w.out, nodes: w.nodes, truncated: w.truncated })
    }
}

impl Walk {
    unsafe fn visit(&mut self, el: &IUIAutomationElement, depth: u32) {
        if self.nodes >= MAX_NODES {
            self.truncated = true;
            return;
        }
        self.nodes += 1;
        unsafe { self.line(el, depth) };
        if depth >= self.max_depth {
            if unsafe { self.walker.GetFirstChildElement(el) }.is_ok() {
                let _ = writeln!(self.out, "{}  ...", "  ".repeat(depth as usize));
            }
            return;
        }
        let mut child = unsafe { self.walker.GetFirstChildElement(el) }.ok();
        while let Some(c) = child {
            unsafe { self.visit(&c, depth + 1) };
            if self.truncated {
                return;
            }
            child = unsafe { self.walker.GetNextSiblingElement(&c) }.ok();
        }
    }

    unsafe fn line(&mut self, el: &IUIAutomationElement, depth: u32) {
        let o = &mut self.out;
        o.push_str(&"  ".repeat(depth as usize));
        let role = unsafe { el.CurrentControlType() }.ok().and_then(|t| ROLES.get((t.0 - 50000) as usize).copied());
        o.push_str(role.unwrap_or("Unknown"));
        let name = unsafe { el.CurrentName() }.map(|b| b.to_string()).unwrap_or_default();
        let _ = write!(o, " {}", serde_json::Value::from(name));
        if let Ok(id) = unsafe { el.CurrentAutomationId() }
            && !id.is_empty()
        {
            let _ = write!(o, " id={}", serde_json::Value::from(id.to_string()));
        }
        if let Ok(p) = unsafe { el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) }
            && let Ok(v) = unsafe { p.CurrentValue() }
            && !v.is_empty()
        {
            let v = v.to_string();
            let cut: String = v.chars().take(MAX_VALUE).collect();
            let more = if cut.len() < v.len() { "..." } else { "" };
            let _ = write!(o, " value={}{more}", serde_json::Value::from(cut));
        }
        if unsafe { el.CurrentIsEnabled() }.is_ok_and(|b| !b.as_bool()) {
            o.push_str(" disabled");
        }
        if unsafe { el.CurrentIsOffscreen() }.is_ok_and(|b| b.as_bool()) {
            o.push_str(" offscreen");
        }
        if let Ok(r) = unsafe { el.CurrentBoundingRectangle() } {
            let _ = write!(o, " [{},{},{},{}]", r.left, r.top, r.right - r.left, r.bottom - r.top);
        }
        o.push('\n');
    }
}
