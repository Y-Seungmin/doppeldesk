//! Refs to UI Automation elements that ui_tree printed (`@4.12` = snapshot 4, element 12), and the actions that take
//! one. Acting on the element itself (Invoke, Toggle, Select, Expand, SetValue) needs no pointer and no focus, so it
//! works on the hidden desktop even in apps that read the real cursor. A ref from a snapshot older than the last few,
//! or to an element that has gone, is refused rather than guessed.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::mpsc;
use std::time::Duration;

use doppel_proto::Button;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::UI::Accessibility::{
    ExpandCollapseState_Collapsed, IUIAutomationElement, IUIAutomationExpandCollapsePattern, IUIAutomationInvokePattern,
    IUIAutomationLegacyIAccessiblePattern, IUIAutomationSelectionItemPattern, IUIAutomationTogglePattern,
    IUIAutomationValuePattern, UIA_ExpandCollapsePatternId, UIA_InvokePatternId, UIA_LegacyIAccessiblePatternId,
    UIA_SelectionItemPatternId, UIA_TogglePatternId, UIA_ValuePatternId,
};
use windows::Win32::Foundation::HWND;
use windows::core::BSTR;

/// Snapshots whose refs stay valid: the agent may look at a couple of windows before acting.
const KEEP: usize = 4;
/// Invoke does not return while a modal dialog it opened is up, so it runs on its own thread for at most this long.
const INVOKE_WAIT: Duration = Duration::from_secs(3);

#[derive(Default)]
struct Table {
    next: u32,
    snaps: VecDeque<(u32, Vec<IUIAutomationElement>)>,
}

thread_local! {
    static TABLE: RefCell<Table> = RefCell::new(Table::default());
}

/// Start a snapshot; its refs replace the oldest kept one.
pub fn begin() -> u32 {
    TABLE.with_borrow_mut(|t| {
        t.next += 1;
        if t.snaps.len() == KEEP {
            t.snaps.pop_front();
        }
        t.snaps.push_back((t.next, Vec::new()));
        t.next
    })
}

/// Forget what a snapshot collected (ui_tree walks a Chromium window again while it builds its tree).
pub fn clear(snap: u32) {
    TABLE.with_borrow_mut(|t| t.snaps.iter_mut().filter(|s| s.0 == snap).for_each(|s| s.1.clear()));
}

/// Keep `el` and return its ref.
pub fn add(snap: u32, el: &IUIAutomationElement) -> String {
    TABLE.with_borrow_mut(|t| match t.snaps.iter_mut().find(|s| s.0 == snap) {
        Some(s) => {
            s.1.push(el.clone());
            format!("@{snap}.{}", s.1.len())
        }
        None => String::new(),
    })
}

/// "@4.12" -> (4, 12).
pub fn parse(r: &str) -> Option<(u32, usize)> {
    let (snap, idx) = r.trim().strip_prefix('@')?.split_once('.')?;
    Some((snap.parse().ok()?, idx.parse().ok().filter(|&i| i > 0)?))
}

fn get(r: &str) -> Result<IUIAutomationElement, String> {
    let (snap, idx) = parse(r).ok_or_else(|| format!("{r:?} is not a ref; refs look like @4.12 and come from ui_tree"))?;
    let el = TABLE.with_borrow(|t| t.snaps.iter().find(|s| s.0 == snap).and_then(|s| s.1.get(idx - 1).cloned()));
    let el = el.ok_or_else(|| format!("stale ref {r}: it is not from one of the last {KEEP} ui_tree calls; run ui_tree again"))?;
    // Reading the rectangle fails once the control is gone (UIA_E_ELEMENTNOTAVAILABLE).
    unsafe { el.CurrentBoundingRectangle() }.map_err(|_| format!("stale ref {r}: that control is gone; run ui_tree again"))?;
    Ok(el)
}

struct SendInvoke(IUIAutomationInvokePattern);
// UI Automation objects are free-threaded; this thread and the helper both live in the multithreaded apartment.
unsafe impl Send for SendInvoke {}

fn invoke(p: IUIAutomationInvokePattern) -> Result<String, String> {
    let (tx, rx) = mpsc::channel();
    let p = SendInvoke(p);
    std::thread::spawn(move || {
        let p = p;
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let _ = tx.send(p.0.Invoke().map_err(|e| e.to_string()));
        }
    });
    match rx.recv_timeout(INVOKE_WAIT) {
        Ok(Ok(())) => Ok("invoked".into()),
        Ok(Err(e)) => Err(format!("Invoke failed: {e}")),
        Err(_) => Ok("invoked (still running after 3 s: the app may be showing a dialog; look before acting again)".into()),
    }
}

/// Click a control by ref. A plain left click acts on the element (Invoke, Toggle, Select, Expand/Collapse, the default
/// action); anything else, or a control with none of those, gets a pointer click at the middle of its rectangle.
pub fn click(r: &str, button: Button, double: bool, hidden: bool) -> Result<String, String> {
    let el = get(r)?;
    // The window the control lives in: a click there must not "succeed" while a modal dialog holds the input (and a
    // posted BM_CLICK would even get through it).
    let under = crate::ui_tree::native_window_of(&el);
    if let Some(why) = under.and_then(crate::windows_list::click_blocked) {
        return Err(why);
    }
    // A greyed-out control (a disabled menu item, button or link) takes the click and does nothing.
    if unsafe { el.CurrentIsEnabled() }.is_ok_and(|b| !b.as_bool()) {
        return Err(format!("nothing was clicked: {r} is disabled (greyed out)"));
    }
    note(&el, if button == Button::Right { "right_click" } else if double { "double_click" } else { "click" }, "");
    // An item of an open Win32 menu on the hidden desktop: Invoke answered "invoked" and left the menu open with
    // nothing run (2026-11-25), so it gets the pointer click below, which does run it.
    let menu_item = hidden && under.is_some_and(crate::hidden_input::is_menu_window);
    unsafe {
        if button == Button::Left && !double && !menu_item {
            // A native Win32 button (WinForms ones too): post BM_CLICK and return. UI Automation's Invoke waits for the
            // button's handler, which for a button that opens a modal dialog returns only when the dialog closes, and
            // until then every UI Automation call into that app times out (seen with a Save As dialog, 2026-11-20).
            if let Ok(h) = el.CurrentNativeWindowHandle()
                && !h.is_invalid()
                && crate::hidden_input::is_button(windows::Win32::Foundation::HWND(h.0))
            {
                crate::hidden_input::post_button_click(windows::Win32::Foundation::HWND(h.0))?;
                return Ok("clicked (button message)".into());
            }
            if let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
                return invoke(p);
            }
            if let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) {
                p.Toggle().map_err(|e| format!("Toggle failed: {e}"))?;
                let on = p.CurrentToggleState().map(|s| s.0 == 1).unwrap_or(false);
                return Ok(format!("toggled, now {}", if on { "on" } else { "off" }));
            }
            if let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) {
                p.Select().map_err(|e| format!("Select failed: {e}"))?;
                return Ok("selected".into());
            }
            if let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId) {
                let collapsed = p.CurrentExpandCollapseState().is_ok_and(|s| s == ExpandCollapseState_Collapsed);
                (if collapsed { p.Expand() } else { p.Collapse() }).map_err(|e| format!("Expand/Collapse failed: {e}"))?;
                return Ok(if collapsed { "expanded" } else { "collapsed" }.into());
            }
            // Only when the control names a default action: on plain text it would "succeed" and do nothing.
            if let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId)
                && let Ok(action) = p.CurrentDefaultAction()
                && !action.is_empty()
            {
                p.DoDefaultAction().map_err(|e| format!("default action failed: {e}"))?;
                return Ok(format!("did its default action ({action})"));
            }
        }
        let rc = el.CurrentBoundingRectangle().map_err(|e| e.to_string())?;
        if rc.right <= rc.left || rc.bottom <= rc.top {
            return Err(format!("{r} has no rectangle on screen (offscreen or collapsed) and no action to invoke"));
        }
        let (x, y) = ((rc.left + rc.right) / 2, (rc.top + rc.bottom) / 2);
        // The middle must show the ref's own window: another window over it (an always-on-top one, a popup) would
        // take the click while the reply named the ref.
        if let Some(own) = under {
            use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, IsChild};
            let at = crate::hidden_input::window_at(x, y);
            // Its own window, a child of it, or the window it sits in; not another control or window over it.
            if at.is_none_or(|a| a != own && !IsChild(own, a).as_bool() && !IsChild(a, own).as_bool()) {
                let what = at.map(|a| crate::windows_list::title_of(GetAncestor(a, GA_ROOT))).filter(|t| !t.is_empty());
                return Err(format!(
                    "nothing was clicked: the middle of {r} ({x},{y}) is covered by {}; move or close that first, or ui_tree again",
                    what.map_or("another window".to_string(), |t| format!("the window \"{t}\""))
                ));
            }
        }
        // Inside one window too (a web page's overlay has no window of its own): the element there must be the ref.
        if crate::ui_tree::element_at_is(&el, x, y) == Some(false) {
            return Err(format!(
                "nothing was clicked: something else is over the middle of {r} ({x},{y}) (an overlay or another \
                 control); close or move it first, or ui_tree again"
            ));
        }
        if hidden {
            crate::hidden_input::click(x, y, button, double)?;
        } else {
            crate::input::click(x, y, button, double).map_err(|e| e.to_string())?;
        }
        Ok(format!("clicked at {x},{y} (the middle of {r}; it has no UI Automation action)"))
    }
}

/// Put a value straight into a control (Value pattern): no keys, no focus, no clipboard.
pub fn set_value(r: &str, value: &str) -> Result<String, String> {
    let el = get(r)?;
    note(&el, "set_value", value);
    unsafe {
        let p = el
            .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            .map_err(|_| format!("{r} takes no value (no Value pattern); click it and use type_text"))?;
        if p.CurrentIsReadOnly().is_ok_and(|b| b.as_bool()) {
            return Err(format!("{r} is read-only"));
        }
        p.SetValue(&BSTR::from(value)).map_err(|e| format!("SetValue failed: {e}"))?;
        let told = tell_edit_changed(&el);
        if told == Some(false) {
            return Err(format!(
                "{r}: the text was put in, but the app did not take the change notice (no answer within 2 s), so it may \
                 still use the old value; check it (ui_tree or a screenshot) before going on"
            ));
        }
        // Chromium and others report the new value a moment later, so an old read-back is not a failure.
        let now = p.CurrentValue().map(|b| b.to_string()).unwrap_or_default();
        let base = if now == value {
            "value set and read back"
        } else {
            "value set (the control had not reported it yet; ui_tree shows it once the app updates)"
        };
        Ok(if told == Some(true) { format!("{base}; the app was told it changed") } else { base.into() })
    }
}

/// UI Automation sets a Win32 edit box's text with WM_SETTEXT, after which the box tells its window nothing
/// (multi-line boxes never send EN_CHANGE for it): WinForms raises no TextChanged and the Save As dialog keeps the
/// old file name and saves under it (seen 2026-11-24). Send the EN_CHANGE a typed change would have sent. A combo
/// box's own edit (the file name box) is found inside it; its combo box turns this into CBN_EDITCHANGE.
/// None: no notice was needed; Some(false): one was needed and the app did not take it.
fn tell_edit_changed(el: &IUIAutomationElement) -> Option<bool> {
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, GWL_STYLE, GetClassNameW, GetDlgCtrlID, GetParent, GetWindowLongW, SMTO_ABORTIFHUNG, SendMessageTimeoutW,
    };
    const WM_COMMAND: u32 = 0x0111;
    const ES_MULTILINE: u32 = 0x0004;
    const EN_CHANGE: usize = 0x0300;
    fn is_edit(h: HWND) -> bool {
        let mut buf = [0u16; 128];
        let n = unsafe { GetClassNameW(h, &mut buf) }.max(0) as usize;
        let c = String::from_utf16_lossy(&buf[..n]).to_ascii_lowercase();
        // Not rich edit boxes: with change events on (ENM_CHANGE) they already send EN_CHANGE for WM_SETTEXT.
        c == "edit" || c.contains(".edit.")
    }
    fn find_edit(h: HWND, depth: u32) -> Option<HWND> {
        if is_edit(h) {
            return Some(h);
        }
        if depth == 0 {
            return None;
        }
        let mut child = unsafe { FindWindowExW(Some(h), None, None, None) }.ok()?;
        while !child.is_invalid() {
            if let Some(e) = find_edit(child, depth - 1) {
                return Some(e);
            }
            child = unsafe { FindWindowExW(Some(h), Some(child), None, None) }.ok()?;
        }
        None
    }
    fn is_combo(h: HWND) -> bool {
        let mut buf = [0u16; 128];
        let n = unsafe { GetClassNameW(h, &mut buf) }.max(0) as usize;
        String::from_utf16_lossy(&buf[..n]).to_ascii_lowercase().contains("combobox")
    }
    unsafe {
        let own = el.CurrentNativeWindowHandle().ok().filter(|h| !h.is_invalid()).map(|h| HWND(h.0))?;
        // The box itself, or a combo box's own edit; not some other edit inside a control that keeps its own value.
        let edit = if is_edit(own) { own } else if is_combo(own) { find_edit(own, 2)? } else { return None };
        // A single-line box set directly already sent EN_CHANGE itself; a second one would count the change twice.
        // Multi-line boxes never send it, and a combo box hides its own edit's one.
        let multiline = GetWindowLongW(edit, GWL_STYLE) as u32 & ES_MULTILINE != 0;
        // ...except an edit inside a combo box: the combo box sends no CBN_EDITCHANGE for it (seen by review).
        let in_combo = GetParent(edit).is_ok_and(is_combo);
        if edit == own && !multiline && !in_combo {
            return None;
        }
        let Ok(parent) = GetParent(edit) else { return Some(false) };
        let id = GetDlgCtrlID(edit) as usize & 0xFFFF;
        let w = windows::Win32::Foundation::WPARAM((EN_CHANGE << 16) | id);
        let l = windows::Win32::Foundation::LPARAM(edit.0 as isize);
        Some(SendMessageTimeoutW(parent, WM_COMMAND, w, l, SMTO_ABORTIFHUNG, 2000, None).0 != 0)
    }
}

/// Tell the viewers where the control is and what it is called ("Save" clicked, "Search" set to ...).
fn note(el: &IUIAutomationElement, kind: &str, value: &str) {
    unsafe {
        let rect = el.CurrentBoundingRectangle().ok().filter(|r| r.right > r.left).map(|r| [r.left, r.top, r.right, r.bottom]);
        let name = el.CurrentName().map(|b| b.to_string()).unwrap_or_default();
        let text = if value.is_empty() { name } else { format!("{name}\u{1f}{value}") };
        match rect {
            Some(r) => crate::live::note_rect(kind, r, &text),
            None => crate::live::note(kind, None, &text),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn parses_refs() {
        assert_eq!(parse("@4.12"), Some((4, 12)));
        assert_eq!(parse(" @1.1 "), Some((1, 1)));
        assert_eq!(parse("4.12"), None);
        assert_eq!(parse("@4"), None);
        assert_eq!(parse("@4.0"), None);
        assert_eq!(parse("@x.1"), None);
    }
}
