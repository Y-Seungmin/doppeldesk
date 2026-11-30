//! What the person's IME is composing while they have control (docs/design/ime-caret.md, A′). The system's own
//! composition box is not shown (`WM_IME_SETCONTEXT`): the composition is drawn on the picture, where the agent
//! desktop's caret is (`Live::caret`), in the caret's height and underlined. It stays in this window: only what the
//! IME commits goes to the agent desktop (WM_IME_CHAR, `ctl::input`). Where the caret is not told (a WPF box), it
//! is drawn beside the last place the person pressed; where nothing was pressed either, on the status line.

use super::*;
use windows::Win32::UI::Input::Ime::{CPS_CANCEL, GCS_COMPSTR, ISC_SHOWUICOMPOSITIONWINDOW, ImmGetCompositionStringW, ImmGetContext, ImmNotifyIME, ImmReleaseContext, NI_COMPOSITIONSTR};

/// What is being composed, and where the person last pressed on the picture.
#[derive(Default)]
pub(super) struct Ime {
    /// What the IME is composing now (never sent: what it commits is typed).
    pub(super) text: String,
    /// The last press on the picture while in control (agent desktop pixels).
    pub(super) pressed: Option<(i32, i32)>,
}

impl Ime {
    /// A composition message came: `now` is what is composed (None: nothing, it was committed or given up).
    /// Kept only while this window's control is confirmed (`live`). True when what is drawn changes.
    pub(super) fn composed(&mut self, now: Option<String>, live: bool) -> bool {
        let now = now.filter(|_| live).unwrap_or_default();
        let changed = now != self.text;
        self.text = now;
        changed
    }

    /// Looked at with every tick. Control is not this window's (any more): what was being composed is dropped,
    /// and true says the IME is to drop it too (`cancel`), so it is not committed into the next control; the
    /// last press is of the control that ended.
    pub(super) fn settle(&mut self, live: bool) -> bool {
        if live {
            return false;
        }
        self.pressed = None;
        !std::mem::take(&mut self.text).is_empty()
    }
}

/// Where the composition is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Place {
    /// At the caret (agent desktop pixels: left, top, right, bottom).
    Caret([i32; 4]),
    /// Beside the last press (agent desktop pixels).
    Beside((i32, i32)),
    /// On the status line.
    Status,
}

/// The caret when the agent desktop tells it; else the last press; else the status line.
pub(super) fn place(caret: Option<[i32; 4]>, pressed: Option<(i32, i32)>) -> Place {
    match (caret, pressed) {
        (Some(c), _) => Place::Caret(c),
        (None, Some(p)) => Place::Beside(p),
        (None, None) => Place::Status,
    }
}

/// The system's composition window is not to be shown for this window: `WM_IME_SETCONTEXT`'s flags without it.
pub(super) fn no_box(lp: LPARAM) -> LPARAM {
    LPARAM(lp.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize))
}

/// Whether a `WM_IME_COMPOSITION` carries what is being composed (else it ended: committed, or given up).
pub(super) fn carries(lp: LPARAM) -> bool {
    lp.0 as u32 & GCS_COMPSTR.0 != 0
}

/// What the IME of this window is composing now.
pub(super) fn composing(hwnd: HWND) -> String {
    // A composition can not be made with messages from outside: a debug build takes one from the environment,
    // for pictures of the window (docs/tools), when it is sent a WM_IME_COMPOSITION that carries one.
    #[cfg(debug_assertions)]
    if let Ok(t) = std::env::var("DOPPEL_TEST_COMPOSING") {
        return t;
    }
    unsafe {
        let himc = ImmGetContext(hwnd);
        if himc.is_invalid() {
            return String::new();
        }
        let bytes = ImmGetCompositionStringW(himc, GCS_COMPSTR, None, 0).max(0) as usize;
        let mut buf = vec![0u16; bytes / 2];
        let got = if buf.is_empty() { 0 } else { ImmGetCompositionStringW(himc, GCS_COMPSTR, Some(buf.as_mut_ptr().cast()), (buf.len() * 2) as u32) };
        let _ = ImmReleaseContext(hwnd, himc);
        String::from_utf16_lossy(&buf[..(got.max(0) as usize / 2).min(buf.len())])
    }
}

/// Tell the IME of this window to give up what it is composing. Not while the state is in use: the IME answers
/// with composition messages at once.
pub(super) fn cancel(hwnd: HWND) {
    unsafe {
        let himc = ImmGetContext(hwnd);
        if !himc.is_invalid() {
            let _ = ImmNotifyIME(himc, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
            let _ = ImmReleaseContext(hwnd, himc);
        }
    }
}

/// The colour of the frame's picture at a point of the agent desktop (`part`: what the picture shows), if the
/// picture has that point.
pub(super) fn ground_at(f: &Frame, part: [i32; 4], p: (i32, i32)) -> Option<Rgb> {
    if part[2] <= 0 || part[3] <= 0 || f.w <= 0 || f.h <= 0 {
        return None;
    }
    let x = ((p.0 as i64 - part[0] as i64) * f.w as i64).div_euclid(part[2] as i64);
    let y = ((p.1 as i64 - part[1] as i64) * f.h as i64).div_euclid(part[3] as i64);
    if !(0..f.w as i64).contains(&x) || !(0..f.h as i64).contains(&y) {
        return None;
    }
    let i = (y as usize * f.w as usize + x as usize) * 4;
    f.bgra.get(i..i + 3).map(|b| (b[2], b[1], b[0]))
}

/// Dark letters on a light ground, light ones on a dark ground.
pub(super) fn ink_on((r, g, b): Rgb) -> Rgb {
    if 0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32 >= 140.0 { (0x1a, 0x1a, 0x1a) } else { (0xf2, 0xf2, 0xf2) }
}

/// The size of the letters for a caret `high` pixels high in the window: the caret is as high as a line.
pub(super) fn letter_size(high: f32, k: f32) -> f32 {
    (high / k.max(0.1) * 0.72).clamp(7.0, 160.0)
}

/// Draw `text` at `at`: `spot` takes agent desktop pixels to window pixels, `ground` tells the picture's colour at
/// a point of the agent desktop. At the caret: in its height, on the colour beside it, underlined in `colour`.
/// Beside a press: in a small box of that colour. (On the status line it is said, not drawn here.)
pub(super) fn draw(canvas: &Canvas, k: f32, text: &str, at: Place, spot: &dyn Fn((f64, f64)) -> (f64, f64), ground: &dyn Fn((i32, i32)) -> Option<Rgb>, colour: Rgb) {
    let near = |v: f64| v.clamp(-100_000.0, 100_000.0) as i32;
    let under = look::line(k, 2.0);
    match at {
        Place::Caret(c) => {
            let (a, z) = (spot((c[0] as f64, c[1] as f64)), spot((c[2] as f64, c[3] as f64)));
            let font = Font::text(letter_size((z.1 - a.1) as f32, k), 400);
            let left = near(a.0);
            let r = RECT { left, top: near(a.1), right: left + canvas.width(text, font) + px(k, 2.0), bottom: near(z.1) };
            // The line's own ground, a little right of the caret near its top (where letters seldom reach).
            let back = ground((c[2] + 2, c[1] + 1)).unwrap_or(look::WHITE);
            canvas.fill(r, back, 1.0);
            canvas.text(r, text, font, ink_on(back), false);
            canvas.fill(RECT { top: r.bottom - under.ceil() as i32, ..r }, colour, 1.0);
        }
        Place::Beside(p) => {
            let (x, y) = spot((p.0 as f64, p.1 as f64));
            let font = Font::text(15.0, 400);
            let (w, h) = (canvas.width(text, font) + px(k, 12.0), px(k, 28.0));
            let left = near(x) + px(k, 14.0);
            let r = RECT { left, top: near(y) - h / 2, right: left + w, bottom: near(y) - h / 2 + h };
            let back = ground(p).unwrap_or(look::WHITE);
            canvas.fill_round(r, px(k, 5.0) as f32, back, 1.0);
            canvas.frame_round(r, px(k, 5.0) as f32, look::line(k, 1.0), colour, 1.0);
            let inside = RECT { left: r.left + px(k, 6.0), right: r.right - px(k, 6.0), top: r.top + px(k, 2.0), bottom: r.bottom - px(k, 4.0) };
            canvas.text(inside, text, font, ink_on(back), false);
            canvas.fill(RECT { top: inside.bottom - under.ceil() as i32, bottom: inside.bottom, ..inside }, colour, 1.0);
        }
        Place::Status => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_composed_is_kept_while_in_control_and_dropped_when_it_ends() {
        let mut ime = Ime::default();
        // Begun, changed, committed (or given up: the same message without what is composed).
        assert!(ime.composed(Some("ㅅ".into()), true) && ime.text == "ㅅ");
        assert!(ime.composed(Some("세".into()), true) && ime.text == "세");
        assert!(!ime.composed(Some("세".into()), true), "the same: nothing to draw anew");
        assert!(ime.composed(None, true) && ime.text.is_empty());
        // Not this window's control: nothing is kept.
        assert!(!ime.composed(Some("가".into()), false) && ime.text.is_empty());
        // Control ends while composing: dropped, and the IME is told to drop it too; not again after that.
        ime.composed(Some("가".into()), true);
        ime.pressed = Some((1, 2));
        assert!(!ime.settle(true) && ime.text == "가");
        assert!(ime.settle(false) && ime.text.is_empty() && ime.pressed.is_none());
        assert!(!ime.settle(false));
    }

    #[test]
    fn the_composition_goes_to_the_caret_else_beside_the_press_else_the_status_line() {
        let caret = [178, 116, 179, 146];
        assert_eq!(place(Some(caret), Some((5, 5))), Place::Caret(caret));
        assert_eq!(place(None, Some((5, 5))), Place::Beside((5, 5)));
        assert_eq!(place(None, None), Place::Status);
    }

    #[test]
    fn the_system_box_is_turned_off_and_only_a_composition_carries_text() {
        let all = LPARAM(0xC000_000F_u32 as isize);
        assert_eq!(no_box(all).0 as u32, 0x4000_000F);
        assert!(carries(LPARAM(0x1B9)) && !carries(LPARAM(0x800)), "GCS_COMPSTR is 8; a result alone is 0x800");
    }

    #[test]
    fn the_ground_is_read_where_the_picture_has_the_point() {
        // A 4x2 picture of the part of the desktop at (100, 50), 8x4 pixels: one picture pixel is two of the desktop.
        let mut bgra = vec![0u8; 4 * 2 * 4];
        bgra[(4 + 3) * 4..(4 + 3) * 4 + 3].copy_from_slice(&[3, 2, 1]);
        let f = Frame::new(4, 2, bgra);
        assert_eq!(ground_at(&f, [100, 50, 8, 4], (107, 53)), Some((1, 2, 3)));
        assert_eq!(ground_at(&f, [100, 50, 8, 4], (100, 50)), Some((0, 0, 0)));
        assert_eq!(ground_at(&f, [100, 50, 8, 4], (99, 50)), None);
        assert_eq!(ground_at(&f, [100, 50, 8, 4], (108, 50)), None);
        assert_eq!(ground_at(&f, [0, 0, 0, 4], (0, 0)), None);
        assert_eq!(ink_on((255, 255, 255)), (0x1a, 0x1a, 0x1a));
        assert_eq!(ink_on((0x1e, 0x1e, 0x1e)), (0xf2, 0xf2, 0xf2));
        // A caret 30 window pixels high at 125 %: letters of 17.28 (as large as the line's).
        assert!((letter_size(30.0, 1.25) - 17.28).abs() < 0.01);
    }
}
