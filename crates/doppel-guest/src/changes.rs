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

/// Whether a picture (BGRA) is all one colour: at most one pixel in a thousand is more than a little off the first.
/// A window that has opened but not drawn itself yet comes out so (Chromium: all white, seen 2026-12-03 on a fast PC
/// in a screenshot taken as soon as wait_for saw Edge's title); a drawn one has its frame, text, controls.
fn one_colour(px: &[u8]) -> bool {
    let all = px.as_chunks::<4>().0;
    let Some(first) = all.first() else { return true };
    all.iter().filter(|p| (0..3).any(|c| p[c].abs_diff(first[c]) > 16)).count() <= all.len() / 1000
}

/// How far inside the frame that shows a window's picture is judged (`judged_part`): past the frame's line and its
/// rounded corners.
const PAINT_INSET: i32 = 8;

/// The part (x, y, w, h) of the screen where a window shows a picture of its own: the frame that shows (`frame`,
/// DWMWA_EXTENDED_FRAME_BOUNDS, as x0, y0, x1, y1) within its rectangle (`rect`, which also holds the invisible resize
/// border, where what is behind the window shows), less PAINT_INSET on each side. None when nothing is left.
fn judged_part(rect: [i32; 4], frame: [i32; 4]) -> Option<[i32; 4]> {
    let [l, t] = [frame[0].max(rect[0]) + PAINT_INSET, frame[1].max(rect[1]) + PAINT_INSET];
    let [r, b] = [frame[2].min(rect[2]) - PAINT_INSET, frame[3].min(rect[3]) - PAINT_INSET];
    (r > l && b > t).then_some([l, t, r - l, b - t])
}

/// Wait until the window whose title contains `window` (the one found first, followed by its handle: its title may
/// change meanwhile) has a picture of its own that is more than one colour in a picture of the agent desktop (where
/// it is: a window in front of it counts as its picture; not the grey box of one that does not answer, nor what
/// shows where one that came out all black was left out), at most `timeout`. (painted, ms waited): None when the window is not there (gone,
/// minimized, hidden, off the screen) or `stop` said to stop (a person asks for control: `control_asked`), false
/// when the time ran out.
pub fn wait_painted(window: &str, timeout: Duration, hidden: bool, stop: impl Fn() -> bool) -> (Option<bool>, u64) {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsIconic, IsWindow, IsWindowVisible};
    let t0 = Instant::now();
    let ms = || t0.elapsed().as_millis() as u64;
    let Ok(h) = crate::windows_list::find(window) else { return (None, ms()) };
    loop {
        if stop() {
            return (None, ms());
        }
        let part = unsafe {
            let (mut r, mut f) = (RECT::default(), RECT::default());
            let shown = IsWindow(Some(h)).as_bool() && !IsIconic(h).as_bool() && IsWindowVisible(h).as_bool();
            let rect = (shown && GetWindowRect(h, &mut r).is_ok()).then_some([r.left, r.top, r.right, r.bottom]);
            let framed = DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut f as *mut _ as _, size_of::<RECT>() as u32).is_ok();
            rect.and_then(|rect| judged_part(rect, if framed { [f.left, f.top, f.right, f.bottom] } else { rect }))
        };
        let Some(part) = part else { return (None, ms()) };
        let Ok((pw, ph, px)) = crate::capture::grab_screen(hidden) else { return (None, ms()) };
        let Some(on_screen) = doppel_proto::clamp_rect(part, [0, 0, pw as i32, ph as i32]) else { return (None, ms()) };
        // A grey box or a window left out as black is not its picture (on the hidden desktop: `no_picture_of`).
        let own = !hidden || !crate::capture::no_picture_of(h.0 as usize);
        let painted = own && !one_colour(&crate::capture::cut(&px, pw, on_screen));
        if painted || t0.elapsed() >= timeout {
            return (Some(painted), ms());
        }
        std::thread::sleep(Duration::from_millis(60));
    }
}

/// Wait until the screen has not changed for `quiet`; Err when it is still changing after `timeout`, or when `stop`
/// says to stop (a person asks for control: `control_asked`). Ok(ms waited).
pub fn wait_idle(quiet: Duration, timeout: Duration, hidden: bool, stop: impl Fn() -> bool) -> Result<u64, String> {
    let t0 = Instant::now();
    let mut last: Option<(u32, u32, Vec<u8>)> = None;
    let mut still_since = t0;
    loop {
        if stop() {
            return Err(format!(
                "stopped waiting after {:.1} s: a person asked for control of the agent desktop at a viewer. hand_off says whether they have it; with wait_s it waits until they hand it back",
                t0.elapsed().as_secs_f64()
            ));
        }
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
    fn a_window_not_drawn_yet_is_one_colour_and_a_drawn_one_is_not() {
        let white = [255, 255, 255, 255].repeat(10_000);
        assert!(one_colour(&white) && one_colour(&[]));
        // A few stray pixels (one in a thousand) and small differences (no more than 16) are still one colour.
        let mut almost = white.clone();
        for px in almost[4..].as_chunks_mut::<4>().0 {
            px[1] = 240;
        }
        for px in almost[(10_000 - 10) * 4..].as_chunks_mut::<4>().0 {
            px[..3].fill(0);
        }
        assert!(one_colour(&almost));
        // Text or a frame: more than that differs.
        let mut drawn = white;
        for px in drawn[(10_000 - 11) * 4..].as_chunks_mut::<4>().0 {
            px[2] = 0;
        }
        assert!(!one_colour(&drawn));
    }

    #[test]
    fn what_shows_behind_the_invisible_border_and_the_frame_line_is_not_judged() {
        // As the school PC's first picture (2026-12-03): Edge's rectangle at 10,10 holds a resize border 7 px wide
        // (left, right, bottom) where the dark background shows, then a frame line, and white inside.
        let (w, h) = (120, 120);
        let (rect, frame) = ([10, 10, 110, 110], [17, 10, 103, 103]);
        let mut px = [48, 42, 37, 255].repeat(w * h);
        let fill = |px: &mut [u8], [x0, y0, x1, y1]: [i32; 4], c: [u8; 4]| {
            for y in y0..y1 {
                for x in x0..x1 {
                    px[(y as usize * w + x as usize) * 4..][..4].copy_from_slice(&c);
                }
            }
        };
        fill(&mut px, frame, [60, 60, 60, 255]);
        fill(&mut px, [18, 11, 102, 102], [255, 255, 255, 255]);
        let whole = [rect[0], rect[1], rect[2] - rect[0], rect[3] - rect[1]];
        assert!(!one_colour(&crate::capture::cut(&px, w as u32, whole)), "the rectangle: not one colour, though nothing is drawn");
        let part = judged_part(rect, frame).unwrap();
        assert_eq!(part, [25, 18, 70, 77]);
        assert!(one_colour(&crate::capture::cut(&px, w as u32, part)));
        // Something drawn inside is seen.
        fill(&mut px, [40, 40, 60, 42], [0, 0, 0, 255]);
        assert!(!one_colour(&crate::capture::cut(&px, w as u32, judged_part(rect, frame).unwrap())));
        // A frame that cannot be read is the rectangle; a window smaller than the insets has nothing to judge.
        assert_eq!(judged_part(rect, rect), Some([18, 18, 84, 84]));
        assert_eq!(judged_part([0, 0, 16, 40], [0, 0, 16, 40]), None);
    }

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
