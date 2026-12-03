//! What an action changed on the agent desktop, returned with its reply so the agent need not look again: windows
//! that opened, closed or were renamed, and which window is in front. And `wait_idle`: wait until the screen stops
//! changing (a blinking caret aside).

use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;

/// The titled windows (handle, title), front to back, and the front window.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Snap {
    pub wins: Vec<(usize, String)>,
    pub front: Option<usize>,
    /// Those of `wins` that are disabled (a modal dialog of theirs holds the input, or the app turned them off).
    pub disabled: Vec<usize>,
}

pub fn snap() -> Snap {
    let hs = crate::windows_list::visible(true);
    let disabled = hs
        .iter()
        .filter(|h| unsafe { !windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(**h).as_bool() })
        .map(|h| h.0 as usize)
        .collect();
    let wins = hs.into_iter().map(|h| (h.0 as usize, title(h))).collect();
    Snap { wins, front: crate::windows_list::foreground().map(|h| h.0 as usize), disabled }
}

fn title(h: HWND) -> String {
    crate::windows_list::title_of(h) // the whole title: a change after the first 255 characters still counts
}

/// After an action that may open or retitle a window: look again for up to `wait`, stopping at the first change.
pub fn after(before: &Snap, wait: Duration) -> Vec<String> {
    let t0 = Instant::now();
    loop {
        let now = snap();
        let d = diff(before, &now);
        if !d.is_empty() || t0.elapsed() >= wait {
            return d;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// One line per change, e.g. `opened "Save As"`, `"dd-test" is now "saved"`, `front: "Notepad"`.
pub fn diff(a: &Snap, b: &Snap) -> Vec<String> {
    let mut out = Vec::new();
    for (h, t) in &b.wins {
        match a.wins.iter().find(|(ah, _)| ah == h) {
            None => out.push(format!("opened {t:?}")),
            Some((_, old)) if old != t => out.push(format!("{old:?} is now {t:?}")),
            _ => {}
        }
        if a.wins.iter().any(|(ah, _)| ah == h) && a.disabled.contains(h) != b.disabled.contains(h) {
            out.push(format!("{t:?} is now {}", if b.disabled.contains(h) { "disabled" } else { "enabled" }));
        }
    }
    for (h, t) in &a.wins {
        if !b.wins.iter().any(|(bh, _)| bh == h) {
            out.push(format!("closed {t:?}"));
        }
    }
    if a.front != b.front
        && let Some(f) = b.front
        && let Some((_, t)) = b.wins.iter().find(|(h, _)| *h == f)
        && !out.iter().any(|l| l == &format!("opened {t:?}"))
    {
        out.push(format!("front: {t:?}"));
    }
    out
}

/// Pixels that may differ between two captures and still count as "no change": a text caret is about 2 x 20.
const CARET_PIXELS: usize = 200;

fn changed_pixels(current: &[u8], previous: &[u8]) -> bool {
    current.as_chunks::<4>().0.iter().zip(previous.as_chunks::<4>().0).filter(|(a, b)| a[..3] != b[..3]).count() > CARET_PIXELS
}

/// Wait until the screen has not changed for `quiet`; Err when it is still changing after `timeout`. Ok(ms waited).
pub fn wait_idle(quiet: Duration, timeout: Duration, hidden: bool) -> Result<u64, String> {
    let t0 = Instant::now();
    let mut last: Option<(u32, u32, Vec<u8>)> = None;
    let mut still_since = t0;
    loop {
        let (w, h, px) = crate::capture::grab_screen(hidden).map_err(|e| e.to_string())?;
        let changed = match &last {
            Some((lw, lh, lpx)) if (*lw, *lh) == (w, h) => {
                changed_pixels(&px, lpx)
            }
            _ => true,
        };
        let now = Instant::now();
        if changed {
            still_since = now;
        } else if now - still_since >= quiet {
            return Ok((now - t0).as_millis() as u64);
        }
        if now - t0 >= timeout {
            return Err(format!("the screen was still changing after {:.1} s", (now - t0).as_secs_f64()));
        }
        last = Some((w, h, px));
        std::thread::sleep(Duration::from_millis(60));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_tolerates_caret_pixels_and_ignores_alpha() {
        let before = vec![0; 201 * 4];
        let mut after = [0, 0, 0, 255].repeat(201);
        assert!(!changed_pixels(&after, &before));
        for px in after[..200 * 4].as_chunks_mut::<4>().0 {
            px[..3].fill(255);
        }
        assert!(!changed_pixels(&after, &before));
        for channel in 0..3 {
            after[200 * 4 + channel] = 1;
            assert!(changed_pixels(&after, &before));
            after[200 * 4 + channel] = 0;
        }
    }

    fn s(wins: &[(usize, &str)], front: Option<usize>) -> Snap {
        Snap { wins: wins.iter().map(|(h, t)| (*h, t.to_string())).collect(), front, disabled: Vec::new() }
    }

    #[test]
    fn describes_what_changed() {
        let a = s(&[(1, "Editor"), (2, "Mail")], Some(1));
        assert!(diff(&a, &a).is_empty());
        let b = s(&[(3, "Save As"), (1, "Editor"), (2, "Mail")], Some(3));
        assert_eq!(diff(&a, &b), ["opened \"Save As\""]); // its own "front" line would only repeat it
        let c = s(&[(1, "saved - Editor")], Some(1));
        assert_eq!(diff(&a, &c), ["\"Editor\" is now \"saved - Editor\"", "closed \"Mail\""]);
        let d = s(&[(1, "Editor"), (2, "Mail")], Some(2));
        assert_eq!(diff(&a, &d), ["front: \"Mail\""]);
    }

    #[test]
    fn an_existing_window_reports_both_modal_state_changes() {
        let open = s(&[(1, "Editor")], Some(1));
        let mut blocked = open.clone();
        blocked.disabled.push(1);
        assert_eq!(diff(&open, &blocked), ["\"Editor\" is now disabled"]);
        assert_eq!(diff(&blocked, &open), ["\"Editor\" is now enabled"]);
    }
}
