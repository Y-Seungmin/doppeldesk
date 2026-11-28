//! The camera of `doppel watch`: which part of the agent desktop the picture shows. It goes in on the window
//! the agent works in, follows what it does there, and goes back to the whole desktop when nothing happens;
//! the person can zoom with the wheel instead. Only arithmetic on rectangles and times: nothing here draws,
//! reads a file or asks Windows anything.

use doppel_proto::{WinKind, WinRect};
use std::time::{Duration, Instant};

/// A part of the agent desktop: left, top, width, height, in its pixels.
pub type Part = [f64; 4];

/// How much larger than the whole desktop anything is shown.
pub const ZOOM_MAX: f64 = 2.4;
/// From this zoom on the picture counts as zoomed in: the map of the desktop and the zoom are shown.
pub const ZOOMED: f64 = 1.05;
/// Room left round what the camera goes in on, in units of a 96 DPI window at zoom 1.
const PAD: f64 = 28.0;
/// The place written at is shown this large (the same units): the beginning of the box that is written in
/// (its top left, where what is written appears), or round the point when no box is known.
const WRITING: (f64, f64) = (330.0, 80.0);
/// The camera stays while the action is no farther than this share of the view from its middle.
const DEAD: f64 = 0.35;
/// After this long without an action the camera goes back to the whole desktop.
const IDLE: Duration = Duration::from_secs(4);
/// One notch of the wheel.
const NOTCH: f64 = 1.2;
const FOCUS: Duration = Duration::from_millis(650);
const PAN: Duration = Duration::from_millis(600);
const OUT: Duration = Duration::from_millis(420);
const IN: Duration = Duration::from_millis(700);
const OVERVIEW: Duration = Duration::from_millis(1100);
const ALL: Duration = Duration::from_millis(500);
const WHEEL: Duration = Duration::from_millis(140);
/// A move that follows another begins this long after that one ended.
const BETWEEN: Duration = Duration::from_millis(20);

/// The CSS timing function cubic-bezier(x1, y1, x2, y2) at `x`: how far a move is when the share `x` of its
/// time has passed.
pub fn bezier(x1: f64, y1: f64, x2: f64, y2: f64, x: f64) -> f64 {
    // The ends are the ends exactly: a move that is over is where it goes to.
    if x.is_nan() || x >= 1.0 {
        return 1.0;
    }
    if x <= 0.0 {
        return 0.0;
    }
    let at = |a: f64, b: f64, t: f64| {
        let u = 1.0 - t;
        3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
    };
    // x(t) only goes up (x1 and x2 lie in 0..=1): halve to the t that gives x.
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..40 {
        let mid = (low + high) / 2.0;
        if at(x1, x2, mid) < x { low = mid } else { high = mid }
    }
    at(y1, y2, (low + high) / 2.0)
}

/// The mockup's curve for what moves on screen: slow, fast, slow.
pub fn in_out(x: f64) -> f64 {
    bezier(0.77, 0.0, 0.175, 1.0, x)
}

/// The window of the agent desktop that is in front (they are told front first): menus and tips are of a
/// window, not one themselves.
pub fn front(windows: &[WinRect]) -> Option<&WinRect> {
    windows.iter().find(|w| w.kind == WinKind::Normal)
}

/// The window at a point of the agent desktop: the one in front of those that hold it.
pub fn window_at(windows: &[WinRect], (x, y): (i32, i32)) -> Option<&WinRect> {
    windows.iter().find(|w| w.kind == WinKind::Normal && x >= w.rect[0] && x < w.rect[2] && y >= w.rect[1] && y < w.rect[3])
}

/// A window's frame (left, top, right, bottom) as a part.
pub fn part_of(rect: [i32; 4]) -> Part {
    let (left, top) = (rect[0] as f64, rect[1] as f64);
    [left, top, (rect[2] as f64 - left).max(0.0), (rect[3] as f64 - top).max(0.0)]
}

/// A unit that can be measured with: more than nothing, and a number.
fn measured(unit: f64) -> bool {
    unit.is_finite() && unit > 0.0
}

/// Whether the camera follows the agent, shows all of the desktop, or is where the person's wheel put it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Follow,
    All,
    Hand,
}

/// Something the agent did, as far as the camera cares.
#[derive(Clone, Copy, Debug, Default)]
pub struct Act {
    /// Text was written (typed, or a value set).
    pub writing: bool,
    /// Where: the point of the action, or for typing the place pointed at last.
    pub at: Option<(f64, f64)>,
    /// The box that is written in, when the guest told of it.
    pub rect: Option<Part>,
    /// The window at that point: its id and frame.
    pub window: Option<(u64, Part)>,
}

pub struct Camera {
    pub mode: Mode,
    /// Stays where it is: the person is in control, or the session is not heard from.
    frozen: bool,
    /// The size of the agent desktop; nothing (0, 0) until a session shows.
    desk: (f64, f64),
    /// The move: from a part to a part, since when, for how long.
    from: Part,
    to: Part,
    began: Instant,
    takes: Duration,
    /// The move to make after this one (out to the whole desktop first, then in elsewhere).
    next: Option<(Part, Duration)>,
    /// When to go back to the whole desktop, if nothing is done until then.
    idle: Option<Instant>,
    /// When the agent acted last under this camera.
    acted: Option<Instant>,
    /// The window it went in on (`WinRect::id`; 0: none).
    window: u64,
    /// Nothing on this PC moves (Windows shows no animations): it is where it goes at once.
    pub still: bool,
}

impl Camera {
    pub fn new(now: Instant) -> Self {
        Camera { mode: Mode::Follow, frozen: false, desk: (0.0, 0.0), from: [0.0; 4], to: [0.0; 4], began: now, takes: Duration::ZERO, next: None, idle: None, acted: None, window: 0, still: false }
    }

    fn whole(&self) -> Part {
        [0.0, 0.0, self.desk.0, self.desk.1]
    }

    /// The agent desktop has this size. Another size than before (another session, another screen): the
    /// camera shows all of it and has gone in on nothing.
    pub fn set_desk(&mut self, width: u32, height: u32, now: Instant) {
        let desk = (width as f64, height as f64);
        if desk != self.desk {
            self.desk = desk;
            self.clear(now);
        }
    }

    /// Back to all of the desktop at once, with nothing planned: for another session. What held it (the
    /// session before was not heard from) was of that session.
    pub fn clear(&mut self, now: Instant) {
        (self.from, self.to, self.began, self.takes) = (self.whole(), self.whole(), now, Duration::ZERO);
        (self.next, self.idle, self.acted, self.window) = (None, None, None, 0);
        self.frozen = false;
    }

    fn on(&self) -> bool {
        self.desk.0 >= 1.0 && self.desk.1 >= 1.0
    }

    /// Whether it moves by itself now.
    fn follows(&self) -> bool {
        self.mode == Mode::Follow && !self.frozen && self.on()
    }

    pub fn frozen(&self) -> bool {
        self.frozen
    }

    /// The part shown at `now`.
    pub fn view(&self, now: Instant) -> Part {
        let since = now.saturating_duration_since(self.began);
        if self.still || since >= self.takes {
            return self.to;
        }
        let e = in_out(since.as_secs_f64() / self.takes.as_secs_f64());
        // Each edge goes straight from where it was to where it will be: never outside both.
        std::array::from_fn(|i| self.from[i] + (self.to[i] - self.from[i]) * e)
    }

    /// Whether the picture changes by the camera at `now` (a little longer than the move, so that its end is
    /// drawn).
    pub fn moving(&self, now: Instant) -> bool {
        self.next.is_some() || (!self.takes.is_zero() && now < self.began + self.takes + Duration::from_millis(40))
    }

    /// How much larger than the whole desktop the picture is at `now`.
    pub fn zoom(&self, now: Instant) -> f64 {
        let w = self.view(now)[2];
        if self.on() && w > 0.0 { self.desk.0 / w } else { 1.0 }
    }

    /// The part of the desktop to ask the guest for (x, y, w, h), or none for all of it: where the camera
    /// rests; while it moves, what holds all of the way (the move goes straight from part to part).
    pub fn wanted(&self, now: Instant) -> Option<[i32; 4]> {
        if !self.on() {
            return None;
        }
        let hull = |a: Part, b: Part| {
            let (left, top) = (a[0].min(b[0]), a[1].min(b[1]));
            [left, top, (a[0] + a[2]).max(b[0] + b[2]) - left, (a[1] + a[3]).max(b[1] + b[3]) - top]
        };
        let mut all = self.to;
        if now < self.began + self.takes {
            all = hull(all, self.from);
        }
        if let Some((next, _)) = self.next {
            all = hull(all, next);
        }
        let (left, top) = (all[0].floor().max(0.0), all[1].floor().max(0.0));
        let (right, bottom) = ((all[0] + all[2]).ceil().min(self.desk.0), (all[1] + all[3]).ceil().min(self.desk.1));
        let whole = left <= 0.0 && top <= 0.0 && right >= self.desk.0 && bottom >= self.desk.1;
        (!whole && right > left && bottom > top).then_some([left as i32, top as i32, (right - left) as i32, (bottom - top) as i32])
    }

    /// A part of the size the zoom `z` shows, with `left`, `top` as near as the desktop lets it: whole pixels,
    /// inside the desktop.
    fn placed(&self, left: f64, top: f64, z: f64) -> Part {
        let (w, h) = self.desk;
        let z = if z.is_nan() { 1.0 } else { z.clamp(1.0, ZOOM_MAX) };
        let (vw, vh) = ((w / z).round().clamp(1.0, w), (h / z).round().clamp(1.0, h));
        let inside = |v: f64, most: f64| if v.is_nan() { 0.0 } else { v.round().clamp(0.0, most) };
        [inside(left, w - vw), inside(top, h - vh), vw, vh]
    }

    fn around(&self, (x, y): (f64, f64), z: f64) -> Part {
        let z = if z.is_nan() { 1.0 } else { z.clamp(1.0, ZOOM_MAX) };
        self.placed(x - self.desk.0 / z / 2.0, y - self.desk.1 / z / 2.0, z)
    }

    /// The part that shows `r` with room round it (`pad`, in desktop pixels), as large as ZOOM_MAX allows.
    fn fit(&self, r: Part, pad: f64) -> Part {
        let (w, h) = self.desk;
        let z = (w / (r[2].max(0.0) + 2.0 * pad)).min(h / (r[3].max(0.0) + 2.0 * pad));
        self.around((r[0] + r[2] / 2.0, r[1] + r[3] / 2.0), z)
    }

    fn go(&mut self, to: Part, takes: Duration, now: Instant) {
        if to == self.to && self.next.is_none() {
            return; // going there, or there
        }
        (self.from, self.to, self.began, self.takes, self.next) = (self.view(now), to, now, takes, None);
    }

    /// Go in on `r`: straight from the whole desktop, else out to it first.
    fn switch_to(&mut self, r: Part, pad: f64, now: Instant) {
        let (to, whole) = (self.fit(r, pad), self.whole());
        // Where nothing moves there is no way by the whole desktop either: it is there at once.
        if self.still || (self.to == whole && self.next.is_none()) {
            self.go(to, FOCUS, now);
        } else if to != self.to || self.next.is_some() {
            self.go(whole, OUT, now);
            self.next = Some((to, IN));
        }
    }

    /// The agent did something. `unit`: desktop pixels in one unit of a 96 DPI window at zoom 1.
    pub fn acted(&mut self, a: Act, unit: f64, now: Instant) {
        if !self.follows() || !measured(unit) {
            return;
        }
        (self.idle, self.acted) = (Some(now + IDLE), Some(now));
        let pad = PAD * unit;
        if a.writing {
            // Closer on where it is written: the beginning of the box, or round the place pointed at last.
            let (w, h) = (WRITING.0 * unit, WRITING.1 * unit);
            let Some(r) = a.rect.map(|r| [r[0], r[1], r[2].min(w), r[3].min(h)]).or(a.at.map(|(x, y)| [x - w / 2.0, y - h / 2.0, w, h])) else { return };
            self.go(self.fit(r, pad), FOCUS, now);
            return;
        }
        let Some((x, y)) = a.at else { return };
        match a.window {
            Some((id, r)) if id != self.window => {
                self.window = id;
                self.switch_to(r, pad, now);
            }
            // The same window: the zoom stays, and the camera moves only when the action leaves the middle
            // of where it is, or of where it is going by way of the whole desktop (then that way goes on, to
            // the other place: the action is in the window it goes in on, not in the whole desktop).
            _ => {
                let v = self.next.map_or(self.to, |(to, _)| to);
                if (x - (v[0] + v[2] / 2.0)).abs() > v[2] * DEAD || (y - (v[1] + v[3] / 2.0)).abs() > v[3] * DEAD {
                    let to = self.around((x, y), self.desk.0 / v[2].max(1.0));
                    match &mut self.next {
                        Some(next) => next.0 = to,
                        None => self.go(to, PAN, now),
                    }
                }
            }
        }
    }

    /// Another window came to the front of the agent desktop. The camera goes in on it while the agent is
    /// at work (it acted within IDLE), and stays IDLE from then: a window that opens by itself later moves
    /// nothing, so windows that keep coming do not keep the camera in for longer than that.
    pub fn front_changed(&mut self, id: u64, r: Part, unit: f64, now: Instant) {
        let at_work = self.acted.is_some_and(|t| now < t + IDLE);
        if !self.follows() || !at_work || id == self.window || !measured(unit) {
            return;
        }
        self.window = id;
        self.idle = Some(now + IDLE);
        self.switch_to(r, PAD * unit, now);
    }

    /// Time passes: the second move of two begins, and a camera nothing happens under goes back to the whole
    /// desktop.
    pub fn tick(&mut self, now: Instant) {
        if let Some((to, takes)) = self.next
            && now >= self.began + self.takes + BETWEEN
        {
            self.next = None;
            self.go(to, takes, now);
        }
        if self.idle.is_some_and(|t| now >= t) {
            self.idle = None;
            if self.follows() {
                self.window = 0;
                self.go(self.whole(), OVERVIEW, now);
            }
        }
    }

    /// Hold the camera where it is at `now`, on whole pixels (the person presses what they see), or let it go.
    pub fn freeze(&mut self, on: bool, now: Instant) {
        if on == self.frozen {
            return;
        }
        self.frozen = on;
        if on {
            let v = self.view(now);
            let here = if self.on() { self.placed(v[0], v[1], self.desk.0 / v[2].max(1.0)) } else { v };
            (self.from, self.to, self.takes, self.next, self.idle) = (here, here, Duration::ZERO, None, None);
        } else if self.mode == Mode::Follow {
            self.idle = Some(now + IDLE);
        }
    }

    /// The person turned the wheel `notches` (up: in) with the pointer at the share `at` (0..1 each way) of
    /// the picture: the zoom changes round what is under the pointer, and the camera is theirs.
    pub fn wheel(&mut self, at: (f64, f64), notches: i32, now: Instant) {
        if self.frozen || !self.on() || notches == 0 {
            return;
        }
        // What the person sees is what they zoom: where the camera is on a way of its own, not where that
        // way ends. Their own notches add up (a notch while the one before still moves goes on from its end).
        let v = if self.mode == Mode::Hand { self.to } else { self.view(now) };
        (self.mode, self.idle, self.next, self.window) = (Mode::Hand, None, None, 0);
        let z = (self.desk.0 / v[2].max(1.0) * NOTCH.powi(notches.clamp(-64, 64))).clamp(1.0, ZOOM_MAX);
        let (x, y) = (v[0] + at.0.clamp(0.0, 1.0) * v[2], v[1] + at.1.clamp(0.0, 1.0) * v[3]);
        self.go(self.placed(x - at.0.clamp(0.0, 1.0) * self.desk.0 / z, y - at.1.clamp(0.0, 1.0) * self.desk.1 / z, z), WHEEL, now);
    }

    /// The header's switch: follow the agent, or show all of the desktop.
    pub fn set_follow(&mut self, on: bool, now: Instant) {
        if on {
            // Following already: nothing changes (not when it goes back out either). From the person's own
            // zoom or from "all": it goes back out as after an action, when nothing is done.
            if self.mode != Mode::Follow {
                (self.mode, self.idle) = (Mode::Follow, Some(now + IDLE));
            }
            return;
        }
        (self.mode, self.idle, self.window, self.next) = (Mode::All, None, 0, None);
        self.go(self.whole(), ALL, now);
    }

    /// A double click on the picture: out to all of the desktop when zoomed in; else follow again, going in
    /// on the window in front.
    pub fn toggle(&mut self, front: Option<(u64, Part)>, unit: f64, now: Instant) {
        if self.frozen || !self.on() {
            return;
        }
        // Zoomed in as the person sees it now, wherever the camera is going.
        if self.zoom(now) > ZOOMED {
            self.set_follow(false, now);
            return;
        }
        self.set_follow(true, now);
        if let Some((id, r)) = front.filter(|_| measured(unit)) {
            self.window = id;
            self.idle = Some(now + IDLE);
            self.go(self.fit(r, PAD * unit), FOCUS, now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNIT: f64 = 2.0; // a 1920 wide desktop in a picture 960 units wide

    fn camera() -> (Camera, Instant) {
        let now = Instant::now();
        let mut c = Camera::new(now);
        c.set_desk(1920, 1200, now);
        (c, now)
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn click(x: f64, y: f64, window: Option<(u64, Part)>) -> Act {
        Act { at: Some((x, y)), window, ..Default::default() }
    }

    #[test]
    fn a_second_click_in_the_window_it_is_going_to_does_not_stop_it() {
        let (mut c, now) = camera();
        let (a, b) = ([100.0, 100.0, 600.0, 500.0], [1300.0, 200.0, 560.0, 700.0]);
        c.acted(click(300.0, 300.0, Some((1, a))), UNIT, now);
        c.tick(now + ms(700));
        // To the other window, by way of the whole desktop; on the way out a second click in that window,
        // far from the middle of the whole desktop.
        c.acted(click(1500.0, 500.0, Some((2, b))), UNIT, now + ms(1000));
        c.acted(click(1750.0, 500.0, Some((2, b))), UNIT, now + ms(1200));
        assert_eq!(c.view(now + ms(1000) + OUT), c.whole(), "the way out is not begun anew");
        c.tick(now + ms(1000) + OUT + BETWEEN);
        let v = c.view(now + ms(3000));
        assert!(v[2] < 1920.0 && v[0] <= 1750.0 && v[0] + v[2] > 1750.0, "{v:?}");
    }

    #[test]
    fn what_held_it_for_one_session_does_not_hold_it_for_the_next() {
        let (mut c, now) = camera();
        let a = [100.0, 100.0, 600.0, 500.0];
        c.freeze(true, now);
        c.clear(now + ms(100));
        c.acted(click(300.0, 300.0, Some((1, a))), UNIT, now + ms(100));
        assert_eq!(c.view(now + ms(100) + FOCUS), c.fit(a, PAD * UNIT));
    }

    #[test]
    fn where_nothing_moves_it_is_in_the_other_window_at_once() {
        let (mut c, now) = camera();
        c.still = true;
        let (a, b) = ([100.0, 100.0, 600.0, 500.0], [1300.0, 200.0, 560.0, 700.0]);
        c.acted(click(300.0, 300.0, Some((1, a))), UNIT, now);
        assert_eq!(c.view(now), c.fit(a, PAD * UNIT));
        c.acted(click(1500.0, 500.0, Some((2, b))), UNIT, now + ms(1000));
        assert_eq!(c.view(now + ms(1000)), c.fit(b, PAD * UNIT));
    }

    #[test]
    fn windows_that_keep_coming_do_not_keep_it_in() {
        let (mut c, now) = camera();
        let (a, b, d) = ([100.0, 100.0, 600.0, 500.0], [1300.0, 200.0, 560.0, 700.0], [700.0, 600.0, 500.0, 400.0]);
        c.acted(click(300.0, 300.0, Some((1, a))), UNIT, now);
        // Within 4 s of the action: gone in on, for 4 s from then.
        c.front_changed(2, b, UNIT, now + ms(3000));
        c.tick(now + ms(3000) + OUT + BETWEEN);
        // Later than 4 s after the action: nothing.
        c.front_changed(3, d, UNIT, now + ms(5000));
        c.tick(now + ms(5000));
        assert_eq!(c.view(now + ms(6900)), c.fit(b, PAD * UNIT));
        c.tick(now + ms(7000));
        assert_eq!(c.view(now + ms(7000) + OVERVIEW), c.whole());
    }

    #[test]
    fn the_person_zooms_and_turns_what_they_see() {
        let (mut c, now) = camera();
        let b = [1300.0, 200.0, 560.0, 700.0];
        // It has just begun to go in: what shows is still all of the desktop, and a notch out leaves it so.
        c.acted(click(1500.0, 500.0, Some((2, b))), UNIT, now);
        c.wheel((0.5, 0.5), -1, now + ms(20));
        assert_eq!((c.mode, c.view(now + ms(20) + WHEEL)), (Mode::Hand, c.whole()));
        // Their own notches add up, also while the one before still moves.
        c.wheel((0.5, 0.5), 1, now + ms(100));
        c.wheel((0.5, 0.5), 1, now + ms(120));
        assert!((c.zoom(now + ms(1000)) - NOTCH * NOTCH).abs() < 0.01, "{}", c.zoom(now + ms(1000)));

        // On its way back out it still shows the window large: a double click there is "all", not "follow".
        let (mut c, now) = camera();
        c.acted(click(1500.0, 500.0, Some((2, b))), UNIT, now);
        c.tick(now + IDLE);
        c.toggle(None, UNIT, now + IDLE + ms(100));
        assert_eq!(c.mode, Mode::All);

        // "Follow" pressed while it follows changes nothing: it still goes back out.
        let (mut c, now) = camera();
        c.acted(click(1500.0, 500.0, Some((2, b))), UNIT, now);
        c.set_follow(true, now + ms(500));
        c.tick(now + IDLE);
        assert_eq!(c.view(now + IDLE + OVERVIEW), c.whole());
        // From the person's own zoom: following again, it goes back out when nothing is done.
        c.wheel((0.5, 0.5), 3, now + ms(6000));
        c.set_follow(true, now + ms(7000));
        c.tick(now + ms(7000) + IDLE);
        assert_eq!((c.mode, c.view(now + ms(7000) + IDLE + OVERVIEW)), (Mode::Follow, c.whole()));
    }

    #[test]
    fn the_curve_starts_slowly_and_ends_slowly() {
        assert_eq!((in_out(0.0), in_out(1.0)), (0.0, 1.0));
        assert!((bezier(0.25, 0.25, 0.75, 0.75, 0.3) - 0.3).abs() < 1e-6, "a straight line is itself");
        assert!(in_out(0.2) < 0.05 && in_out(0.8) > 0.95, "{} {}", in_out(0.2), in_out(0.8));
        let mut last = 0.0;
        for i in 0..=100 {
            let v = in_out(i as f64 / 100.0);
            assert!(v >= last && (0.0..=1.0).contains(&v), "at {i}: {v} after {last}");
            last = v;
        }
        assert_eq!((in_out(-3.0), in_out(7.0), in_out(f64::NAN)), (0.0, 1.0, 1.0));
    }

    #[test]
    fn the_window_in_front_and_the_one_at_a_point() {
        let w = |rect, id, kind| WinRect { rect, id, kind };
        let all = [w([500, 300, 560, 320], 9, WinKind::Tooltip), w([400, 200, 900, 700], 2, WinKind::Normal), w([0, 0, 1920, 1200], 1, WinKind::Normal)];
        assert_eq!(front(&all).map(|w| w.id), Some(2));
        assert_eq!(window_at(&all, (510, 310)).map(|w| w.id), Some(2), "a tip is no window of its own");
        assert_eq!(window_at(&all, (10, 10)).map(|w| w.id), Some(1));
        assert_eq!(window_at(&all, (900, 700)).map(|w| w.id), Some(1), "right and bottom edges are outside");
        assert_eq!(window_at(&all, (-5, 10)).map(|w| w.id), None);
        assert_eq!(part_of([400, 200, 900, 700]), [400.0, 200.0, 500.0, 500.0]);
        assert_eq!(part_of([900, 700, 400, 200])[2..], [0.0, 0.0], "a frame turned inside out has no size");
    }

    #[test]
    fn it_goes_in_on_the_window_the_agent_works_in() {
        let (mut c, now) = camera();
        assert_eq!((c.view(now), c.zoom(now), c.wanted(now)), ([0.0, 0.0, 1920.0, 1200.0], 1.0, None));
        // A window 800 x 500: with 56 of room each side it fits 1.92 times in the height... the width decides.
        let window = Some((7, [400.0, 300.0, 800.0, 500.0]));
        c.acted(click(800.0, 550.0, window), UNIT, now);
        let z = (1920.0f64 / (800.0 + 112.0)).min(1200.0 / (500.0 + 112.0));
        let to = c.view(now + FOCUS);
        assert_eq!(to[2..], [(1920.0 / z).round(), (1200.0 / z).round()]);
        assert_eq!((to[0] + to[2] / 2.0).round(), 800.0, "round the window's middle");
        assert!(c.moving(now + ms(100)) && !c.moving(now + FOCUS + ms(50)));
        // On the way everything is asked for; there, the part.
        assert_eq!(c.wanted(now + ms(100)), None);
        assert_eq!(c.wanted(now + FOCUS), Some([to[0] as i32, to[1] as i32, to[2] as i32, to[3] as i32]));
        assert!((c.zoom(now + FOCUS) - z).abs() < 0.01);
        // A window as large as the desktop: nothing to go in on.
        let (mut c, now) = camera();
        c.acted(click(800.0, 550.0, Some((1, [0.0, 0.0, 1920.0, 1200.0]))), UNIT, now);
        assert!(!c.moving(now) && c.wanted(now + FOCUS).is_none());
        // A small one: no closer than ZOOM_MAX, and never off the desktop.
        let (mut c, now) = camera();
        c.acted(click(1900.0, 1190.0, Some((3, [1880.0, 1180.0, 40.0, 20.0]))), UNIT, now);
        assert_eq!(c.view(now + FOCUS), [1120.0, 700.0, 800.0, 500.0]);
    }

    #[test]
    fn in_the_same_window_it_moves_only_when_the_action_leaves_the_middle() {
        let (mut c, now) = camera();
        let window = Some((7, [400.0, 300.0, 800.0, 500.0]));
        c.acted(click(800.0, 550.0, window), UNIT, now);
        let v = c.view(now + FOCUS);
        let t = now + FOCUS + ms(100);
        c.acted(click(v[0] + v[2] * 0.8, v[1] + v[3] * 0.2, window), UNIT, t);
        assert!(!c.moving(t), "inside the middle 70%");
        c.acted(click(v[0] + v[2] * 0.95, v[1] + v[3] * 0.5, window), UNIT, t);
        let to = c.view(t + PAN);
        assert_eq!(to[2..], v[2..], "the zoom stays");
        assert!(to[0] > v[0] && to[1] == v[1], "{to:?} from {v:?}");
        // While it moves, what is asked for holds where it was and where it goes.
        assert_eq!(c.wanted(t + ms(10)), Some([v[0] as i32, v[1] as i32, (to[0] + to[2] - v[0]) as i32, v[3] as i32]));
        let between = c.view(t + ms(300));
        assert!(between[0] >= v[0] && between[0] <= to[0]);
    }

    #[test]
    fn another_window_is_gone_to_by_way_of_the_whole_desktop() {
        let (mut c, now) = camera();
        c.acted(click(800.0, 550.0, Some((7, [400.0, 300.0, 800.0, 500.0]))), UNIT, now);
        let t = now + FOCUS + ms(100);
        c.acted(click(1200.0, 700.0, Some((8, [1000.0, 500.0, 500.0, 400.0]))), UNIT, t);
        assert_eq!(c.view(t + OUT), [0.0, 0.0, 1920.0, 1200.0]);
        assert_eq!(c.wanted(t + ms(10)), None);
        c.tick(t + OUT + ms(10));
        assert_eq!(c.view(t + OUT + ms(10)), [0.0, 0.0, 1920.0, 1200.0], "not before the first move is done");
        c.tick(t + OUT + BETWEEN);
        let to = c.view(t + OUT + BETWEEN + IN);
        assert!((to[0] + to[2] / 2.0 - 1250.0).abs() <= 1.0 && (to[1] + to[3] / 2.0 - 700.0).abs() <= 1.0 && to[2] < 1920.0, "{to:?}");
        // A window that comes to the front while the agent is at work is gone in on; later, it is not.
        let (mut c, now) = camera();
        c.front_changed(5, [400.0, 300.0, 800.0, 500.0], UNIT, now);
        assert!(!c.moving(now), "nothing was done yet");
        c.acted(Act::default(), UNIT, now); // a launch: no point
        c.front_changed(5, [400.0, 300.0, 800.0, 500.0], UNIT, now + ms(900));
        assert!(c.moving(now + ms(950)) && c.view(now + ms(900) + FOCUS)[2] < 1920.0);
    }

    #[test]
    fn writing_brings_it_closer() {
        let (mut c, now) = camera();
        c.acted(Act { writing: true, at: Some((960.0, 600.0)), ..Default::default() }, UNIT, now);
        // A box 330 x 80 units round the point, with room: 1920 / (660 + 112) = 2.49, so ZOOM_MAX.
        assert_eq!(c.view(now + FOCUS), [560.0, 350.0, 800.0, 500.0]);
        // A box that is written in: its beginning (660 x 60 of it here), not its middle.
        let (mut c, now) = camera();
        c.acted(Act { writing: true, at: Some((800.0, 230.0)), rect: Some([200.0, 200.0, 1200.0, 60.0]), ..Default::default() }, UNIT, now);
        assert_eq!(c.view(now + FOCUS), [130.0, 0.0, 800.0, 500.0]);
        // A large one (an editor): its top left corner, where the text begins.
        let (mut c, now) = camera();
        c.acted(Act { writing: true, at: Some((960.0, 600.0)), rect: Some([400.0, 300.0, 1100.0, 700.0]), ..Default::default() }, UNIT, now);
        assert_eq!(c.view(now + FOCUS), [330.0, 130.0, 800.0, 500.0]);
        // Typed with nothing pointed at before: it stays.
        let (mut c, now) = camera();
        c.acted(Act { writing: true, ..Default::default() }, UNIT, now);
        assert!(!c.moving(now));
    }

    #[test]
    fn it_goes_back_to_the_whole_desktop_when_nothing_happens_and_holds_still_when_frozen() {
        let (mut c, now) = camera();
        let window = Some((7, [400.0, 300.0, 800.0, 500.0]));
        c.acted(click(800.0, 550.0, window), UNIT, now);
        c.tick(now + IDLE - ms(1));
        assert!(c.view(now + IDLE + OVERVIEW)[2] < 1920.0);
        c.tick(now + IDLE);
        assert_eq!(c.view(now + IDLE + OVERVIEW), [0.0, 0.0, 1920.0, 1200.0]);
        // And then goes in on the same window again with the next action.
        c.acted(click(800.0, 550.0, window), UNIT, now + IDLE + OVERVIEW);
        assert!(c.view(now + IDLE + OVERVIEW + FOCUS)[2] < 1920.0);

        // Frozen in the middle of a move: it stops there, on whole pixels, and nothing moves it.
        let (mut c, now) = camera();
        c.acted(click(800.0, 550.0, window), UNIT, now);
        let t = now + ms(300);
        c.freeze(true, t);
        let held = c.view(t);
        assert!(held.iter().all(|v| v.fract() == 0.0) && held[2] < 1920.0 && held[2] > c.fit([400.0, 300.0, 800.0, 500.0], 56.0)[2], "{held:?}");
        assert!(!c.moving(t + ms(50)) && c.frozen());
        c.acted(click(100.0, 100.0, Some((9, [0.0, 0.0, 300.0, 300.0]))), UNIT, t);
        c.wheel((0.5, 0.5), 3, t);
        c.toggle(None, UNIT, t);
        c.tick(t + IDLE * 2);
        assert_eq!((c.view(t + IDLE * 3), c.mode), (held, Mode::Follow));
        assert_eq!(c.wanted(t), Some([held[0] as i32, held[1] as i32, held[2] as i32, held[3] as i32]));
        // Let go: after IDLE it goes back out.
        c.freeze(false, t + IDLE * 3);
        c.tick(t + IDLE * 4);
        assert_eq!(c.view(t + IDLE * 4 + OVERVIEW), [0.0, 0.0, 1920.0, 1200.0]);
    }

    #[test]
    fn the_wheel_zooms_round_the_pointer_and_takes_the_camera() {
        let (mut c, now) = camera();
        c.wheel((0.75, 0.25), 1, now);
        let v = c.view(now + WHEEL);
        assert_eq!(v[2..], [1600.0, 1000.0]);
        // The point under the pointer stays under it: 1440, 300.
        assert_eq!((v[0] + 0.75 * v[2], v[1] + 0.25 * v[3]), (1440.0, 300.0));
        assert_eq!(c.mode, Mode::Hand);
        // The agent's actions no longer move it.
        c.acted(click(100.0, 100.0, Some((9, [0.0, 0.0, 300.0, 300.0]))), UNIT, now + WHEEL);
        c.tick(now + IDLE * 2);
        assert_eq!(c.view(now + IDLE * 3), v);
        // No closer than ZOOM_MAX, no farther than the whole desktop.
        c.wheel((0.5, 0.5), 40, now + IDLE * 3);
        assert_eq!(c.view(now + IDLE * 4)[2..], [800.0, 500.0]);
        c.wheel((0.0, 1.0), -40, now + IDLE * 4);
        assert_eq!(c.view(now + IDLE * 5), [0.0, 0.0, 1920.0, 1200.0]);
        // A double click: follow again, in on the window in front; another: all of the desktop.
        c.toggle(Some((7, [400.0, 300.0, 800.0, 500.0])), UNIT, now + IDLE * 5);
        assert!(c.mode == Mode::Follow && c.view(now + IDLE * 5 + FOCUS)[2] < 1920.0);
        c.toggle(None, UNIT, now + IDLE * 5 + FOCUS);
        assert_eq!((c.mode, c.view(now + IDLE * 5 + FOCUS + ALL)), (Mode::All, [0.0, 0.0, 1920.0, 1200.0]));
        // The header's switch while frozen: all of the desktop is still gone out to.
        c.set_follow(true, now + IDLE * 6);
        c.acted(click(800.0, 550.0, Some((7, [400.0, 300.0, 800.0, 500.0]))), UNIT, now + IDLE * 6);
        c.freeze(true, now + IDLE * 6 + FOCUS);
        c.set_follow(false, now + IDLE * 6 + FOCUS);
        assert_eq!(c.view(now + IDLE * 6 + FOCUS + ALL), [0.0, 0.0, 1920.0, 1200.0]);
    }

    #[test]
    fn a_desktop_without_a_size_has_no_camera_and_numbers_from_a_file_do_no_harm() {
        let now = Instant::now();
        let mut c = Camera::new(now);
        c.acted(click(5.0, 5.0, Some((1, [0.0, 0.0, 10.0, 10.0]))), UNIT, now);
        c.wheel((0.5, 0.5), 2, now);
        c.toggle(Some((1, [0.0, 0.0, 10.0, 10.0])), UNIT, now);
        assert_eq!((c.view(now), c.zoom(now), c.wanted(now), c.moving(now)), ([0.0; 4], 1.0, None, false));
        // Another size: all of it again.
        let (mut c, now) = camera();
        c.acted(click(800.0, 550.0, Some((7, [400.0, 300.0, 800.0, 500.0]))), UNIT, now);
        c.set_desk(1280, 800, now + FOCUS);
        assert_eq!((c.view(now + FOCUS), c.moving(now + FOCUS)), ([0.0, 0.0, 1280.0, 800.0], false));
        // Points and frames far off the desktop, a unit of nothing.
        let (mut c, now) = camera();
        for (i, a) in [
            click(f64::from(i32::MAX), f64::from(i32::MIN), Some((1, [f64::from(i32::MIN), 0.0, 4.0e9, 4.0e9]))),
            click(-1.0e9, 1.0e9, Some((2, [1.0e9, 1.0e9, 0.0, 0.0]))),
            Act { writing: true, at: Some((2.0e9, -2.0e9)), ..Default::default() },
            Act { writing: true, rect: Some([-3.0e9, 5.0, 6.0e9, 0.0]), ..Default::default() },
        ]
        .into_iter()
        .enumerate()
        {
            let t = now + IDLE * i as u32;
            c.acted(a, UNIT, t);
            for at in [t, t + ms(200), t + IDLE] {
                c.tick(at);
                let v = c.view(at);
                assert!(v[0] >= 0.0 && v[1] >= 0.0 && v[2] >= 1.0 && v[3] >= 1.0 && v[0] + v[2] <= 1920.0 && v[1] + v[3] <= 1200.0, "{i}: {v:?}");
            }
        }
        let (mut c, now) = camera();
        c.acted(click(800.0, 550.0, Some((7, [400.0, 300.0, 800.0, 500.0]))), 0.0, now);
        c.acted(click(800.0, 550.0, Some((7, [400.0, 300.0, 800.0, 500.0]))), f64::NAN, now);
        assert!(!c.moving(now));
    }
}
