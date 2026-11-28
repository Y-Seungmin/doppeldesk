//! How the parts of `doppel watch` move: the curves of the mockup, how far along something is, and what is
//! there or not with a change that takes a moment (`Shown`) or says something else (`Swap`). Nothing moves
//! when Windows is told to show no animations (`set_still`): every change is there at once, and what goes
//! round and round is not drawn.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::watch_cam::bezier;

/// A CSS timing function, cubic-bezier(x1, y1, x2, y2).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Curve(pub f64, pub f64, pub f64, pub f64);

/// The mockup's curves: for what comes in or goes away, for what moves across the screen, for the log that
/// slides in; and CSS' own `ease` and `ease-in-out`.
pub const OUT: Curve = Curve(0.23, 1.0, 0.32, 1.0);
pub const IN_OUT: Curve = Curve(0.77, 0.0, 0.175, 1.0);
pub const DRAWER: Curve = Curve(0.32, 0.72, 0.0, 1.0);
pub const EASE: Curve = Curve(0.25, 0.1, 0.25, 1.0);
pub const EASE_IN_OUT: Curve = Curve(0.42, 0.0, 0.58, 1.0);

impl Curve {
    /// How far a change is when the share `x` (0 to 1) of its time has passed.
    pub fn at(self, x: f32) -> f32 {
        bezier(self.0, self.1, self.2, self.3, x as f64) as f32
    }
}

/// Windows shows no animations (`read_still`): nothing here moves.
static STILL: AtomicBool = AtomicBool::new(false);

pub fn set_still(on: bool) {
    STILL.store(on, Ordering::Relaxed);
}

pub fn still() -> bool {
    STILL.load(Ordering::Relaxed)
}

/// Whether Windows is set to show no animations in windows ("Animation effects" turned off).
pub fn read_still() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
    let mut on = windows::core::BOOL::from(true);
    let read = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    read.is_ok() && !on.as_bool()
}

/// The share (0 to 1) of `ms` that has passed at `now` since `since`; all of it when nothing moves (`still`).
fn share_with(still: bool, since: Instant, now: Instant, ms: u64) -> f32 {
    if still || ms == 0 {
        return 1.0;
    }
    (now.saturating_duration_since(since).as_secs_f32() * 1000.0 / ms as f32).clamp(0.0, 1.0)
}

pub fn share(since: Instant, now: Instant, ms: u64) -> f32 {
    share_with(still(), since, now, ms)
}

/// For how many seconds what began at `since` is there at `now`; one that never began, or while nothing
/// moves: for ever (what comes in with its age is there).
pub fn age(since: Option<Instant>, now: Instant) -> f32 {
    match since {
        Some(t) if !still() => now.saturating_duration_since(t).as_secs_f32(),
        _ => f32::MAX,
    }
}

/// Whether what began at `since` and takes `ms` is still going at `now` (a little longer, so that its end is
/// drawn).
pub fn going(since: Option<Instant>, now: Instant, ms: u64) -> bool {
    !still() && since.is_some_and(|t| now.saturating_duration_since(t) < Duration::from_millis(ms + 40))
}

/// Where in a turn of `ms` something that goes round and round since `since` is at `now` (0 to 1); none when
/// nothing moves.
pub fn turn(since: Instant, now: Instant, ms: u64) -> Option<f32> {
    (!still() && ms > 0).then(|| (now.saturating_duration_since(since).as_millis() % ms as u128) as f32 / ms as f32)
}

/// Something that is there or not. A change takes `ms` along `curve`; one that is made before the last is
/// over goes on from where that was.
#[derive(Clone, Copy, Debug)]
pub struct Shown {
    on: bool,
    at: Option<Instant>,
    from: f32,
    ms: u64,
    curve: Curve,
}

impl Shown {
    pub const fn new(on: bool, ms: u64, curve: Curve) -> Shown {
        Shown { on, at: None, from: 0.0, ms, curve }
    }

    /// It is there from `now` on, or not. `softly`: over its time; otherwise at once.
    pub fn set(&mut self, on: bool, now: Instant, softly: bool) {
        if on != self.on {
            self.from = self.level_with(still(), now);
            (self.on, self.at) = (on, softly.then_some(now));
        }
    }

    fn level_with(&self, still: bool, now: Instant) -> f32 {
        let to = if self.on { 1.0 } else { 0.0 };
        match self.at {
            Some(at) => self.from + (to - self.from) * self.curve.at(share_with(still, at, now, self.ms)),
            None => to,
        }
    }

    /// How much of it is there at `now`: 0 (nothing) to 1 (all).
    pub fn level(&self, now: Instant) -> f32 {
        self.level_with(still(), now)
    }

    pub fn moving(&self, now: Instant) -> bool {
        going(self.at, now, self.ms)
    }
}

/// How long what a line says takes to go, and what it says now to come.
pub const SWAP: u64 = 160;

/// A line that says one thing and then another: the old goes (SWAP), then the new comes (SWAP).
#[derive(Clone, Debug, Default)]
pub struct Swap<T> {
    now: T,
    was: Option<T>,
    at: Option<Instant>,
}

impl<T: PartialEq> Swap<T> {
    pub fn new(now: T) -> Swap<T> {
        Swap { now, was: None, at: None }
    }

    /// It says `v` from `at` on. `softly`: the old goes first; otherwise the new is there at once.
    pub fn set(&mut self, v: T, at: Instant, softly: bool) {
        if v != self.now {
            // One that had not come yet is not shown going: what was on screen goes.
            let coming = self.at.is_some_and(|t| share(t, at, 2 * SWAP) < 0.5);
            let old = std::mem::replace(&mut self.now, v);
            if !softly {
                (self.was, self.at) = (None, None);
            } else if !coming || self.was.is_none() {
                (self.was, self.at) = (Some(old), Some(at));
            }
        }
    }

    pub fn get(&self) -> &T {
        &self.now
    }

    fn shown_with(&self, still: bool, now: Instant) -> (&T, f32) {
        let x = self.at.map_or(1.0, |t| share_with(still, t, now, 2 * SWAP));
        match &self.was {
            Some(was) if x < 0.5 => (was, 1.0 - 2.0 * x),
            _ => (&self.now, (2.0 * x - 1.0).clamp(0.0, 1.0)),
        }
    }

    /// What it shows at `now`, and how much of that is there (0 to 1).
    pub fn shown(&self, now: Instant) -> (&T, f32) {
        self.shown_with(still(), now)
    }

    pub fn moving(&self, now: Instant) -> bool {
        going(self.at, now, 2 * SWAP)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn the_curves_begin_at_nothing_and_end_at_all() {
        for c in [OUT, IN_OUT, DRAWER, EASE, EASE_IN_OUT] {
            assert_eq!((c.at(0.0), c.at(1.0), c.at(-1.0), c.at(2.0)), (0.0, 1.0, 0.0, 1.0), "{c:?}");
            let mut last = 0.0;
            for i in 0..=50 {
                let v = c.at(i as f32 / 50.0);
                assert!(v >= last - 1e-6 && (0.0..=1.0).contains(&v), "{c:?} at {i}: {v} after {last}");
                last = v;
            }
        }
        // What comes in is nearly there after a third of its time; what moves across is slow at both ends.
        assert!(OUT.at(0.33) > 0.8, "{}", OUT.at(0.33));
        assert!(IN_OUT.at(0.2) < 0.05 && IN_OUT.at(0.8) > 0.95);
        assert!((EASE_IN_OUT.at(0.5) - 0.5).abs() < 1e-3);
    }

    #[test]
    fn a_share_of_a_time_is_between_nothing_and_all() {
        let t = Instant::now();
        assert_eq!(share_with(false, t, t, 200), 0.0);
        assert!((share_with(false, t, t + ms(50), 200) - 0.25).abs() < 1e-3);
        assert_eq!(share_with(false, t, t + ms(900), 200), 1.0);
        assert_eq!(share_with(false, t + ms(10), t, 200), 0.0, "before it began");
        // Nothing moves: it is over at once. So is what takes no time.
        assert_eq!((share_with(true, t, t, 200), share_with(false, t, t, 0)), (1.0, 1.0));
    }

    #[test]
    fn what_is_shown_comes_and_goes_over_its_time() {
        let t = Instant::now();
        let mut s = Shown::new(false, 200, Curve(0.25, 0.25, 0.75, 0.75)); // a straight line
        assert_eq!(s.level_with(false, t), 0.0);
        s.set(true, t, true);
        assert!((s.level_with(false, t + ms(100)) - 0.5).abs() < 1e-3);
        assert_eq!(s.level_with(false, t + ms(300)), 1.0);
        // Turned back half way: it goes on from where it was, not from all.
        s = Shown::new(false, 200, Curve(0.25, 0.25, 0.75, 0.75));
        s.set(true, t, true);
        s.set(false, t + ms(100), true);
        assert!((s.level_with(false, t + ms(100)) - 0.5).abs() < 1e-3);
        assert!((s.level_with(false, t + ms(200)) - 0.25).abs() < 1e-3);
        assert_eq!(s.level_with(false, t + ms(400)), 0.0);
        // Not softly: there at once. Set to what it is: nothing begins.
        let mut s = Shown::new(false, 200, OUT);
        s.set(true, t, false);
        assert_eq!(s.level_with(false, t), 1.0);
        s.set(true, t + ms(5), true);
        assert_eq!(s.level_with(false, t + ms(6)), 1.0);
        // Nothing moves: there at once.
        let mut s = Shown::new(false, 200, OUT);
        s.set(true, t, true);
        assert_eq!(s.level_with(true, t), 1.0);
    }

    #[test]
    fn a_line_says_the_old_until_it_is_gone_and_then_the_new() {
        let t = Instant::now();
        let mut s = Swap::new("a");
        assert_eq!(s.shown_with(false, t), (&"a", 1.0));
        s.set("a", t, true);
        assert_eq!(s.shown_with(false, t + ms(10)), (&"a", 1.0), "the same again: nothing goes");
        s.set("b", t, true);
        assert_eq!(s.get(), &"b");
        assert_eq!(s.shown_with(false, t), (&"a", 1.0));
        let (said, level) = s.shown_with(false, t + ms(SWAP / 2));
        assert!(said == &"a" && (level - 0.5).abs() < 1e-3);
        let (said, level) = s.shown_with(false, t + ms(SWAP + SWAP / 2));
        assert!(said == &"b" && (level - 0.5).abs() < 1e-3);
        assert_eq!(s.shown_with(false, t + ms(2 * SWAP)), (&"b", 1.0));
        // Nothing moves, or not softly: the new at once.
        assert_eq!(s.shown_with(true, t), (&"b", 1.0));
        s.set("c", t + ms(900), false);
        assert_eq!(s.shown_with(false, t + ms(900)), (&"c", 1.0));
    }
}
