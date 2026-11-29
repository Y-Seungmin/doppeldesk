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
    /// Snapshots up to this one were made before a person had control of the desktop: their refs are void.
    void: u32,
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

/// A person had control of the desktop: every ref so far is void (what it pointed at may have moved or gone, and
/// acting on it could undo what the person did).
pub fn void_all() {
    TABLE.with_borrow_mut(|t| {
        t.void = t.next;
        t.snaps.clear();
    });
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

/// The element a ref names (for the effect check around a ref click).
pub fn element(r: &str) -> Result<IUIAutomationElement, String> {
    get(r)
}

fn get(r: &str) -> Result<IUIAutomationElement, String> {
    let (snap, idx) = parse(r).ok_or_else(|| format!("{r:?} is not a ref; refs look like @4.12 and come from ui_tree"))?;
    if TABLE.with_borrow(|t| snap <= t.void) {
        return Err(format!("stale ref {r}: it is from before the person had control of the agent desktop; run ui_tree again"));
    }
    let el = TABLE.with_borrow(|t| t.snaps.iter().find(|s| s.0 == snap).and_then(|s| s.1.get(idx - 1).cloned()));
    let el = el.ok_or_else(|| format!("stale ref {r}: it is not from one of the last {KEEP} ui_tree calls; run ui_tree again"))?;
    // Reading the rectangle fails once the control is gone, and says why when it is something else.
    unsafe { el.CurrentBoundingRectangle() }.map_err(|e| unreadable(r, e.code().0))?;
    Ok(el)
}

/// What to say when the control of the ref `r` could not be read, by the HRESULT of the failure: the control is
/// gone (the ref is stale), its program did not answer in time (the ref may still be good), its program ended or
/// refuses the call, or something else (told with its number, not guessed at).
fn unreadable(r: &str, code: i32) -> String {
    not_answered(r, code).unwrap_or_else(|| format!("{r} could not be read (error {:#010X}); run ui_tree again", code as u32))
}

/// The failures that say the control or its program was not there to ask (gone, too slow, busy, ended), as
/// `unreadable` tells them. None for any other: that one is about what was asked, not about asking.
fn not_answered(r: &str, code: i32) -> Option<String> {
    Some(match code as u32 {
        // UIA_E_ELEMENTNOTAVAILABLE
        0x8004_0201 => format!("stale ref {r}: that control is gone; run ui_tree again"),
        // UIA_E_TIMEOUT
        0x8013_1505 => format!(
            "{r}: its program did not answer in time (busy or hanging); nothing was done, and the ref may still be good: \
             try again, or look with screenshot"
        ),
        // RPC_E_CALL_REJECTED, RPC_E_SERVERCALL_RETRYLATER: alive, not taking calls now.
        0x8001_0001 | 0x8001_010A => format!("{r}: its program is busy and refused the call; nothing was done: try again"),
        // RPC_E_SERVER_DIED, RPC_E_SERVER_DIED_DNE, RPC_E_DISCONNECTED, RPC_S_SERVER_UNAVAILABLE, RPC_S_CALL_FAILED(_DNE)
        0x8001_0007 | 0x8001_0012 | 0x8001_0108 | 0x8007_06BA | 0x8007_06BE | 0x8007_06BF => {
            format!("stale ref {r}: its program does not answer any more (it ended or hangs); see list_windows, then run ui_tree again")
        }
        _ => return None,
    })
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
                return Ok(match p.CurrentToggleState() {
                    Ok(t) => format!("toggled, now {}", match t.0 {
                        1 => "on",
                        2 => "mixed",
                        _ => "off",
                    }),
                    Err(_) => "toggled (its new state could not be read)".into(),
                });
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
            crate::hidden_input::click(x, y, button, double, false)?;
        } else {
            crate::input::click(x, y, button, double).map_err(|e| e.to_string())?;
        }
        Ok(format!("clicked at {x},{y} (the middle of {r}; it has no UI Automation action)"))
    }
}

/// Put a value straight into a control (Value pattern): no keys, no focus, no clipboard.
pub fn set_value(r: &str, value: &str) -> Result<String, String> {
    let el = get(r)?;
    let done = set_value_of(r, &el, value)?;
    // Told to the viewers only once it was done (a value that was refused is in no file), and never the value
    // of a password box: the note is kept in the mailbox and shown on the viewers' status lines.
    note(&el, "set_value", shown_value(is_password(&el), value));
    Ok(done)
}

/// What the viewers are told a box was set to.
fn shown_value(password: bool, value: &str) -> &str {
    if password { "\u{2022}\u{2022}\u{2022}" } else { value }
}

/// A box that hides what it holds: it is a Win32 edit with ES_PASSWORD, or UI Automation says so. `by_uia`: what
/// the control itself says, None when it does not say (it does not support the property, or could not be asked):
/// then it counts as one, and the value is not told.
fn hides(by_style: bool, by_uia: Option<bool>) -> bool {
    by_style || by_uia.unwrap_or(true)
}

/// Whether what a control holds is told when it is read (`ui_tree`, the lines about what an action changed):
/// not for an edit box that `hides`; of any other kind of control (a list, a slider, a link: they hold no
/// password, and many do not say) only not when the control itself says it is a password.
pub(crate) fn keeps_secret(edit: bool, by_style: bool, by_uia: Option<bool>) -> bool {
    if edit { hides(by_style, by_uia) } else { by_uia == Some(true) }
}

pub(crate) const ES_PASSWORD: u32 = 0x0020;

/// What the control says of itself (`hides`): by its style, by UI Automation.
fn says_password(el: &IUIAutomationElement) -> (bool, Option<bool>) {
    use windows::Win32::System::Variant::VT_BOOL;
    use windows::Win32::UI::Accessibility::UIA_IsPasswordPropertyId;
    use windows::Win32::UI::WindowsAndMessaging::{GWL_STYLE, GetWindowLongW};
    unsafe {
        // Not CurrentIsPassword: that gives the default (false) for a control that does not support the property.
        // Asked for without the default, such a control answers with the "not supported" value, which is no bool.
        let by_uia = el.GetCurrentPropertyValueEx(UIA_IsPasswordPropertyId, true).ok().filter(|v| v.vt() == VT_BOOL).and_then(|v| bool::try_from(&v).ok());
        let by_style = win32_edit(el).is_some_and(|h| GetWindowLongW(h, GWL_STYLE) as u32 & ES_PASSWORD != 0);
        (by_style, by_uia)
    }
}

fn is_password(el: &IUIAutomationElement) -> bool {
    let (by_style, by_uia) = says_password(el);
    hides(by_style, by_uia)
}

/// `keeps_secret`, asked of the control as it is now. A control that does not say what kind it is counts as an
/// edit box. `has_value`: it has a value to ask for (the Value pattern); one that has none and does not say
/// what it is, is no password box (nothing of it could be told).
pub(crate) fn secret(el: &IUIAutomationElement, has_value: bool) -> bool {
    use windows::Win32::UI::Accessibility::UIA_EditControlTypeId;
    // Asked without the default: a control that does not say its type would otherwise read as Custom.
    let kind = unsafe { el.GetCurrentPropertyValueEx(windows::Win32::UI::Accessibility::UIA_ControlTypePropertyId, true) }
        .ok()
        .filter(|v| v.vt() == windows::Win32::System::Variant::VT_I4)
        .and_then(|v| i32::try_from(&v).ok());
    let edit = kind.is_none_or(|t| t == UIA_EditControlTypeId.0);
    let (by_style, by_uia) = says_password(el);
    keeps_secret(edit, by_style, by_uia.or((!has_value).then_some(false)))
}

/// What `read` gives of `el`, kept only when `el` was no password box before it was read and is none after (it may
/// become one at any time): Err when it was one at either moment.
pub(crate) fn unless_secret(el: &IUIAutomationElement, read: impl FnOnce() -> Option<String>) -> Result<Option<String>, ()> {
    if secret(el, true) {
        return Err(());
    }
    let v = read();
    if secret(el, true) { Err(()) } else { Ok(v) }
}

/// A window that is a standard edit box with ES_PASSWORD (the bit means something else in another class).
pub(crate) fn password_edit(h: HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GWL_STYLE, GetWindowLongW};
    is_edit(h) && unsafe { GetWindowLongW(h, GWL_STYLE) } as u32 & ES_PASSWORD != 0
}

fn class(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { windows::Win32::UI::WindowsAndMessaging::GetClassNameW(h, &mut buf) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..n]).to_ascii_lowercase()
}

fn is_edit(h: HWND) -> bool {
    let c = class(h);
    c == "edit" || c.contains(".edit.")
}

fn set_value_of(r: &str, el: &IUIAutomationElement, value: &str) -> Result<String, String> {
    unsafe {
        let p = el
            .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            // Not there to ask (too slow, ended) is not "has none": typing instead would go wherever the focus is.
            .map_err(|e| not_answered(r, e.code().0).unwrap_or_else(|| format!("{r} takes no value (no Value pattern); click it and use type_text")))?;
        if p.CurrentIsReadOnly().is_ok_and(|b| b.as_bool()) {
            return Err(format!("{r} is read-only"));
        }
        // What a password box holds is not read back, here or by ui_tree: asked before anything is written.
        // Asked before anything is written, and again after (the write may have made it one).
        let was = secret(el, true);
        let secret_now = || was || secret(el, true);
        if let Some(edit) = win32_edit(el) {
            return replace_text(r, edit, value, &secret_now);
        }
        p.SetValue(&BSTR::from(value)).map_err(|e| format!("SetValue failed: {e}"))?;
        // Chromium and others report the new value a moment later, so an old read-back is not a failure.
        let read = if secret_now() { Err(()) } else { unless_secret(el, || p.CurrentValue().ok().map(|b| b.to_string())) };
        let Ok(now) = read else {
            return Ok("value set (a password box cannot be read back)".into());
        };
        // Not read (the control did not answer) is not read back.
        Ok(if now.as_deref() == Some(value) {
            "value set and read back".into()
        } else {
            "value set (the control had not reported it yet; ui_tree shows it once the app updates)".into()
        })
    }
}

/// The standard Win32 edit box behind an element: the element's own window, or a combo box's own edit (the Save As
/// file name box). Not rich edit boxes, and not an edit inside some other control that keeps its own value.
fn win32_edit(el: &IUIAutomationElement) -> Option<HWND> {
    use windows::Win32::UI::WindowsAndMessaging::FindWindowExW;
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
    let own = unsafe { el.CurrentNativeWindowHandle() }.ok().filter(|h| !h.is_invalid()).map(|h| HWND(h.0))?;
    if is_edit(own) {
        Some(own)
    } else if is_combo_class(&class(own)) {
        find_edit(own, 2)
    } else {
        None
    }
}

/// Replace a Win32 edit box's whole text the way typing over a selection does: select all (EM_SETSEL), then
/// EM_REPLACESEL, which the box reports with its own EN_CHANGE (a multi-line box reports the removal and the
/// insertion, so two; UI Automation's SetValue uses WM_SETTEXT instead, after which a multi-line box reports nothing,
/// a combo box hides its edit's notice and .NET 10 WinForms raises TextChanged itself). Undo and the length limit
/// behave as with typing.
///
/// What it promises: what is refused is refused before the box is touched (disabled, behind a modal, NUL, longer than
/// the box takes), and the reply quotes the last read of the box. It does not put an old text back when the result
/// differs: a put-back can itself time out or be changed again by the app, so the reply says what the box holds.
fn replace_text(r: &str, edit: HWND, value: &str, secret: &dyn Fn() -> bool) -> Result<String, String> {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{GWL_STYLE, GetWindowLongW, SMTO_ABORTIFHUNG, SendMessageTimeoutW};
    const EM_SETSEL: u32 = 0x00B1;
    const EM_REPLACESEL: u32 = 0x00C2;
    const WM_GETTEXT: u32 = 0x000D;
    const WM_GETTEXTLENGTH: u32 = 0x000E;
    const EM_GETLIMITTEXT: u32 = 0x00D5;
    const ES_PASSWORD: u32 = 0x0020;
    /// Longest text read back; an app answering more is not believed (the buffer is ours to allocate).
    const MAX_READ: usize = 1 << 22;
    let send = |msg: u32, w: usize, l: isize| -> Option<usize> {
        let mut out = 0usize;
        let ok = unsafe { SendMessageTimeoutW(edit, msg, WPARAM(w), LPARAM(l), SMTO_ABORTIFHUNG, 2000, Some(&mut out)) };
        (ok.0 != 0).then_some(out)
    };
    let wide: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    let before = || format!("{r}: the app did not answer within 2 s; nothing was changed");
    // A disabled box takes no typing, nor does one inside a disabled window (a modal dialog of its app holds the
    // input); these messages would still change it.
    let takes_input = || -> Result<(), String> {
        let mut w = edit;
        loop {
            if unsafe { !windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(w).as_bool() } {
                return Err(if w == edit {
                    format!("{r} is disabled (greyed out); nothing was changed")
                } else {
                    format!("{r} is in a window that takes no input now (a modal dialog of its app is open?); nothing was changed")
                });
            }
            // Up to its top-level window only: GetParent of a top-level window is its owner (a dialog's main window,
            // which the dialog itself disables).
            use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, GetParent};
            if unsafe { GetAncestor(w, GA_ROOT) } == w {
                return Ok(());
            }
            match unsafe { GetParent(w) } {
                Ok(p) if !p.is_invalid() => w = p,
                _ => return Ok(()),
            }
        }
    };
    takes_input()?;
    // A NUL would end the text early.
    if value.contains('\0') {
        return Err(format!("{r}: the value contains a NUL character, which a text box cannot hold; nothing was changed"));
    }
    // A text longer than the box takes would be cut, after the old text is gone: refuse before touching it.
    let limit = send(EM_GETLIMITTEXT, 0, 0).ok_or_else(before)?;
    let want = wide.len() - 1;
    if limit > 0 && want > limit {
        return Err(format!("{r} takes at most {limit} characters and the value has {want}; nothing was changed"));
    }
    // From here the box may change: a timeout no longer means "nothing changed" (the message can still be handled).
    let after = || {
        format!(
            "{r}: the app did not answer within 2 s; the new text may already be in, or may still go in; check it with \
             ui_tree before going on"
        )
    };
    // Again right before writing: the limit query above ran the app's code, which may have opened a dialog.
    takes_input()?;
    send(EM_SETSEL, 0, -1)
        .ok_or_else(|| format!("{r}: the app did not answer within 2 s; the text was not changed (its selection may have been)"))?;
    send(EM_REPLACESEL, 1, wide.as_ptr() as isize).ok_or_else(after)?; // 1: can be undone, as typing can
    // A password box does not give its text to another program, and one that would (`secret`: it is one by
    // what UI Automation says of it, not by its style) is not asked: nothing is read back.
    let hidden = || secret() || unsafe { GetWindowLongW(edit, GWL_STYLE) } as u32 & ES_PASSWORD != 0;
    if hidden() {
        return Ok("value set (a password box cannot be read back)".into());
    }
    let len = send(WM_GETTEXTLENGTH, 0, 0).ok_or_else(after)?;
    if len > MAX_READ {
        // Its length is told only of a box that is no password box (it may have become one when asked).
        if hidden() {
            return Ok("value set (a password box cannot be read back)".into());
        }
        return Err(format!("{r}: the box reports {len} characters after the change, too many to read back; check it"));
    }
    // Asked again before the text is asked for, and before anything is said of how the reading went.
    if hidden() {
        return Ok("value set (a password box cannot be read back)".into());
    }
    let mut buf = vec![0u16; len + 1];
    let n = send(WM_GETTEXT, buf.len(), buf.as_mut_ptr() as isize).ok_or_else(after)?;
    let held = n == len && send(WM_GETTEXTLENGTH, 0, 0) == Some(len);
    if hidden() {
        return Ok("value set (a password box cannot be read back)".into());
    }
    // The whole text only if the length held while it was read (an app may still be changing it).
    if !held {
        return Err(format!("{r}: the box's text kept changing while it was read back; check it with ui_tree before going on"));
    }
    let now = String::from_utf16_lossy(&buf[..len]);
    // What was read is told only of a box that was no password box all the while.
    if hidden() {
        return Ok("value set (a password box cannot be read back)".into());
    }
    if now == value {
        Ok("value set and read back".into())
    } else {
        // Not what was asked (the box or its app changed it, e.g. to capitals): say what it holds; nothing is undone.
        Err(format!("{r}: the box now holds {now:?}, not the value given; it was not changed back"))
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

/// A combo box whose own edit holds its value: the Win32 one, the extended one (Save As file name), and WinForms'
/// (its class carries a version: "WindowsForms10.COMBOBOX.app.0.378734a"). Not any class that merely contains
/// "combobox": a custom control of that name may keep its own value apart from an inner edit (review, 2026-11-25).
fn is_combo_class(class: &str) -> bool {
    let c = class.to_ascii_lowercase();
    c == "combobox" || c == "comboboxex32" || c.starts_with("windowsforms10.combobox.")
}

#[cfg(test)]
mod tests {
    #[test]
    fn why_a_ref_could_not_be_read_is_told_apart() {
        let say = |code: u32| super::unreadable("@3.4", code as i32);
        assert!(say(0x8004_0201).starts_with("stale ref @3.4: that control is gone"));
        // A program that was slow has not lost the control: the ref is not called stale.
        assert!(say(0x8013_1505).contains("did not answer in time") && !say(0x8013_1505).contains("stale"));
        assert!(say(0x8001_0001).contains("refused the call") && !say(0x8001_0001).contains("stale"));
        for gone in [0x8001_0007, 0x8001_0012, 0x8001_0108, 0x8007_06BA, 0x8007_06BE, 0x8007_06BF] {
            assert!(say(gone).starts_with("stale ref @3.4: its program does not answer any more"), "{gone:#X}: {}", say(gone));
        }
        assert_eq!(say(0x8000_4005), "@3.4 could not be read (error 0x80004005); run ui_tree again");
        // Asking for a pattern: only a failure of the asking is told as one; the rest means it has none.
        assert!(super::not_answered("@3.4", 0x8013_1505u32 as i32).is_some_and(|m| m.contains("did not answer in time")));
        assert_eq!(super::not_answered("@3.4", 0x8000_4002u32 as i32), None);
        assert_eq!(super::not_answered("@3.4", 0), None);
    }

    use super::{is_combo_class, parse};

    #[test]
    fn a_password_boxs_value_is_not_told() {
        assert_eq!(super::shown_value(false, "hello"), "hello");
        let shown = super::shown_value(true, "hunter2");
        assert!(!shown.contains("hunter2") && !shown.is_empty());
        assert_eq!(super::shown_value(true, ""), shown, "nor whether it was emptied");
        // A box says it is none: told. It says it is one, has the Win32 style, or does not say: not told.
        assert!(!super::hides(false, Some(false)));
        assert!(super::hides(false, Some(true)) && super::hides(true, Some(false)) && super::hides(false, None));
        // What is read of a control: an edit box as above; another kind only when it says it is a password.
        use super::keeps_secret;
        assert!(keeps_secret(true, false, Some(true)) && keeps_secret(true, true, Some(false)) && keeps_secret(true, false, None));
        assert!(!keeps_secret(true, false, Some(false)));
        assert!(keeps_secret(false, false, Some(true)));
        assert!(!keeps_secret(false, false, None) && !keeps_secret(false, false, Some(false)));
    }

    #[test]
    fn combo_classes_by_list() {
        assert!(is_combo_class("ComboBox"));
        assert!(is_combo_class("ComboBoxEx32"));
        assert!(is_combo_class("WindowsForms10.COMBOBOX.app.0.378734a"));
        assert!(!is_combo_class("SearchComboBox"));
        assert!(!is_combo_class("MyComboBoxHost"));
        assert!(!is_combo_class("WindowsForms10.EDIT.app.0.378734a"));
    }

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
