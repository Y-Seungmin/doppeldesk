//! Frames for the viewers (`doppel view` in a terminal, `doppel watch` in a window), next to the agent's requests and
//! without using the inbox. Each kind has its own pair of files, so both can watch at once: while the terminal
//! viewer's heartbeat in `view.json` keeps changing, Sixel frames (up to 4 a second) are announced in `live.json`;
//! while the window viewer's in `view-jpeg.json` does, JPEG frames (up to 10) in `live-jpeg.json`. Only a changed
//! picture is encoded and written (`live_file`). `live.json` also carries the last action, for the pointer a viewer
//! draws, and is rewritten when only that changed.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use doppel_proto::{LastAction, Live, View, decode_view, is_own_viewer_file, is_viewer_file, live_file, live_meta_name};

use crate::{capture, sixel};

/// The viewer beats about once a second; after this long without a new beat it is taken to be gone.
const VIEWER_TIMEOUT: Duration = Duration::from_secs(3);
/// A viewer's own heartbeat file is removed after this long without a beat (the viewer was closed).
const VIEWER_GONE: Duration = Duration::from_secs(30);
const FRAME_INTERVAL: Duration = Duration::from_millis(250);
const JPEG_INTERVAL: Duration = Duration::from_millis(100);
/// While a person has control at a viewer: they are waiting to see what their own key or click did.
const JPEG_INTERVAL_HELD: Duration = Duration::from_millis(33);
/// How long the viewer loop rests between looks, and while a person has control.
const REST: Duration = Duration::from_millis(20);
const REST_HELD: Duration = Duration::from_millis(2);

/// Whether a person has control of the agent desktop (set by the request thread whenever the turn is published).
static HELD: AtomicBool = AtomicBool::new(false);
/// Set when input from the person at a viewer was run: the next picture is taken at once.
static INPUT: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

pub fn held(by_a_person: bool) {
    // Handed back: a caret looked for until now is not one for whoever has control next (judged here, where the
    // turn changes, not by the viewer loop, which may not look in between).
    if HELD.swap(by_a_person, Ordering::Relaxed) && !by_a_person {
        crate::caret::forget();
    }
}

/// The person's input was run: wake the viewer loop for a picture now, not at its next look.
pub fn input_ran() {
    *INPUT.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
    INPUT.1.notify_all();
}

/// The time between two pictures for a window viewer, and the loop's rest after a round. While a person has
/// control there is no rest after a round that took a picture (`pictured`): the system's timer makes even a 2 ms
/// rest some 15 ms, added to every frame (measured 2026-11-27: 79 ms a frame where the work was 62).
fn pace(held: bool, pictured: bool) -> (Duration, Duration) {
    match held {
        true if pictured => (JPEG_INTERVAL_HELD, Duration::ZERO),
        true => (JPEG_INTERVAL_HELD, REST_HELD),
        false => (JPEG_INTERVAL, REST),
    }
}

/// How often the caret of the window in front is asked for while a person has control (`caret::ask`: for a
/// browser that is a call into its process, made on a thread of its own).
const CARET_EVERY: Duration = Duration::from_millis(100);

/// Whether the caret is to be asked for again at `now`, last asked at `last`: only while a person has control.
fn caret_due(held: bool, last: Option<Instant>, now: Instant) -> bool {
    held && last.is_none_or(|t| now.saturating_duration_since(t) >= CARET_EVERY)
}

const JPEG_QUALITY: u8 = 82;
/// Frame pictures kept on disk (`live_file`).
const KEEP_FRAMES: u64 = 3;

/// Written by the request thread, read by the viewer thread (`run`).
static LAST: Mutex<LastAction> = Mutex::new(LastAction { n: 0, kind: String::new(), x: None, y: None, rect: None, text: String::new(), failed: Vec::new() });

fn last() -> std::sync::MutexGuard<'static, LastAction> {
    LAST.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether a round of the viewer loop stops before viewer number `n` of the round (0 or 1) because input of the
/// person's was run meanwhile (`waiting`). Only before the second, and not when the round before was cut too:
/// with input every 30 ms and a picture taking 60, the other viewer would never get its turn.
fn cuts_round(n: usize, waiting: bool, cut_last: bool) -> bool {
    n > 0 && waiting && !cut_last
}

/// The viewer loop, on its own thread so capturing and encoding frames never delays the agent's requests.
pub fn run(dir: std::path::PathBuf, hidden: bool) {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); // WIC
    }
    let mut viewers = [Viewer { jpeg: false, ..Default::default() }, Viewer { jpeg: true, ..Default::default() }];
    // The window viewer first in the round after the person's input was run: its picture is the one waited for.
    let mut window_first = false;
    // Whether the last round was cut short for such input.
    let mut cut = false;
    loop {
        let order = if window_first { [1, 0] } else { [0, 1] };
        let mut pictured = false;
        for (n, i) in order.into_iter().enumerate() {
            // Input of the person's was run while the first of the two was served: the round starts again, with
            // the window viewer, instead of a picture for the other one first.
            let waiting = *INPUT.0.lock().unwrap_or_else(|e| e.into_inner());
            if cuts_round(n, waiting, cut) {
                cut = true;
                break;
            }
            cut &= n == 0; // a round that reached its second viewer was not cut
            pictured |= viewers[i].tick(&dir, hidden);
        }
        // Rest, or less when the person's input was run meanwhile: then the window viewer's picture is due now.
        let rest = pace(HELD.load(Ordering::Relaxed), pictured).1;
        let ran = INPUT.0.lock().unwrap_or_else(|e| e.into_inner());
        let (mut ran, _) = INPUT.1.wait_timeout_while(ran, rest, |ran| !*ran).unwrap_or_else(|e| e.into_inner());
        window_first = std::mem::take(&mut *ran);
        if window_first {
            viewers[1].last_capture = None;
        }
    }
}

/// Remember an action for the viewers. Called by every input path, the agent's and the person's at the viewer.
pub fn note(kind: &str, at: Option<(i32, i32)>, text: &str) {
    set(kind, at, None, text);
}

/// `note` for an action on a control: its rectangle (left, top, right, bottom); the point is its centre.
pub fn note_rect(kind: &str, rect: [i32; 4], text: &str) {
    let mid = |a: i32, b: i32| ((a as i64 + b as i64) / 2) as i32;
    set(kind, Some((mid(rect[0], rect[2]), mid(rect[1], rect[3]))), Some(rect), text);
}

/// One whole action under one lock, so the viewer thread never reads half of it.
fn set(kind: &str, at: Option<(i32, i32)>, rect: Option<[i32; 4]>, text: &str) {
    let mut a = last();
    // Which of the actions before it failed goes on with it: a viewer may not have looked since that was known.
    let failed = std::mem::take(&mut a.failed);
    *a = LastAction { n: a.n + 1, kind: kind.into(), x: at.map(|p| p.0), y: at.map(|p| p.1), rect, text: text.chars().take(120).collect(), failed };
}

/// How many actions were noted so far: asked before an action is run, for `failed_since`.
pub fn noted() -> u64 {
    last().n
}

/// What was run after `before` actions had been noted could not be done: when it was noted, the viewers are
/// told so, with the same action.
pub fn failed_since(before: u64) {
    mark_failed(&mut last(), before);
}

fn mark_failed(a: &mut LastAction, before: u64) {
    if a.n > before && !a.is_failed() {
        a.failed.insert(0, a.n);
        a.failed.truncate(doppel_proto::FAILED_KEPT);
    }
}

#[derive(Default)]
struct Viewer {
    /// Which kind this serves: the window viewer (JPEG) or the terminal one (Sixel).
    jpeg: bool,
    /// Each viewer's heartbeat file: its last beat, when that last changed, what it asks for.
    peers: HashMap<String, (u64, Instant, View)>,
    files: Vec<String>,
    last_scan: Option<Instant>,
    /// The viewers being served; a new one gets a picture even if the screen has not changed.
    serving: Vec<u64>,
    last_capture: Option<Instant>,
    last_hash: u64,
    frame: u64,
    meta: Live,
    /// When the caret of the window in front was asked for last (window viewers, while a person has control).
    caret_asked: Option<Instant>,
}

/// Whether the minimized windows are told by themselves, in the meta of the frame on show: only when the picture
/// did not change (the window was covered, or off the screen) and a frame was announced at all. Ahead of a
/// picture that changes, a button would stand on a frame that still shows its window, or be missing on one
/// that no longer does: then the list goes with the new frame.
fn told_alone(moved: bool, differs: bool, frame: u64) -> bool {
    !moved && differs && frame > 0
}

/// The part of the screen the window viewers get instead of all of it: what the one viewer asks for when it
/// watches alone. Several get the whole screen: they share one stream of pictures, and each scales its own.
/// `unread`: a viewer's file could not be read this time though it was heard from within VIEWER_TIMEOUT (a
/// file held by someone, or caught half written). That viewer is still watching, and what it asks for now is
/// not known (it may be the one viewer's own newer file): the whole screen until it is read again or gone.
fn part_asked(active: &[View], unread: bool, jpeg: bool) -> Option<[i32; 4]> {
    match active {
        [only] if jpeg && !unread => only.crop,
        _ => None,
    }
}

/// One request of every viewer. A viewer that moved (from its own file to a slot) beats in two files for a
/// moment: its higher beat is its later one, whenever each file was looked at (the file it left may be found
/// only after the one it went to was read: heard from "later", and older). The same beat in both: the one heard
/// from later. Viewers without an id (0) are each their own.
fn latest_of_each(mut active: Vec<(Instant, View)>) -> Vec<View> {
    active.sort_by(|a, b| a.1.viewer.cmp(&b.1.viewer).then(b.1.beat.cmp(&a.1.beat)).then(b.0.cmp(&a.0)));
    active.dedup_by(|later, kept| later.1.viewer != 0 && later.1.viewer == kept.1.viewer);
    active.into_iter().map(|(_, v)| v).collect()
}

impl Viewer {
    /// One look for this kind of viewer. True when a picture of the screen was taken (or tried).
    fn tick(&mut self, dir: &Path, hidden: bool) -> bool {
        let now = Instant::now();
        let Some(v) = self.gather(dir, now) else { return false };
        let action = { let a = last(); (a.n > 0).then(|| a.clone()) };
        if action != self.meta.action && self.frame > 0 {
            self.meta.action = action.clone();
            if !self.write_meta(dir) {
                self.meta.action = None; // try again next tick
            }
        }
        let interval = if v.jpeg { pace(HELD.load(Ordering::Relaxed), false).0 } else { FRAME_INTERVAL };
        if self.last_capture.is_some_and(|t| now - t < interval) {
            return false;
        }
        self.last_capture = Some(now);
        // Looked at as often as the screen: a window that was minimized or brought back is told with the frame
        // that shows it (below).
        let minimized = if v.jpeg { crate::windows_list::minimized() } else { Vec::new() };
        // Where the person's typing goes, for a window viewer to draw their IME's composition there; told with the
        // frame it belongs to (a caret that moved makes a new one).
        let held = v.jpeg && HELD.load(Ordering::Relaxed);
        if caret_due(held, self.caret_asked, now) {
            crate::caret::ask();
            self.caret_asked = Some(now);
        } else if !held {
            self.caret_asked = None;
        }
        // What the last look found, if it is one for now (not waited for: the next frame has it).
        let caret = if held { crate::caret::found() } else { None };
        let Ok((sw, sh, px, windows)) = capture::grab_screen_for_viewers(hidden) else { return true };
        let windows = if v.jpeg { windows } else { Vec::new() };
        // The part asked for, as far as it is on the screen; none of it is: the whole screen.
        let crop = v.crop.and_then(|c| doppel_proto::clamp_rect(c, [0, 0, sw as i32, sh as i32]));
        let (pw, ph, px) = match crop {
            Some(c) => (c[2] as u32, c[3] as u32, capture::cut(&px, sw, c)),
            None => (sw, sh, px),
        };
        let (w, h) = sixel::fit(pw, ph, v.width.max(64), v.height.max(64));
        let mut hasher = DefaultHasher::new();
        (w, h, v.jpeg, crop, sw, sh, caret).hash(&mut hasher); // the desktop's size is in the meta, with or without a new picture
        if v.jpeg {
            px.hash(&mut hasher);
        }
        let small = (!v.jpeg).then(|| sixel::resize(&px, pw, ph, w, h));
        if let Some(s) = &small {
            s.hash(&mut hasher);
        }
        let hash = hasher.finish();
        let moved = hash != self.last_hash;
        if told_alone(moved, minimized != self.meta.minimized || windows != self.meta.windows, self.frame) {
            let before = (std::mem::replace(&mut self.meta.minimized, minimized.clone()), std::mem::replace(&mut self.meta.windows, windows.clone()));
            if !self.write_meta(dir) {
                (self.meta.minimized, self.meta.windows) = before; // try again next time
            }
        }
        if !moved {
            return true; // nothing moved: the viewer keeps showing the last frame
        }
        let name = live_file(self.frame + 1, v.jpeg);
        let tmp = dir.join(format!(".tmp-{name}"));
        let written = match &small {
            Some(s) => std::fs::write(&tmp, sixel::encode(s, w, h)).is_ok(),
            None => capture::encode_jpeg(&tmp, pw, ph, &px, (w, h), JPEG_QUALITY).is_ok(),
        } && std::fs::rename(&tmp, dir.join(&name)).is_ok();
        if !written {
            return true; // try again on the next tick
        }
        self.frame += 1;
        // Keep the last few pictures: a viewer that just read live.json may still be opening one of them.
        if let Some(old) = self.frame.checked_sub(KEEP_FRAMES) {
            let _ = std::fs::remove_file(dir.join(live_file(old, self.jpeg)));
        }
        let session = crate::SESSION.load(std::sync::atomic::Ordering::Relaxed);
        self.meta = Live { frame: self.frame, width: w, height: h, screen_width: sw, screen_height: sh, jpeg: v.jpeg, action, session, minimized, windows, crop, composed: hidden && v.jpeg, caret };
        // Only an announced frame is done. If announcing failed, the picture on disk is already the new one: forget
        // every hash, so whatever the screen shows next (even the old picture again) is written and announced.
        self.last_hash = if self.write_meta(dir) { hash } else { 0 };
        true
    }

    /// What the viewers of this kind ask for together, or None when none is watching. Window viewers scale the
    /// picture down themselves, so they get the largest size asked for; terminal viewers cannot, so the smallest.
    fn gather(&mut self, dir: &Path, now: Instant) -> Option<View> {
        // Files come and go only with viewers: list the folder a couple of times a second, read the files every tick.
        if self.last_scan.is_none_or(|t| now - t > Duration::from_millis(500)) {
            self.last_scan = Some(now);
            self.files = std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| is_viewer_file(n, self.jpeg))
                .collect();
            self.peers.retain(|name, _| self.files.contains(name));
        }
        let mut active: Vec<(Instant, View)> = Vec::new();
        let mut unread = false;
        for name in &self.files {
            let Some(v) = crate::read_shared(&dir.join(name)).and_then(|raw| decode_view(&raw)) else {
                // Unreadable or emptied (or caught mid-write): it is not beating, so it still expires like a closed
                // viewer's file instead of being read again every tick for ever.
                let peer = self.peers.entry(name.clone()).or_insert((0, now, View::default()));
                unread |= peer.2.beat > 0 && now - peer.1 < VIEWER_TIMEOUT;
                if now - peer.1 > VIEWER_GONE && is_own_viewer_file(name, self.jpeg) {
                    let _ = std::fs::remove_file(dir.join(name));
                }
                continue;
            };
            let first = !self.peers.contains_key(name);
            let peer = self.peers.entry(name.clone()).or_insert((v.beat, now, v));
            // A slot is reused by the next viewer, whose count may stand where the last one's stopped: the id counts.
            if peer.0 != v.beat || peer.2.viewer != v.viewer || (first && v.beat != 0) {
                peer.1 = now;
            } else if first {
                peer.1 = now - VIEWER_GONE; // never beat while we looked: not watching
            }
            peer.0 = v.beat;
            peer.2 = v;
            if now - peer.1 < VIEWER_TIMEOUT {
                active.push((peer.1, v));
            } else if now - peer.1 > VIEWER_GONE && is_own_viewer_file(name, self.jpeg) {
                let _ = std::fs::remove_file(dir.join(name)); // a closed viewer's own file
            }
        }
        let active = latest_of_each(active);
        let mut ids: Vec<u64> = active.iter().map(|v| v.viewer).collect();
        ids.sort_unstable();
        ids.dedup();
        if ids != self.serving {
            if ids.iter().any(|id| !self.serving.contains(id)) {
                self.last_hash = 0; // someone new: send a picture now
            }
            self.serving = ids;
        }
        let pick = |a: u32, b: u32| if self.jpeg { a.max(b) } else { a.min(b) };
        let first = active.first()?;
        let (width, height) = active.iter().fold((first.width, first.height), |(w, h), v| (pick(w, v.width), pick(h, v.height)));
        Some(View { beat: 0, viewer: 0, width, height, jpeg: self.jpeg, crop: part_asked(&active, unread, self.jpeg) })
    }

    fn write_meta(&self, dir: &Path) -> bool {
        crate::put(dir, live_meta_name(self.jpeg), &serde_json::to_value(&self.meta).unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_come_faster_while_a_person_has_control() {
        let ms = Duration::from_millis;
        assert_eq!(pace(false, false), (ms(100), ms(20)));
        assert_eq!(pace(false, true), (ms(100), ms(20)), "the agent's own pace does not change");
        // Nothing to do in the round (no viewer, or no picture due yet): a short rest, not a spin.
        assert_eq!(pace(true, false), (ms(33), ms(2)));
        // The round took a picture, however fast: the next round starts at once.
        assert_eq!(pace(true, true), (ms(33), ms(0)));
    }

    #[test]
    fn the_caret_is_asked_for_only_while_a_person_has_control_and_not_more_than_ten_times_a_second() {
        let t = Instant::now();
        assert!(!caret_due(false, None, t), "nobody has control");
        assert!(caret_due(true, None, t), "control taken: at once");
        assert!(!caret_due(true, Some(t), t + Duration::from_millis(99)));
        assert!(caret_due(true, Some(t), t + CARET_EVERY));
    }

    #[test]
    fn input_cuts_a_round_short_but_not_two_in_a_row() {
        assert!(cuts_round(1, true, false));
        assert!(!cuts_round(0, true, false), "the first viewer of a round is always served");
        assert!(!cuts_round(1, false, false) && !cuts_round(1, false, true));
        assert!(!cuts_round(1, true, true), "the round before was cut: this time the other viewer gets its turn");
    }

    #[test]
    fn input_that_was_run_ends_the_rest_at_once() {
        let t0 = Instant::now();
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(30));
            input_ran();
        });
        let ran = INPUT.0.lock().unwrap();
        let (mut ran, timed_out) = INPUT.1.wait_timeout_while(ran, Duration::from_secs(5), |ran| !*ran).unwrap();
        assert!(*ran && !timed_out.timed_out() && t0.elapsed() < Duration::from_secs(2));
        *ran = false;
    }
}

#[cfg(test)]
mod told_tests {
    use super::{latest_of_each, mark_failed, part_asked, told_alone};
    use doppel_proto::{LastAction, View};
    use std::time::{Duration, Instant};

    #[test]
    fn a_part_is_sent_only_to_a_window_viewer_that_watches_alone() {
        let v = |viewer, crop| View { beat: 1, viewer, width: 800, height: 600, jpeg: true, crop };
        let part = Some([10, 20, 300, 200]);
        assert_eq!(part_asked(&[v(1, part)], false, true), part);
        assert_eq!(part_asked(&[v(1, None)], false, true), None);
        // Two window viewers share one stream: the whole screen, whoever asks for a part.
        assert_eq!(part_asked(&[v(1, part), v(2, None)], false, true), None);
        assert_eq!(part_asked(&[v(1, part), v(2, part)], false, true), None);
        // Also while a file cannot be read for a moment: another viewer still watching, or this one's own
        // newer file, which may ask for another part than the older one that was read.
        assert_eq!(part_asked(&[v(1, part)], true, true), None);
        // The terminal viewer has no parts.
        assert_eq!(part_asked(&[v(1, part)], false, false), None);
        assert_eq!(part_asked(&[], false, true), None);
    }

    #[test]
    fn a_viewer_in_two_files_counts_by_its_higher_beat() {
        let t = Instant::now();
        let ms = Duration::from_millis;
        let v = |viewer: u64, beat: u64, left: i32| View { beat, viewer, width: 960, height: 600, jpeg: true, crop: Some([left, 0, 100, 100]) };
        // The file it left is found after the one it went to was read: the later beat still counts.
        assert_eq!(latest_of_each(vec![(t, v(7, 12, 2)), (t + ms(500), v(7, 11, 1))]), [v(7, 12, 2)]);
        assert_eq!(latest_of_each(vec![(t + ms(500), v(7, 12, 2)), (t, v(7, 11, 1))]), [v(7, 12, 2)]);
        // The same beat in both: the one heard from later.
        assert_eq!(latest_of_each(vec![(t, v(7, 12, 1)), (t + ms(30), v(7, 12, 2))]), [v(7, 12, 2)]);
        // Others are others, and viewers without an id are each their own.
        assert_eq!(latest_of_each(vec![(t, v(8, 3, 1)), (t, v(7, 12, 2)), (t, v(0, 5, 3)), (t, v(0, 4, 4))]).len(), 4);
        assert!(latest_of_each(Vec::new()).is_empty());
    }

    #[test]
    fn only_an_action_that_was_noted_is_marked_as_failed() {
        let mut a = LastAction { n: 4, kind: "launch".into(), ..Default::default() };
        mark_failed(&mut a, 4); // nothing was noted since (a screenshot, an action of the person's)
        assert!(!a.is_failed());
        mark_failed(&mut a, 3);
        mark_failed(&mut a, 3);
        assert!(a.is_failed() && a.failed == [4], "once");
        // The next action is not one that failed, and still tells of the one before; the newest first, and
        // no more than are kept.
        let mut next = LastAction { n: 5, failed: a.failed.clone(), ..Default::default() };
        assert!(!next.is_failed() && next.failed == [4]);
        for n in 5..20 {
            next.n = n;
            mark_failed(&mut next, n - 1);
        }
        assert_eq!(next.failed, [19, 18, 17, 16, 15, 14, 13, 12]);
        // Told only when it is so: older viewers and files are as they were.
        assert!(!serde_json::to_string(&LastAction { n: 1, ..Default::default() }).unwrap().contains("failed"));
        assert!(serde_json::from_str::<LastAction>(r#"{"n":1,"kind":"key"}"#).is_ok_and(|a| !a.is_failed()));
        assert!(serde_json::from_str::<LastAction>(&serde_json::to_string(&a).unwrap()).is_ok_and(|b| b == a));
        // A number far down a list that is longer than any guest of ours writes is not looked for.
        let long = LastAction { n: 1, failed: (2..40).chain([1]).collect(), ..Default::default() };
        assert!(!long.is_failed());
    }

    #[test]
    fn minimized_windows_are_told_by_themselves_only_when_the_picture_stays() {
        assert!(told_alone(false, true, 5));
        // With a picture that changes they go in that frame's meta, never ahead of it.
        assert!(!told_alone(true, true, 5));
        assert!(!told_alone(false, false, 5) && !told_alone(true, false, 5));
        // No frame announced yet: no meta to put them in.
        assert!(!told_alone(false, true, 0));
    }
}
