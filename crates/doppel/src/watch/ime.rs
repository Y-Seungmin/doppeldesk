//! What the person's IME is composing while they have control (docs/design/ime-caret.md, A′). The system's own
//! composition box is not shown (`WM_IME_SETCONTEXT`): the composition is drawn on the picture, where the agent
//! desktop's caret is (`Live::caret`), in the caret's height and underlined. It stays in this window: only what the
//! IME commits goes to the agent desktop, taken from the message it commits with (`Ime::composed`). Where the caret
//! is not told (a WPF box), it is drawn beside the last place the person pressed; where nothing was pressed either, on
//! the status line.

use super::*;
use windows::Win32::UI::Input::Ime::{
    CANDIDATEFORM, CFS_EXCLUDE, CFS_POINT, COMPOSITIONFORM, CPS_CANCEL, GCS_COMPSTR, GCS_RESULTSTR, IME_COMPOSITION_STRING, ISC_SHOWUICOMPOSITIONWINDOW, ImmGetCompositionStringW,
    ImmGetContext, ImmNotifyIME, ImmReleaseContext, ImmSetCandidateWindow, ImmSetCompositionWindow, NI_COMPOSITIONSTR,
};

/// What is being composed, and where the person last pressed on the picture.
#[derive(Default)]
pub(super) struct Ime {
    /// What the IME is composing now (never sent: what it commits is typed).
    pub(super) text: String,
    /// The last press on the picture while in control (agent desktop pixels).
    pub(super) pressed: Option<(i32, i32)>,
    /// Whether the IME has a composition going (kept or not): from its WM_IME_STARTCOMPOSITION to its
    /// WM_IME_ENDCOMPOSITION.
    open: bool,
    /// Counts the times this window took control (`took`): each control has a number of its own, never used again.
    control: u64,
    /// The control the composition going on, or the last one until a result after its end, began in; 0: it began
    /// outside one. None: none since control was last taken, or the last one's result after its end came.
    began: Option<u64>,
    /// Whether control was confirmed at the last tick (`settle`).
    held: bool,
    /// The control in which the IME was told to give up a composition of another (`settle`): once in each.
    asked: Option<u64>,
    /// Where the composition was drawn at the last paint (window pixels), and where the IME was last told it is
    /// (`to_tell`).
    pub(super) drawn: std::cell::Cell<Option<RECT>>,
    told: std::cell::Cell<Option<RECT>>,
}

impl Ime {
    /// Where the IME is to be told the composition is now (`windows_at`): when it was drawn somewhere else than
    /// it was told last.
    pub(super) fn to_tell(&self) -> Option<RECT> {
        let drawn = self.drawn.get();
        (drawn != self.told.replace(drawn)).then_some(drawn).flatten()
    }

    /// This window took control: a control of a new number. A composition that ended before is of no control
    /// from now on (one still going is still of the one it began in).
    pub(super) fn took(&mut self) {
        self.control += 1;
        if !self.open {
            self.began = None;
        }
    }

    /// The IME begins a composition (`WM_IME_STARTCOMPOSITION`): in this control if there is one (`on`), else
    /// outside any.
    pub(super) fn started(&mut self, on: bool) {
        (self.began, self.open) = (Some(if on { self.control } else { 0 }), true);
    }

    /// A `WM_IME_COMPOSITION`: `result` is what the IME committed with it, if it did; `now` what it composes after
    /// it (None: that could not be read, what is drawn stays). The one place that decides what goes on to the
    /// agent desktop: what was committed, at once (the key that made the IME commit comes after this message),
    /// only in control (`on`), and not when its composition began outside this control (in one before it, or
    /// outside any: the IME may not have given it up when that ended), also when it comes after that composition's
    /// end (Microsoft's Korean IME ends one, then commits it): the first result after an end is that composition's,
    /// one after it is alone. One alone (some IMEs commit without composing) is of this control. Control characters
    /// are not typed text (keys bring
    /// them). What is composed is kept only while this window's control is confirmed (`live`). What goes on, and
    /// whether what is drawn changes.
    pub(super) fn composed(&mut self, result: Option<String>, now: Option<String>, on: bool, live: bool) -> (Option<String>, bool) {
        let ours = on && self.began.is_none_or(|b| b == self.control);
        if result.is_some() && !self.open {
            self.began = None;
        }
        let sent = result.map(|r| r.chars().filter(|c| !c.is_control()).collect::<String>()).filter(|r| ours && !r.is_empty());
        let Some(now) = now else { return (sent, false) };
        let now = if live { now } else { String::new() };
        let changed = now != self.text;
        self.text = now;
        (sent, changed)
    }

    /// The composition ended (`WM_IME_ENDCOMPOSITION`): committed, or given up. Whose it was is kept, for the
    /// result the IME may commit after its end (`composed`). True when what is drawn changes.
    pub(super) fn ended(&mut self) -> bool {
        self.open = false;
        !std::mem::take(&mut self.text).is_empty()
    }

    /// Looked at with every tick. Control is not this window's (any more): what was being composed is not drawn,
    /// and the last press is of the control that ended. True once, as control ends with a composition going: the
    /// IME is to give it up (`cancel`). Control is (confirmed): a composition of another (begun while watching, or
    /// one the IME did not give up) is given up too, once, while it goes on (else what the person types into it
    /// now would be dropped as its); once it ended it is forgotten, its result too having come by then (an IME
    /// commits with the end, within one key: no tick comes between), so what comes alone next is this control's.
    pub(super) fn settle(&mut self, live: bool) -> bool {
        let ended = std::mem::replace(&mut self.held, live) && !live;
        if live {
            if self.began.is_some_and(|b| b != self.control) {
                if !self.open {
                    self.began = None;
                } else if self.asked != Some(self.control) {
                    self.asked = Some(self.control);
                    return true;
                }
            }
            return false;
        }
        self.pressed = None;
        self.text.clear();
        ended && self.open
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

/// Whether a `WM_IME_COMPOSITION` (`lp`) says it carries `what`.
fn carries(lp: LPARAM, what: IME_COMPOSITION_STRING) -> bool {
    lp.0 as u32 & what.0 != 0
}

/// What the IME of this window is composing now, asked with every `WM_IME_COMPOSITION` (`lp`): what one does
/// not carry (one with the cursor's place only) still goes on. None when it could not be read.
pub(super) fn composing(hwnd: HWND, lp: LPARAM) -> Option<String> {
    // A composition can not be made with messages from outside: a debug build takes one from the environment,
    // for pictures of the window (docs/tools), when it is sent a WM_IME_COMPOSITION that says it carries one.
    #[cfg(debug_assertions)]
    if let Ok(t) = std::env::var("DOPPEL_TEST_COMPOSING") {
        return Some(if carries(lp, GCS_COMPSTR) { t } else { String::new() });
    }
    #[cfg(not(debug_assertions))]
    let _ = lp;
    read(hwnd, GCS_COMPSTR)
}

/// What the IME committed with a `WM_IME_COMPOSITION` (`lp`), when it says it did: empty where it could not be
/// read (a result came all the same: `Ime::composed` judges whose).
pub(super) fn committed(hwnd: HWND, lp: LPARAM) -> Option<String> {
    if !carries(lp, GCS_RESULTSTR) {
        return None;
    }
    // As `composing`: a debug build takes what is committed from the environment, for scripts/watch_control.py,
    // the next of its pieces (split at '|') with every such message.
    #[cfg(debug_assertions)]
    if let Ok(t) = std::env::var("DOPPEL_TEST_COMMITTED") {
        thread_local! { static NEXT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
        let n = NEXT.with(|n| n.replace(n.get() + 1));
        return Some(t.split('|').nth(n).unwrap_or_default().to_string());
    }
    Some(read(hwnd, GCS_RESULTSTR).unwrap_or_default())
}

/// One of the strings of this window's IME context (`what`): None when it could not be read (no context, an
/// error of the IME's).
fn read(hwnd: HWND, what: IME_COMPOSITION_STRING) -> Option<String> {
    unsafe {
        let himc = ImmGetContext(hwnd);
        if himc.is_invalid() {
            return None;
        }
        let bytes = ImmGetCompositionStringW(himc, what, None, 0);
        let mut buf = vec![0u16; bytes.max(0) as usize / 2];
        let got = if buf.is_empty() { bytes } else { ImmGetCompositionStringW(himc, what, Some(buf.as_mut_ptr().cast()), (buf.len() * 2) as u32) };
        let _ = ImmReleaseContext(hwnd, himc);
        (got >= 0).then(|| text_of(&buf[..(got as usize / 2).min(buf.len())]))
    }
}

/// The text of the UTF-16 units an IME gave: a pair is one character (a half without its other is U+FFFD).
fn text_of(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

/// Tell the IME of this window where the composition is drawn (`r`, window pixels), so that what it shows of its own
/// (the candidate list of a Hanja key) opens under it, not over it nor at the window's corner. Not while the state
/// is in use: the IME is told with a message.
pub(super) fn windows_at(hwnd: HWND, r: RECT) {
    unsafe {
        let himc = ImmGetContext(hwnd);
        if himc.is_invalid() {
            return;
        }
        let at = POINT { x: r.left, y: r.bottom };
        let _ = ImmSetCompositionWindow(himc, &COMPOSITIONFORM { dwStyle: CFS_POINT, ptCurrentPos: POINT { x: r.left, y: r.top }, rcArea: RECT::default() });
        let _ = ImmSetCandidateWindow(himc, &CANDIDATEFORM { dwIndex: 0, dwStyle: CFS_EXCLUDE, ptCurrentPos: at, rcArea: r });
        let _ = ImmReleaseContext(hwnd, himc);
    }
}

/// Tell the IME of this window to give up what it is composing (once: whether it does or not, what it commits
/// of it does not go on, `Ime::composed`). Not while the state is in use: the IME answers with composition
/// messages at once.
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

/// How high a line of Malgun Gothic (`Font::typed`) is, in ems: (its ascent 2229 + descent 495) / 2048 units,
/// as Windows and browsers set a line of it, and as high as their caret.
const LINE: f32 = 2724.0 / 2048.0;

/// The pixel of the agent desktop at or before `c` (across or down) nearest the edge of a pixel of its picture
/// made `by` as small, those counted from `from` (the part's corner), as the guest makes it.
fn grid_start(c: i32, from: i32, by: f64) -> i32 {
    let by = by.clamp(0.01, 1.0);
    let edge = ((c as f64 - from as f64) * by).floor() / by + from as f64;
    (edge.round() as i32).min(c)
}

/// Where the ground of the caret `c`'s line is read (agent desktop pixels), in a picture made `by` (across, down)
/// as small as the desktop: two of its pixels right of the caret, one below the caret's top.
fn ground_beside(c: [i32; 4], by: (f64, f64)) -> (i32, i32) {
    let step = |by: f64| (1.0 / by.clamp(0.01, 1.0)).ceil() as i32;
    (c[2].saturating_add(2 * step(by.0)), c[1].saturating_add(step(by.1)))
}

/// The ink of letters whose pixels show `p` on `back` in a picture made smaller than the desktop (their strokes
/// thinner than its pixels there, mixed with the ground): as far from the ground as it goes, the same way.
fn full(p: Rgb, back: Rgb) -> Rgb {
    let (p, b) = ([p.0, p.1, p.2].map(f32::from), [back.0, back.1, back.2].map(f32::from));
    let room = |i: usize| match p[i] - b[i] {
        d if d > 0.5 => (255.0 - b[i]) / d,
        d if d < -0.5 => b[i] / -d,
        _ => f32::INFINITY,
    };
    let t = (0..3).map(room).fold(f32::INFINITY, f32::min);
    let t = if t.is_finite() { t.max(1.0) } else { 1.0 };
    let v = |i: usize| (b[i] + (p[i] - b[i]) * t).round().clamp(0.0, 255.0) as u8;
    (v(0), v(1), v(2))
}

/// The colour of the letters already on the caret's line `c` (agent desktop pixels), left of it, `ground` telling
/// the picture's colour at a point and `back` the line's ground: of the pixels there, the one farthest from the
/// ground, if it is far enough to be a letter's (JPEG's own noise is not). None where nothing is written there or
/// the picture does not have it: the ink then goes by the ground alone (`ink_on`).
pub(super) fn ink_beside(ground: &dyn Fn((i32, i32)) -> Option<Rgb>, c: [i32; 4], back: Rgb) -> Option<Rgb> {
    let far = |(r, g, b): Rgb| (r as i32 - back.0 as i32).abs() + (g as i32 - back.1 as i32).abs() + (b as i32 - back.2 as i32).abs();
    let wide = (c[3] as i64 - c[1] as i64).clamp(1, 200) as i32 * 2;
    let (x0, x1) = (c[0].saturating_sub(wide), c[0].saturating_sub(1));
    (c[1]..c[3].min(c[1].saturating_add(200)))
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .filter_map(ground)
        .max_by_key(|p| far(*p))
        .filter(|p| far(*p) >= 150)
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

/// Draw `text` at `at` in `colour`: `spot` takes agent desktop pixels to window pixels, `frame` is the picture
/// (`f`) and the part of the agent desktop it is of, `inside` where the picture is. At the caret: as the app there
/// would show it, on the colour beside it (`Canvas::text_as_pictured`), underlined in `colour`. Beside a press: in
/// a small box of that colour, in the picture. (On the status line it is said, not drawn here.) Where it was
/// drawn, if it was.
pub(super) fn draw(canvas: &Canvas, wic: &IWICImagingFactory, (text, colour): (&str, Rgb), at: Place, inside: RECT, spot: &dyn Fn((f64, f64)) -> (f64, f64), (f, part): (&Frame, [i32; 4])) -> Option<RECT> {
    let k = canvas.scale;
    let near = |v: f64| v.clamp(-100_000.0, 100_000.0) as i32;
    let under = look::line(k, 2.0);
    let ground = |p: (i32, i32)| ground_at(f, part, p);
    match at {
        Place::Caret(c) => {
            // Letters of the size of the app's line, which is as high as its caret (agent desktop pixels).
            let high = c[3].saturating_sub(c[1]).clamp(1, 512);
            let font = Font::typed(high as f32 / LINE);
            let wide = canvas.width_on_desktop(text, font).saturating_add(1);
            let (a, z) = (spot((c[0] as f64, c[1] as f64)), spot((c[0] as f64 + wide as f64, c[3] as f64)));
            let by = (f.w as f64 / part[2].max(1) as f64, f.h as f64 / part[3].max(1) as f64);
            // Drawn from a pixel of the picture on (the guest's, counted from the part's corner): the letters'
            // strokes then fall on its pixels as the app's do, not split between two of them.
            let (x0, y0) = (grid_start(c[0], part[0], by.0), grid_start(c[1], part[1], by.1));
            let (dx, dy) = (c[0].saturating_sub(x0).clamp(0, 64) as u32, c[1].saturating_sub(y0).clamp(0, 64) as u32);
            let (from, to) = (spot((c[0].saturating_sub(dx as i32) as f64, c[1].saturating_sub(dy as i32) as f64)), spot((c[0] as f64 + wide as f64, c[3] as f64)));
            // The line's own ground, right of the caret near its top (where letters seldom reach): two pixels of the
            // picture away from it, not one the caret is mixed into where the picture is smaller than the desktop.
            let back = ground(ground_beside(c, by)).unwrap_or(look::WHITE);
            // In the colour of the letters before it on the line, as it will be once committed; in a picture made
            // smaller than the desktop that is lighter than their ink, which then is as strong as it goes.
            let ink = ink_beside(&ground, c, back).map(|p| if by.0 < 1.0 { full(p, back) } else { p }).unwrap_or(ink_on(back));
            let size = (dx + wide, dy + high as u32);
            canvas.text_as_pictured(wic, [from.0 as f32, from.1 as f32, to.0 as f32, to.1 as f32], (size, (dx as f32, dy as f32)), by, (text, font), (ink, back));
            let r = RECT { left: near(a.0), top: near(a.1), right: near(z.0), bottom: near(z.1) };
            canvas.fill(RECT { top: r.bottom - under.ceil() as i32, ..r }, colour, 1.0);
            Some(r)
        }
        Place::Beside(p) => {
            let (x, y) = spot((p.0 as f64, p.1 as f64));
            let font = Font::typed(15.0);
            let r = beside_at((near(x), near(y)), (canvas.width(text, font) + px(k, 12.0), px(k, 28.0)), k, inside);
            let back = ground(p).unwrap_or(look::WHITE);
            canvas.fill_round(r, px(k, 5.0) as f32, back, 1.0);
            canvas.frame_round(r, px(k, 5.0) as f32, look::line(k, 1.0), colour, 1.0);
            let inside = RECT { left: r.left + px(k, 6.0), right: r.right - px(k, 6.0), top: r.top + px(k, 2.0), bottom: r.bottom - px(k, 4.0) };
            canvas.text_grey(inside, text, font, ink_on(back));
            canvas.fill(RECT { top: inside.bottom - under.ceil() as i32, bottom: inside.bottom, ..inside }, colour, 1.0);
            Some(r)
        }
        Place::Status => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_composed_is_kept_while_in_control_and_dropped_when_it_ends() {
        let mut ime = Ime::default();
        let now = |ime: &mut Ime, s: &str, live: bool| ime.composed(None, Some(s.into()), true, live).1;
        ime.took();
        // Begun, changed, committed (or given up: the same message without what is composed).
        ime.started(true);
        assert!(now(&mut ime, "ㅅ", true) && ime.text == "ㅅ");
        assert!(now(&mut ime, "세", true) && ime.text == "세");
        assert!(!now(&mut ime, "세", true), "the same: nothing to draw anew");
        assert!(!ime.composed(None, None, true, true).1 && ime.text == "세", "not read: what is drawn stays");
        assert!(now(&mut ime, "", true) && ime.text.is_empty());
        assert!(!ime.ended());
        // Not this window's control (asked for, not confirmed yet): nothing is drawn.
        ime.started(true);
        assert!(!now(&mut ime, "가", false) && ime.text.is_empty());
        ime.ended();
        // Control ends while composing: dropped, and the IME is told to give it up, once.
        assert!(!ime.settle(true));
        ime.started(true);
        now(&mut ime, "가", true);
        ime.pressed = Some((1, 2));
        assert!(!ime.settle(true) && ime.text == "가");
        assert!(ime.settle(false) && ime.text.is_empty() && ime.pressed.is_none());
        assert!(!ime.settle(false), "once");
        // Ended meanwhile: nothing to give up.
        ime.ended();
        assert!(!ime.settle(true));
        assert!(!ime.settle(false));
        // The composition drawn ends: drawn anew without it.
        ime.settle(true);
        ime.started(true);
        now(&mut ime, "가", true);
        assert!(ime.ended() && ime.text.is_empty());
    }

    #[test]
    fn the_composition_takes_the_colour_of_the_letters_before_it_on_the_line() {
        let caret = [100, 10, 101, 30];
        let white = (255, 255, 255);
        // Blue letters (anti-aliased: lighter at their edges) left of the caret on a white line.
        let written = |p: (i32, i32)| Some(match p {
            (80, 20) => (0x20, 0x40, 0xc0),
            (81, 20) => (0x90, 0xa0, 0xe0),
            _ => white,
        });
        assert_eq!(ink_beside(&written, caret, white), Some((0x20, 0x40, 0xc0)));
        // Nothing written before it (JPEG noise only): none, the ink goes by the ground.
        let noise = |p: (i32, i32)| Some(if p.0 % 7 == 0 { (240, 238, 236) } else { white });
        assert_eq!(ink_beside(&noise, caret, white), None);
        // No picture there, or nothing left of the caret: none.
        assert_eq!(ink_beside(&|_| None, caret, white), None);
        assert_eq!(ink_beside(&written, [0, 10, 1, 30], white), None);
        // Light letters on a dark line.
        let dark = (0x1e, 0x1e, 0x1e);
        let light = |p: (i32, i32)| Some(if p == (90, 15) { (0xd4, 0xd4, 0xd4) } else { dark });
        assert_eq!(ink_beside(&light, caret, dark), Some((0xd4, 0xd4, 0xd4)));
        // A caret far off the desktop's numbers: no overflow.
        assert_eq!(ink_beside(&|_| None, [i32::MIN, i32::MAX - 1, i32::MIN, i32::MAX], white), None);
    }

    #[test]
    fn the_ime_is_told_where_the_composition_is_drawn_when_that_changes() {
        let ime = Ime::default();
        let r = RECT { left: 10, top: 20, right: 40, bottom: 50 };
        assert_eq!(ime.to_tell(), None, "nothing drawn");
        ime.drawn.set(Some(r));
        assert_eq!(ime.to_tell(), Some(r));
        assert_eq!(ime.to_tell(), None, "told already");
        ime.drawn.set(Some(RECT { left: 30, ..r }));
        assert_eq!(ime.to_tell(), Some(RECT { left: 30, ..r }));
        ime.drawn.set(None);
        assert_eq!(ime.to_tell(), None, "no longer drawn: nothing to tell");
        ime.drawn.set(Some(r));
        assert_eq!(ime.to_tell(), Some(r), "drawn again where it was before: told again");
    }

    /// A message this window gets, in the order Windows gives them (an IME's are sent while the key or the press
    /// that made it compose or commit is taken from the queue, before that is handled).
    #[derive(Clone, Copy)]
    enum Got {
        Start,
        /// A WM_IME_COMPOSITION: what it committed, what is composed after it (None: could not be read).
        Comp(Option<&'static str>, Option<&'static str>),
        End,
        /// A key or a press, as `ctl::input` passes it on in control.
        Key(&'static str),
        /// Control taken (ctrl+], the header's button) and confirmed at the next tick, and handed back (the timer
        /// then sees it, `settle`).
        Take,
        Leave,
        /// The timer, between messages of different keys (never between an IME's end and its result).
        Tick,
    }

    /// What a run of messages sends to the agent desktop, in order: what the IME commits as its text, a key as
    /// `<its name>`; and how many times the IME was told to give up a composition.
    fn run(ime: &mut Ime, on: &mut bool, msgs: &[Got]) -> (Vec<String>, usize) {
        let (mut sent, mut cancel) = (vec![], 0);
        for m in msgs {
            match *m {
                Got::Start => ime.started(*on),
                Got::Comp(result, now) => sent.extend(ime.composed(result.map(String::from), now.map(String::from), *on, *on).0),
                Got::End => _ = ime.ended(),
                Got::Key(k) => sent.extend(on.then(|| format!("<{k}>"))),
                Got::Take => {
                    (*on, _) = (true, ime.took());
                    cancel += ime.settle(true) as usize;
                }
                Got::Leave => (*on, cancel) = (false, cancel + ime.settle(false) as usize),
                Got::Tick => cancel += ime.settle(*on) as usize,
            }
        }
        (sent, cancel)
    }

    fn sent(msgs: &[Got]) -> Vec<String> {
        run(&mut Ime::default(), &mut false, msgs).0
    }

    #[test]
    fn what_the_ime_commits_goes_on_before_the_key_that_committed_it() {
        use Got::*;
        // A key that ends a composition: the IME commits with it, its message comes first, the key behind it.
        for key in ["enter", "space", "tab", "left", "up", "1", "a", "click"] {
            let msgs = [Take, Start, Comp(None, Some("ㄱ")), Comp(None, Some("가")), Comp(Some("가"), Some("")), End, Key(key)];
            assert_eq!(sent(&msgs), ["가".to_string(), format!("<{key}>")], "{key}");
        }
        // 안녕 + Enter + 하세요: a syllable committed as the next one begins, in one message.
        let msgs = [
            Take, Start, Comp(None, Some("ㅇ")), Comp(None, Some("아")), Comp(None, Some("안")), Comp(Some("안"), Some("ㄴ")), Comp(None, Some("녀")), Comp(None, Some("녕")),
            Comp(Some("녕"), Some("")), End, Key("enter"), Start, Comp(None, Some("하")), Comp(Some("하"), Some("ㅅ")), Comp(None, Some("세")), Comp(Some("세"), Some("ㅇ")),
            Comp(None, Some("요")), Comp(Some("요"), Some("")), End,
        ];
        assert_eq!(sent(&msgs), ["안", "녕", "<enter>", "하", "세", "요"]);
        // Backspace while composing is the IME's (it takes back what it composed): nothing goes on; after the
        // composition it is a key.
        let msgs = [Take, Start, Comp(None, Some("가")), Comp(None, Some("ㄱ")), Comp(None, Some("")), End, Key("backspace")];
        assert_eq!(sent(&msgs), ["<backspace>"]);
        // ctrl+] while composing: the IME commits before the key that hands control back.
        let msgs = [Take, Start, Comp(None, Some("가")), Comp(Some("가"), Some("")), End, Leave, Key("a")];
        assert_eq!(sent(&msgs), ["가"]);
    }

    #[test]
    fn what_the_ime_commits_goes_on_only_for_a_composition_begun_in_this_control() {
        use Got::*;
        let (mut ime, mut on) = (Ime::default(), false);
        // Handed back with it going on: the IME is told to give it up. It did not, control is taken again at
        // once: what it commits now is of the control before, and does not go on, however soon control came back,
        // and whatever was read meanwhile (not read: as it was).
        assert_eq!(run(&mut ime, &mut on, &[Take, Start, Comp(None, Some("가")), Leave]), (vec![], 1));
        assert_eq!(run(&mut ime, &mut on, &[Take, Comp(None, None), Comp(Some("가"), None), Comp(Some("각"), Some("")), End]).0, Vec::<String>::new());
        // The next composition is this control's.
        assert_eq!(run(&mut ime, &mut on, &[Start, Comp(Some("한"), Some("")), End]).0, ["한"]);
        // Begun outside any control (typed before control was taken, the press that took it committed it): not.
        let msgs = [Start, Comp(None, Some("ㅎ")), Take, Comp(Some("하"), Some("")), End];
        assert_eq!(sent(&msgs), Vec::<String>::new());
        // A result that comes alone, with no composition (some IMEs, the emoji panel), is this control's, also
        // after a composition of the control before ended.
        assert_eq!(sent(&[Take, Start, Comp(Some("한"), Some("")), End, Leave, Take, Comp(Some("글"), None), Key("enter")]), ["한", "글", "<enter>"]);
        // Committed after its end (Microsoft's Korean IME): judged by the composition it came from, of this control
        // (b) or of none; a result after that one is alone, and of this control (a).
        assert_eq!(sent(&[Take, Start, Comp(None, Some("가")), End, Comp(Some("가"), Some("")), Key("enter")]), ["가", "<enter>"]);
        assert_eq!(sent(&[Start, Comp(None, Some("겨")), Take, End, Comp(Some("겨 "), None), Start, Comp(Some("나"), Some("")), End]), ["나"]);
        assert_eq!(sent(&[Start, Comp(None, Some("겨")), Take, End, Comp(Some("겨"), Some("")), Comp(Some("😀"), None)]), ["😀"]);
        // (e) A syllable committed while watching, the composition going on into control, its last one after its end.
        let msgs = [Start, Comp(None, Some("아")), Comp(Some("안"), Some("ㄴ")), Take, Comp(None, Some("녀")), End, Comp(Some("녕"), Some("")), Comp(Some("다"), None)];
        assert_eq!(sent(&msgs), ["다"]);
        // Committed, then ended (most IMEs), then one alone: this control's.
        assert_eq!(sent(&[Take, Start, Comp(Some("가"), Some("")), End, Comp(Some("나"), None)]), ["가", "나"]);
        // A result after its end that could not be read (empty) is that composition's all the same: the next is alone.
        assert_eq!(sent(&[Start, Comp(None, Some("겨")), Take, End, Comp(Some(""), None), Comp(Some("😀"), None)]), ["😀"]);
        // Begun and ended while watching (its result went by then), control taken: what comes alone now is this
        // control's.
        assert_eq!(sent(&[Start, Comp(None, Some("가")), Comp(Some("가"), Some("")), End, Take, Comp(Some("나"), None)]), ["나"]);
        assert_eq!(sent(&[Start, Comp(None, Some("가")), End, Comp(Some("가"), Some("")), Take, Comp(Some("나"), None)]), ["나"]);
        // (d) Begun while watching and going on when control is taken: the IME is told to give it up, once (also
        // at the ticks after); its end (with no result) is forgotten at the next tick, so what comes alone after is
        // this control's.
        let (mut ime, mut on) = (Ime::default(), false);
        assert_eq!(run(&mut ime, &mut on, &[Start, Comp(None, Some("ㄱ")), Take, Tick, Tick]), (vec![], 1));
        assert_eq!(run(&mut ime, &mut on, &[End, Tick, Comp(Some("😀"), None), Comp(Some("😀"), None)]), (vec!["😀".into(), "😀".into()], 0));
        // The IME did not give it up (the call failed): what it commits of it is still dropped, and what the person
        // types into it, until it ends; after that, their own.
        let msgs = [Start, Comp(None, Some("ㄱ")), Take, Tick, Comp(Some("가"), Some("ㄴ")), Comp(Some("나"), Some("")), End, Tick, Start, Comp(Some("다"), Some("")), End];
        assert_eq!(run(&mut Ime::default(), &mut false, &msgs), (vec!["다".into()], 1));
        // Not in control: nothing goes on, a composition's or one alone.
        assert_eq!(sent(&[Start, Comp(Some("가"), Some("")), End, Comp(Some("나"), None)]), Vec::<String>::new());
        // Each control has a number of its own.
        let before = ime.control;
        ime.took();
        assert_ne!(ime.control, before);
    }

    #[test]
    fn what_the_ime_commits_at_once_goes_on_whole_and_in_order() {
        use Got::*;
        // A sentence of Japanese or Chinese committed at once, an emoji's two halves among it: all of it, as it is.
        assert_eq!(sent(&[Take, Start, Comp(Some("日本語です😀か"), Some("")), End]), ["日本語です😀か"]);
        let units: Vec<u16> = "日本😀語".encode_utf16().collect();
        assert_eq!((units.len(), text_of(&units).as_str()), (5, "日本😀語"));
        assert_eq!(text_of(&units[..3]), "日本\u{FFFD}", "a half without its other");
        // Control characters are not typed text; nothing but those is nothing.
        assert_eq!(sent(&[Take, Comp(Some("가\r나\t"), None), Comp(Some("\r"), None), Comp(Some(""), None)]), ["가나"]);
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
    fn the_system_box_is_turned_off_and_a_message_carries_what_it_says() {
        let all = LPARAM(0xC000_000F_u32 as isize);
        assert_eq!(no_box(all).0 as u32, 0x4000_000F);
        assert!(carries(LPARAM(0x1B9), GCS_COMPSTR) && !carries(LPARAM(0x800), GCS_COMPSTR), "GCS_COMPSTR is 8; a result alone is 0x800");
        assert!(carries(LPARAM(0x800), GCS_RESULTSTR) && carries(LPARAM(0x1E00), GCS_RESULTSTR) && !carries(LPARAM(0x1B9), GCS_RESULTSTR));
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
        // A box of Malgun Gothic 16 pt (21.3 pixels a em) has a caret 28 to 29 high: a line of it.
        assert!((28.4 / LINE - 21.35).abs() < 0.01);
        // The line's ground: two of the picture's pixels right of the caret (at a third of the desktop's size, a
        // pixel of it is three of the desktop's), one below its top.
        assert_eq!(ground_beside([100, 10, 101, 38], (1.0, 1.0)), (103, 11));
        assert_eq!(ground_beside([100, 10, 101, 38], (0.345, 0.345)), (107, 13));
        assert_eq!(ground_beside([100, 10, 101, 38], (2.0, 0.0)), (103, 110), "never more than the desktop's own, never less than one");
        // Drawn from the edge of one of the picture's pixels: at a third of the desktop's size those begin every
        // 2.88 desktop pixels from the part's corner (172 is in the one from 170.03), at its size on every one.
        assert_eq!(grid_start(172, 0, 0.347), 170);
        assert_eq!(grid_start(1172, 1000, 0.347), 1170);
        assert_eq!(grid_start(172, 0, 1.0), 172);
        assert_eq!(grid_start(172, 0, 0.5), 172);
        assert_eq!(grid_start(173, 0, 0.5), 172);
        assert_eq!(grid_start(-5, 0, 0.5), -6, "left of the part: still at or before it");
        // Letters in a picture made smaller: as strong as they go, the same way from the ground.
        let white = (255, 255, 255);
        assert_eq!(full((90, 90, 90), white), (0, 0, 0));
        assert_eq!(full((120, 140, 220), white), (0, 38, 189));
        assert_eq!(full((0xd4, 0xd4, 0xd4), (0x1e, 0x1e, 0x1e)), white);
        assert_eq!(full((0, 0, 0), white), (0, 0, 0), "as strong already");
        assert_eq!(full(white, white), white, "no way to go: as it is");
    }
}
