//! What an input action did, graded for its reply (docs/overnight.md "Effect reporting", the user's choices of
//! 2026-11-25): `confirmed` when the target control's own state, read back, changed; `changed` when windows or the
//! keyboard focus did; for a click at coordinates with neither, a weak `changed (pixels only)` when the picture
//! around the point changed; else `unverified`, which means "not seen", not "failed".

use std::time::{Duration, Instant};

use doppel_proto::Action;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::{
    IUIAutomationElement, IUIAutomationExpandCollapsePattern, IUIAutomationSelectionItemPattern, IUIAutomationTogglePattern,
    IUIAutomationValuePattern, TreeScope_Descendants, UIA_ExpandCollapsePatternId, UIA_HasKeyboardFocusPropertyId,
    UIA_SelectionItemPatternId, UIA_TogglePatternId, UIA_ValuePatternId,
};
use windows::Win32::UI::WindowsAndMessaging::{GUITHREADINFO, GetGUIThreadInfo, GetWindowThreadProcessId};

use crate::changes::{self, Snap};

/// How long an action's effect is looked for; the look stops at the first change.
pub const WAIT: Duration = Duration::from_millis(300);
/// Half the side of the picture compared around a clicked point.
const BOX: i32 = 80;
/// Pixels that may differ and still count as unchanged (a blinking caret is about 2 x 20).
const NOISE: usize = 200;
/// Longest value quoted in a reply.
const QUOTE: usize = 60;

/// The state of a control that its own patterns report.
#[derive(Clone, Debug, Default, PartialEq)]
struct State {
    name: Option<String>,
    value: Option<String>,
    /// A slider's or progress bar's number (RangeValue), apart from `value`: a failed read of one must not look like
    /// a change of the other.
    range: Option<String>,
    toggle: Option<i32>,
    selected: Option<bool>,
    expanded: Option<i32>,
    enabled: Option<bool>,
}

pub struct Before {
    snap: Snap,
    /// Every untitled window showing before (menus of other windows too), so one that comes back to the front is
    /// not taken for a new one.
    shown: Vec<usize>,
    /// The front window's open menus and drop-downs (untitled windows, which `snap` leaves out).
    popups: Vec<usize>,
    focus: usize,
    /// For keys and typing: the element holding the keyboard focus inside the focused window (a link or field of a
    /// web page shares one window with the rest of the page).
    focus_el: Option<IUIAutomationElement>,
    target: Option<(IUIAutomationElement, State)>,
    /// For a click at coordinates: the point and the picture around it.
    pixels: Option<(i32, i32, Vec<u8>)>,
    hidden: bool,
}

/// Whether `action` gets an effect line.
pub fn applies(action: &Action) -> bool {
    matches!(action, Action::Click { .. } | Action::ClickRef { .. } | Action::Key { .. } | Action::TypeText { .. })
}

/// Look before the action.
pub fn before(action: &Action, hidden: bool) -> Before {
    let target = match action {
        Action::Click { x, y, .. } => crate::ui_tree::element_at(*x, *y),
        Action::ClickRef { target, .. } => crate::refs::element(target).ok(),
        _ => focused_control(hidden),
    }
    .and_then(|el| state(&el).map(|s| (el, s)));
    let pixels = match action {
        Action::Click { x, y, .. } => around(*x, *y, hidden, GRAB).map(|px| (*x, *y, px)),
        _ => None,
    };
    let shown = crate::windows_list::visible(false).into_iter().map(|h| h.0 as usize).collect();
    let focus_el = matches!(action, Action::Key { .. } | Action::TypeText { .. }).then(|| focused_inner(hidden)).flatten();
    Before { snap: changes::snap(), shown, popups: popups(), focus: focus(), focus_el, target, pixels, hidden }
}

/// Look after the action, for up to WAIT, and say what was seen: one line per grade, then a Next hint when nothing was.
pub fn after(b: &Before) -> Vec<String> {
    let t0 = Instant::now();
    let mut last_tick = 0u128;
    loop {
        let windows = changes::diff(&b.snap, &changes::snap());
        let f = focus();
        let moved = (f != 0 && f != b.focus).then(|| format!("focus moved to {}", label_of_window(f)));
        let now = popups();
        // Gone, hidden or cloaked: `visible` leaves all three out.
        let showing: Vec<usize> = crate::windows_list::visible(false).into_iter().map(|h| h.0 as usize).collect();
        let menus = if now.iter().any(|p| !b.popups.contains(p) && !b.shown.contains(p)) {
            Some("a pop-up window opened (a menu, drop-down or the like; ui_tree lists it first)".to_string())
        } else if b.popups.iter().any(|p| !showing.contains(p)) {
            Some("a pop-up window closed".to_string())
        } else {
            None
        };
        let own = b.target.as_ref().and_then(|(el, s)| state(el).and_then(|n| describe(el, s, &n)));
        // Pixels near a coordinate click, now and then during the wait (a short flash would be gone by the end).
        let tick = t0.elapsed().as_millis() / 100;
        let pixels = match &b.pixels {
            Some((x, y, px))
                if own.is_none()
                    && windows.is_empty()
                    && moved.is_none()
                    && menus.is_none()
                    && tick != last_tick
                    && t0.elapsed() < WAIT =>
            {
                last_tick = tick;
                around(*x, *y, b.hidden, WAIT.saturating_sub(t0.elapsed())).is_some_and(|now| differs(px, &now)).then_some((*x, *y))
            }
            _ => None,
        };
        if own.is_some() || !windows.is_empty() || moved.is_some() || menus.is_some() || pixels.is_some() || t0.elapsed() >= WAIT {
            let mut out = Vec::new();
            let confirmed = own.is_some();
            if let Some(c) = own {
                out.push(format!("confirmed: {c}"));
            }
            // Focus moving inside one window (Tab between two links of a page): looked at once, at the end, when the
            // focused window stayed the same; an element that cannot be found or compared is unknown, not moved.
            let inner = if !confirmed && moved.is_none()
                && let Some(before) = &b.focus_el
                && let Some(now) = focused_inner(b.hidden)
                && let Some(uia) = crate::ui_tree::uia()
                && unsafe { uia.CompareElements(before, &now) }.is_ok_and(|same| !same.as_bool())
            {
                Some(format!("focus moved to {}", crate::ui_tree::short_label(&now)))
            } else {
                None
            };
            let seen: Vec<String> = windows.into_iter().chain(menus).chain(moved).chain(inner).collect();
            if !seen.is_empty() {
                out.push(format!("changed: {}", seen.join("; ")));
            }
            if out.is_empty()
                && let Some((x, y)) = pixels
            {
                out.push(format!("changed (pixels only): the picture around {x},{y} changed; nothing else showed it"));
            }
            if out.is_empty() {
                out.push("unverified: nothing visible changed (the app may still act, or only pixels changed)".into());
                out.push("Next: screenshot to check, or wait_for the result".into());
            }
            return out;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn popups() -> Vec<usize> {
    crate::windows_list::foreground().map(|h| crate::windows_list::popups_of(h).into_iter().map(|p| p.0 as usize).collect()).unwrap_or_default()
}

/// The keyboard focus of the front window's thread (0 when there is none).
fn focus() -> usize {
    let Some(top) = crate::windows_list::foreground() else { return 0 };
    let tid = unsafe { GetWindowThreadProcessId(top, None) };
    let mut gti = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    if tid != 0 && unsafe { GetGUIThreadInfo(tid, &mut gti) }.is_ok() { gti.hwndFocus.0 as usize } else { 0 }
}

/// The control keys and typing go to (on the hidden desktop the same one the keys are sent to: the focus, else the
/// last clicked control), or in a browser-like window its focused element inside.
fn focused_control(hidden: bool) -> Option<IUIAutomationElement> {
    let f = if hidden { crate::hidden_input::typing_target().map_or(0, |h| h.0 as usize) } else { focus() };
    if f == 0 {
        return None;
    }
    let uia = crate::ui_tree::uia()?;
    unsafe {
        let el = crate::ui_tree::element_of(HWND(f as *mut _))?;
        if el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).is_ok() {
            return Some(el);
        }
        let cond = uia.CreatePropertyCondition(UIA_HasKeyboardFocusPropertyId, &windows::Win32::System::Variant::VARIANT::from(true)).ok()?;
        el.FindFirst(TreeScope_Descendants, &cond).ok().or(Some(el))
    }
}

/// The element with the keyboard focus inside the window keys go to, found by UI Automation's HasKeyboardFocus in that
/// window's subtree. Not GetFocusedElement: on the hidden desktop it could follow the user's own desktop. None when
/// the window or the element cannot be found (no stand-in: a window element would look like a focus move).
fn focused_inner(hidden: bool) -> Option<IUIAutomationElement> {
    let f = if hidden { crate::hidden_input::typing_target().map_or(0, |h| h.0 as usize) } else { focus() };
    if f == 0 {
        return None;
    }
    let uia = crate::ui_tree::uia()?;
    unsafe {
        let el = crate::ui_tree::element_of(HWND(f as *mut _))?;
        let cond = uia.CreatePropertyCondition(UIA_HasKeyboardFocusPropertyId, &windows::Win32::System::Variant::VARIANT::from(true)).ok()?;
        el.FindFirst(windows::Win32::UI::Accessibility::TreeScope_Subtree, &cond).ok()
    }
}

fn state(el: &IUIAutomationElement) -> Option<State> {
    unsafe {
        // An element that is gone answers nothing; its state is unknown, not changed.
        // An element that is gone answers nothing (every element has a control type); its state is unknown.
        el.CurrentControlType().ok()?;
        let given = |id| el.GetCurrentPropertyValueEx(id, true).ok();
        use windows::Win32::System::Variant::{VT_BOOL, VT_BSTR};
        use windows::Win32::UI::Accessibility::{UIA_IsEnabledPropertyId, UIA_NamePropertyId};
        // Asked with "ignore default": a property the provider does not supply comes back as not supported instead of
        // UI Automation's default (false, ""), which must not read as a change.
        let name = given(UIA_NamePropertyId).filter(|v| v.vt() == VT_BSTR).and_then(|v| windows::core::BSTR::try_from(&v).ok()).map(|b| b.to_string());
        let enabled = given(UIA_IsEnabledPropertyId).filter(|v| v.vt() == VT_BOOL).and_then(|v| bool::try_from(&v).ok());
        // Asked once: whether it is a password box (its value and range are not told then).
        let secret = crate::refs::secret(el, true);
        Some(State {
            name,
            // Not of a box that hides what it holds: no line says what it reads now, nor that it changed.
            value: el
                .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                .ok()
                .filter(|_| !secret)
                .and_then(|p| p.CurrentValue().ok())
                .map(|v| v.to_string())
                .filter(|v| !crate::refs::masked(v)),
            // A number a password box holds (a PIN given as a range) is not told either.
            range: {
                use windows::Win32::UI::Accessibility::{IUIAutomationRangeValuePattern, UIA_RangeValuePatternId};
                el.GetCurrentPatternAs::<IUIAutomationRangeValuePattern>(UIA_RangeValuePatternId)
                    .ok()
                    .filter(|_| !secret)
                    .and_then(|p| p.CurrentValue().ok())
                    .map(|v| v.to_string())
            },
            toggle: el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId).ok().and_then(|p| p.CurrentToggleState().ok()).map(|t| t.0),
            selected: el
                .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
                .ok()
                .and_then(|p| p.CurrentIsSelected().ok())
                .map(|b| b.as_bool()),
            expanded: el
                .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)
                .ok()
                .and_then(|p| p.CurrentExpandCollapseState().ok())
                .map(|s| s.0),
            enabled,
        })
    }
}

/// Two readings of the same property differ: both read, and not equal. A property that could not be read once is
/// unknown, not changed (a failed read must not turn into "is now off").
fn moved<T: PartialEq>(a: &Option<T>, b: &Option<T>) -> bool {
    matches!((a, b), (Some(x), Some(y)) if x != y)
}

/// What changed in a control's own state, most telling first; None when nothing known changed.
fn describe(el: &IUIAutomationElement, a: &State, b: &State) -> Option<String> {
    let who = crate::ui_tree::short_label(el);
    Some(if moved(&a.toggle, &b.toggle) {
        let s = match b.toggle {
            Some(1) => "on",
            Some(2) => "mixed",
            _ => "off",
        };
        format!("{who} is now {s} (read back)")
    } else if moved(&a.selected, &b.selected) {
        format!("{who} is now {} (read back)", if b.selected == Some(true) { "selected" } else { "not selected" })
    } else if moved(&a.expanded, &b.expanded) {
        let s = match b.expanded {
            Some(0) => "collapsed",
            Some(1) => "expanded",
            Some(2) => "partly expanded",
            _ => "a leaf (nothing to expand)",
        };
        format!("{who} is now {s} (read back)")
    } else if moved(&a.value, &b.value) {
        let full = b.value.clone().unwrap_or_default();
        let v: String = full.chars().take(QUOTE).collect();
        let more = if v.len() < full.len() { format!(" (first {QUOTE} of {} characters)", full.chars().count()) } else { String::new() };
        format!("{who} now reads {v:?}{more} (read back)")
    } else if moved(&a.range, &b.range) {
        format!("{who} is now at {} (read back)", b.range.clone().unwrap_or_default())
    } else if moved(&a.enabled, &b.enabled) {
        format!("{who} is now {} (read back)", if b.enabled == Some(true) { "enabled" } else { "disabled" })
    } else if moved(&a.name, &b.name) {
        format!("{who} is now named {:?} (read back)", b.name.clone().unwrap_or_default())
    } else {
        return None;
    })
}

fn label_of_window(h: usize) -> String {
    crate::ui_tree::element_of(HWND(h as *mut _))
        .map(|el| crate::ui_tree::short_label(&el))
        .unwrap_or_else(|| "another control".into())
}

/// Longest a picture may take; a capture waits on every window's drawing (PrintWindow on the hidden desktop), and
/// one slow window must not hold up the reply. A capture that takes longer is left to finish on its own.
const GRAB: Duration = Duration::from_millis(150);

/// The picture (BGRA) in a box around (x, y), from a capture of the agent desktop; None when the capture is slow.
fn around(x: i32, y: i32, hidden: bool, wait: Duration) -> Option<Vec<u8>> {
    // One capture at a time: one that is still stuck on a slow window means no picture now, not another thread.
    static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if BUSY.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return None;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let started = std::thread::Builder::new().spawn(move || {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
        let _ = tx.send(crate::capture::grab_screen(hidden).ok());
        BUSY.store(false, std::sync::atomic::Ordering::Release);
    });
    if started.is_err() {
        BUSY.store(false, std::sync::atomic::Ordering::Release);
        return None;
    }
    let (w, h, px) = rx.recv_timeout(wait.min(GRAB)).ok()??;
    let (w, h) = (w as i32, h as i32);
    let (x0, y0, x1, y1) = (x.saturating_sub(BOX).max(0), y.saturating_sub(BOX).max(0), x.saturating_add(BOX).min(w), y.saturating_add(BOX).min(h));
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    let mut out = Vec::with_capacity(((x1 - x0) * (y1 - y0) * 4) as usize);
    for row in y0..y1 {
        let start = ((row * w + x0) * 4) as usize;
        out.extend_from_slice(px.get(start..start + ((x1 - x0) * 4) as usize)?);
    }
    Some(out)
}

fn differs(a: &[u8], b: &[u8]) -> bool {
    a.len() != b.len() || a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).filter(|(p, q)| p[..3] != q[..3]).count() > NOISE
}

#[cfg(test)]
mod tests {
    use super::{differs, moved};

    #[test]
    fn an_unread_property_is_not_a_change() {
        assert!(!moved(&Some(1), &None));
        assert!(!moved::<i32>(&None, &Some(0)));
        assert!(moved(&Some(1), &Some(0)));
        assert!(!moved(&Some(1), &Some(1)));
    }

    #[test]
    fn a_caret_is_not_a_change() {
        let a = vec![0u8; 160 * 160 * 4];
        let mut b = a.clone();
        for p in b.chunks_mut(4).take(40) {
            p[0] = 255; // a 2 x 20 caret
        }
        assert!(!differs(&a, &b));
        for p in b.chunks_mut(4).take(1000) {
            p[1] = 255;
        }
        assert!(differs(&a, &b));
    }
}
