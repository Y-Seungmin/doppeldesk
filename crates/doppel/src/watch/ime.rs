//! What the person's IME is composing while they have control (docs/design/ime-caret.md, A′). The system's own
//! composition box is not shown (`WM_IME_SETCONTEXT`): the composition is drawn on the picture, where the agent
//! desktop's caret is (`Live::caret`), in the caret's height and underlined. It stays in this window: only what the
//! IME commits goes to the agent desktop (WM_IME_CHAR, `ctl::input`). Where the caret is not told (a WPF box), it
//! is drawn beside the last place the person pressed; where nothing was pressed either, on the status line.

use super::*;
use windows::Win32::UI::Input::Ime::{CPS_CANCEL, GCS_COMPSTR, HIMC, ISC_SHOWUICOMPOSITIONWINDOW, ImmGetCompositionStringW, ImmGetContext, ImmNotifyIME, ImmReleaseContext, NI_COMPOSITIONSTR};

/// What is being composed, and where the person last pressed on the picture.
#[derive(Default)]
pub(super) struct Ime {
    /// What the IME is composing now (never sent: what it commits is typed).
    pub(super) text: String,
    /// The last press on the picture while in control (agent desktop pixels).
    pub(super) pressed: Option<(i32, i32)>,
    /// Whether the IME has a composition going, kept or not (one that goes on after control ended is to be
    /// given up all the same).
    open: bool,
}

impl Ime {
    /// A composition message came: `now` is what is composed (None or empty: nothing, it was committed or given
    /// up). Kept only while this window's control is confirmed (`live`). True when what is drawn changes.
    pub(super) fn composed(&mut self, now: Option<String>, live: bool) -> bool {
        let now = now.unwrap_or_default();
        self.open = !now.is_empty();
        let now = if live { now } else { String::new() };
        let changed = now != self.text;
        self.text = now;
        changed
    }

    /// Looked at with every tick. Control is not this window's (any more): what was being composed is dropped,
    /// and true says the IME is to drop it too (`cancel`, then `given_up`; asked again with every tick until it
    /// has), so it is not committed into the next control; the last press is of the control that ended.
    pub(super) fn settle(&mut self, live: bool) -> bool {
        if live {
            return false;
        }
        self.pressed = None;
        self.text.clear();
        self.open
    }

    /// The IME gave up what it was composing (`cancel`).
    pub(super) fn given_up(&mut self) {
        self.open = false;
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

/// The caret the agent desktop tells, where the picture shows it (`seen`: the part of the agent desktop it shows,
/// x, y, w, h); else the last press, where the picture shows that; else the status line. The one place that
/// chooses: the drawing and the status line both go by it.
pub(super) fn place(caret: Option<[i32; 4]>, pressed: Option<(i32, i32)>, seen: [f64; 4]) -> Place {
    let shows = |x: i32, y: i32| (seen[0]..=seen[0] + seen[2]).contains(&(x as f64)) && (seen[1]..=seen[1] + seen[3]).contains(&(y as f64));
    let caret = caret.filter(|c| c[0] <= c[2] && c[1] < c[3] && shows(c[0], c[1]) && shows(c[2], c[3]));
    match (caret, pressed.filter(|p| shows(p.0, p.1))) {
        (Some(c), _) => Place::Caret(c),
        (None, Some(p)) => Place::Beside(p),
        (None, None) => Place::Status,
    }
}

/// The system's composition window is not to be shown for this window: `WM_IME_SETCONTEXT`'s flags without it.
pub(super) fn no_box(lp: LPARAM) -> LPARAM {
    LPARAM(lp.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize))
}

/// Whether a `WM_IME_COMPOSITION` says it carries what is being composed.
#[cfg(debug_assertions)]
fn carries(lp: LPARAM) -> bool {
    lp.0 as u32 & GCS_COMPSTR.0 != 0
}

/// What the IME of this window is composing now, asked with every `WM_IME_COMPOSITION` (`lp`): what one does
/// not carry (one with the cursor's place only) still goes on.
pub(super) fn composing(hwnd: HWND, lp: LPARAM) -> String {
    // A composition can not be made with messages from outside: a debug build takes one from the environment,
    // for pictures of the window (docs/tools), when it is sent a WM_IME_COMPOSITION that says it carries one.
    #[cfg(debug_assertions)]
    if let Ok(t) = std::env::var("DOPPEL_TEST_COMPOSING") {
        return if carries(lp) { t } else { String::new() };
    }
    #[cfg(not(debug_assertions))]
    let _ = lp;
    with_context(hwnd, read).unwrap_or_default()
}

/// `f` with the input context of this window, if it has one.
fn with_context<T>(hwnd: HWND, f: impl FnOnce(HIMC) -> T) -> Option<T> {
    unsafe {
        let himc = ImmGetContext(hwnd);
        if himc.is_invalid() {
            return None;
        }
        let out = f(himc);
        let _ = ImmReleaseContext(hwnd, himc);
        Some(out)
    }
}

/// What the input context `himc` is composing.
fn read(himc: HIMC) -> String {
    unsafe {
        let bytes = ImmGetCompositionStringW(himc, GCS_COMPSTR, None, 0).max(0) as usize;
        let mut buf = vec![0u16; bytes / 2];
        let got = if buf.is_empty() { 0 } else { ImmGetCompositionStringW(himc, GCS_COMPSTR, Some(buf.as_mut_ptr().cast()), (buf.len() * 2) as u32) };
        String::from_utf16_lossy(&buf[..(got.max(0) as usize / 2).min(buf.len())])
    }
}

/// Tell the IME of this window to give up what it is composing. True when nothing is left composed (it gave it
/// up, or there was nothing any more); false: to be told again. Not while the state is in use: the IME answers
/// with composition messages at once.
pub(super) fn cancel(hwnd: HWND) -> bool {
    with_context(hwnd, |himc| unsafe { ImmNotifyIME(himc, NI_COMPOSITIONSTR, CPS_CANCEL, 0) }.as_bool() || read(himc).is_empty()).unwrap_or(true)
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

/// Where the box beside a press at `p` (window pixels) goes, `size` large: right of it, left of it where the
/// picture (`inside`) ends on the right, inside the picture where neither side has room; up and down, inside it.
fn beside_at(p: (i32, i32), (w, h): (i32, i32), k: f32, inside: RECT) -> RECT {
    let right = p.0 + px(k, 14.0);
    let left = if right + w > inside.right { p.0 - px(k, 14.0) - w } else { right };
    let left = left.min(inside.right - w).max(inside.left);
    let top = (p.1 - h / 2).min(inside.bottom - h).max(inside.top);
    RECT { left, top, right: left + w, bottom: top + h }
}

/// Draw `text` at `at` in `colour`: `spot` takes agent desktop pixels to window pixels, `ground` tells the
/// picture's colour at a point of the agent desktop, `inside` is the picture. At the caret: in its height, on the
/// colour beside it, underlined in `colour`. Beside a press: in a small box of that colour, in the picture. (On the
/// status line it is said, not drawn here.)
pub(super) fn draw(canvas: &Canvas, k: f32, (text, colour): (&str, Rgb), at: Place, inside: RECT, spot: &dyn Fn((f64, f64)) -> (f64, f64), ground: &dyn Fn((i32, i32)) -> Option<Rgb>) {
    let near = |v: f64| v.clamp(-100_000.0, 100_000.0) as i32;
    let under = look::line(k, 2.0);
    match at {
        Place::Caret(c) => {
            let (a, z) = (spot((c[0] as f64, c[1] as f64)), spot((c[2] as f64, c[3] as f64)));
            let font = Font::text(letter_size((z.1 - a.1) as f32, k), 400);
            let left = near(a.0);
            let r = RECT { left, top: near(a.1), right: left + canvas.width(text, font) + px(k, 2.0), bottom: near(z.1) };
            // The line's own ground, a little right of the caret near its top (where letters seldom reach).
            let back = ground((c[2].saturating_add(2), c[1].saturating_add(1))).unwrap_or(look::WHITE);
            canvas.fill(r, back, 1.0);
            canvas.text_grey(r, text, font, ink_on(back));
            canvas.fill(RECT { top: r.bottom - under.ceil() as i32, ..r }, colour, 1.0);
        }
        Place::Beside(p) => {
            let (x, y) = spot((p.0 as f64, p.1 as f64));
            let font = Font::text(15.0, 400);
            let r = beside_at((near(x), near(y)), (canvas.width(text, font) + px(k, 12.0), px(k, 28.0)), k, inside);
            let back = ground(p).unwrap_or(look::WHITE);
            canvas.fill_round(r, px(k, 5.0) as f32, back, 1.0);
            canvas.frame_round(r, px(k, 5.0) as f32, look::line(k, 1.0), colour, 1.0);
            let inside = RECT { left: r.left + px(k, 6.0), right: r.right - px(k, 6.0), top: r.top + px(k, 2.0), bottom: r.bottom - px(k, 4.0) };
            canvas.text_grey(inside, text, font, ink_on(back));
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
        // Asked again until the IME has given it up.
        assert!(ime.settle(false));
        ime.given_up();
        assert!(!ime.settle(false));
        // Composing goes on just after control ended, before the tick: not kept, and given up all the same.
        ime.composed(Some("나".into()), true);
        assert!(ime.composed(Some("나".into()), false) && ime.text.is_empty());
        assert!(ime.settle(false));
        ime.given_up();
        assert!(!ime.settle(false));
        // Committed, nothing composed any more: nothing to give up.
        ime.composed(Some("다".into()), true);
        ime.composed(Some(String::new()), true);
        assert!(!ime.settle(false));
    }

    #[test]
    fn the_composition_goes_to_the_caret_else_beside_the_press_else_the_status_line() {
        let caret = [178, 116, 179, 146];
        let all = [0.0, 0.0, 1920.0, 1080.0];
        assert_eq!(place(Some(caret), Some((5, 5)), all), Place::Caret(caret));
        assert_eq!(place(None, Some((5, 5)), all), Place::Beside((5, 5)));
        assert_eq!(place(None, None, all), Place::Status);
        // A caret off the agent desktop is none (whatever a guest tells).
        for off in [[i32::MAX, 10, i32::MAX, 30], [-5, 10, -4, 30], [10, 1070, 11, 1100], [10, 30, 11, 10]] {
            assert_eq!(place(Some(off), None, all), Place::Status, "{off:?}");
        }
        assert_eq!(place(Some([1919, 1050, 1920, 1080]), None, all), Place::Caret([1919, 1050, 1920, 1080]), "at its very edge");
        // Zoomed in on the left of the desktop: a caret (and a press) on its right is not on the picture.
        let left = [0.0, 0.0, 800.0, 450.0];
        assert_eq!(place(Some([1500, 300, 1501, 330]), Some((1400, 200)), left), Place::Status);
        assert_eq!(place(Some([1500, 300, 1501, 330]), Some((400, 200)), left), Place::Beside((400, 200)));
        assert_eq!(place(Some([600, 300, 601, 330]), None, left), Place::Caret([600, 300, 601, 330]));
    }

    #[test]
    fn the_box_beside_a_press_stays_in_the_picture() {
        let pic = RECT { left: 10, top: 50, right: 1010, bottom: 750 };
        assert_eq!(beside_at((300, 400), (60, 28), 1.0, pic), RECT { left: 314, top: 386, right: 374, bottom: 414 });
        // At the picture's right edge: left of the press.
        let r = beside_at((1000, 400), (60, 28), 1.0, pic);
        assert!(r.right <= pic.right && r.right <= 1000 && r.left >= pic.left, "{r:?}");
        // Room on neither side (a box as wide as most of the picture): inside it all the same.
        let narrow = RECT { left: 0, top: 0, right: 400, bottom: 300 };
        let r = beside_at((200, 150), (230, 28), 1.0, narrow);
        assert!(r.left >= 0 && r.right <= 400, "{r:?}");
        // At its top and bottom: inside.
        assert_eq!(beside_at((300, 52), (60, 28), 1.0, pic).top, pic.top);
        assert_eq!(beside_at((300, 749), (60, 28), 1.0, pic).bottom, pic.bottom);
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
