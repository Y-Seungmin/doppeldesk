//! The sessions the window follows: their folders watched for change, read each beat, the one to show chosen
//! (and kept while the person is in control of it), and what each guest is asked to send.

use super::*;

/// The folder of the session on screen, for the thread that waits for its files to change.
static WATCHED: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);
/// A "files changed" message is on its way to the window: not sent again until it was handled.
pub(super) static CHANGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(super) const WM_FILES_CHANGED: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 7;

/// Tell the window when a file of the session on screen changes (an answer to an input, a new frame), so it
/// does not wait for its timer to look (measured 2026-11-27: of 70 ms from a typed character to its answer, 55 ms
/// were two waits for the 33 ms timer). Only a short cut: the timer still looks, where no notice comes (a folder
/// that gives none, a session picked up later).
pub(super) fn watch_files(hwnd: isize) {
    use windows::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows::Win32::Storage::FileSystem::{
        FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FindCloseChangeNotification, FindFirstChangeNotificationW,
        FindNextChangeNotification,
    };
    use windows::Win32::System::Threading::WaitForSingleObject;
    use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
    let watched = || WATCHED.lock().unwrap_or_else(|e| e.into_inner()).clone();
    loop {
        let Some(dir) = watched() else {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        };
        let what = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE;
        let Ok(h) = (unsafe { FindFirstChangeNotificationW(&HSTRING::from(dir.as_os_str()), false, what) }) else {
            std::thread::sleep(Duration::from_millis(500));
            continue;
        };
        while watched().as_ref() == Some(&dir) {
            match unsafe { WaitForSingleObject(h, 300) } {
                WAIT_OBJECT_0 => {
                    if !CHANGED.swap(true, std::sync::atomic::Ordering::SeqCst)
                        && unsafe { PostMessageW(Some(HWND(hwnd as _)), WM_FILES_CHANGED, WPARAM(0), LPARAM(0)) }.is_err()
                    {
                        let _ = unsafe { FindCloseChangeNotification(h) };
                        return; // the window is gone
                    }
                    if unsafe { FindNextChangeNotification(h) }.is_err() {
                        break;
                    }
                }
                WAIT_TIMEOUT => {}
                _ => break,
            }
        }
        let _ = unsafe { FindCloseChangeNotification(h) };
    }
}

/// The order in which the sessions are looked at for news: the one on screen first, the others as they are.
pub(super) fn look_order(dirs: &[&PathBuf], current: Option<&PathBuf>) -> Vec<usize> {
    let mut order: Vec<usize> = (0..dirs.len()).collect();
    order.sort_by_key(|&i| Some(dirs[i]) != current);
    order
}

/// What becomes of "not heard from since" (`lost`) as the guest of the session on screen beats or not: since
/// when it is not heard from, and whether it was just heard from again.
fn hearing(lost: Option<Instant>, beats: bool, now: Instant) -> (Option<Instant>, bool) {
    match (lost, beats) {
        (None, false) => (Some(now), false),
        (Some(_), true) => (None, true),
        _ => (lost, false),
    }
}

/// Whether the session on screen (still among the sessions found) is kept though another one shows news: while
/// the person is in control of it, or while it showed something new in the last 5 s (`quiet_for`: since then).
fn stays(control: bool, quiet_for: Option<Duration>) -> bool {
    control || quiet_for.is_some_and(|t| t < Duration::from_secs(5))
}

/// Whether a session chosen in the tray (`age` ago) is still waited for: not while the person is in control
/// here (their desktop is not taken from them), not once it is on screen, not past `CHOSEN_WAITS`.
fn keeps_chosen(control: bool, on_screen: bool, age: Duration) -> bool {
    !control && !on_screen && age < CHOSEN_WAITS
}

/// Whether the session chosen in the tray may be taken in this look: not while a hand-back to the session on screen
/// is still going out (`release`: written next; `outstanding`: a batch not answered yet), which is for that session
/// and would be dropped with it (`control_tick`). Only the switch waits, while `keeps_chosen`; the hand-back, and the
/// person taking control again (which drops the chosen one), go on as they did.
fn takes_chosen(release: bool, outstanding: bool) -> bool {
    !release && !outstanding
}

/// Whether a session not on screen whose picture was read before (`seen_before`) is passed over as one a stopped
/// session left behind: unless it was chosen in the tray, or an empty screen (`quiet`) takes it alive (`alive`: its
/// guest beats and its server runs, `tray::running`; a guest may beat a while after its server ended; looked at only
/// then). The session on screen is not asked this: when its server ends, its last picture stays, said to be not
/// heard from (`hearing`).
fn left_behind(seen_before: bool, wanted: bool, quiet: bool, alive: impl FnOnce() -> bool) -> bool {
    seen_before && !wanted && !(quiet && alive())
}

/// Beat, pick up new frames and actions, advance the pointer. True when the window needs repainting.
pub(super) fn tick(s: &mut State, hwnd: HWND) -> bool {
    let now = Instant::now();
    // Nothing alive is on screen (looked at once a second): the session shown is gone or its guest stopped beating,
    // or nothing was shown yet. Then a session that is alive is taken though it shows nothing new, the one that
    // asks for the person last, so it stays (found in the first live test: the window kept a dead session's
    // picture while the agent that had called waited in another).
    let mut quiet = false;
    let mut changed = false;
    if now - s.last_beat >= Duration::from_secs(1) {
        s.last_beat = now;
        s.beat += 1;
        refresh(&mut s.sources, &s.local, true);
        s.running = s.sources.iter().filter(|x| crate::tray::running(&x.name, &x.dir)).map(|x| x.dir.clone()).collect();
        // The session on screen is over (its folder is gone): the screen is empty again, until another shows.
        if s.shown.as_ref().is_some_and(|(_, d, _)| !s.sources.iter().any(|x| x.dir == *d)) {
            s.last = Some((s.agent.0.clone(), now));
            (s.shown, s.frame, s.lost, s.back) = (None, None, None, None);
            (s.from, s.to, s.ring, s.lock, s.action) = (None, None, None, None, None);
            s.log.clear();
            s.cam.clear(now);
            (s.front, s.under) = (0, None);
            close_sheet(s, false);
            s.mv.session(false, false, now);
            s.known = known_agents();
            changed = true;
        }
        // Still there, but its guest does not beat: the picture is the last one it sent. (A session that does
        // not name itself is of a helper from before the beat: never said to be lost.)
        if let Some((_, d, l)) = s.shown.as_ref().filter(|(_, _, l)| l.session != 0) {
            let (lost, back) = hearing(s.lost, beating(d, l.session), now);
            changed |= lost != s.lost;
            s.lost = lost;
            if back {
                s.back = Some(now);
            }
        }
        quiet = !s.ctl.on && s.shown.as_ref().is_none_or(|(_, d, l)| !s.sources.iter().any(|x| x.dir == *d) || !beating(d, l.session));
        if quiet {
            s.sources.sort_by_key(|x| asking(&x.dir));
        }
        ask(s, hwnd, now);
    }
    // Stay on the session shown while it is alive; otherwise take whichever has news.
    let current = s.shown.as_ref().map(|(_, d, _)| d.clone());
    // A session chosen in the tray's menu is shown in place of the others, as soon as its picture comes; given
    // up when it is on screen, after `CHOSEN_WAITS`, or at once while the person is in control here.
    // Chosen while on screen already: it counts as news of it just now, so it stays as a session that just showed
    // something does (`stays`), not left in this same look for another one's news.
    // The folder as this window found it (the case of its letters may differ on the command line); not one that
    // does not run (its server ended after the tray's menu was opened): its folder may still hold its last picture.
    let found = |d: &PathBuf| s.sources.iter().map(|x| &x.dir).find(|x| x.as_os_str().eq_ignore_ascii_case(d.as_os_str())).cloned();
    s.chosen = s.chosen.take().map(|(d, t)| (found(&d).unwrap_or(d), t)).filter(|(d, _)| found(d).is_none() || s.running.contains(d));
    if let Some((d, _)) = s.chosen.as_ref().filter(|(d, _)| !s.ctl.on && current.as_ref() == Some(d))
        && let Some(src) = s.sources.iter_mut().find(|x| x.dir == *d)
    {
        src.seen = Some(now);
    }
    s.chosen = s.chosen.take().filter(|(d, t)| keeps_chosen(s.ctl.on, current.as_ref() == Some(d), now.saturating_duration_since(*t)));
    let chosen = s.chosen.as_ref().map(|(d, _)| d.clone());
    // While the person is in control of it, it is never left for another one's news, however long it shows
    // nothing new: their clicks and keys must not lose their desktop (only when its folder is gone).
    // The one on screen is looked at first: with news in this look it is alive (`seen`), and no other is taken
    // before it. (Another one first, and then this one again, emptied its log and its pointer for a session the
    // person never saw.)
    for i in look_order(&s.sources.iter().map(|x| &x.dir).collect::<Vec<_>>(), current.as_ref()) {
        let current_alive = s.sources.iter().any(|x| Some(&x.dir) == current.as_ref() && stays(s.ctl.on, x.seen.map(|t| t.elapsed())));
        let (name, dir, seen_frame) = (s.sources[i].name.clone(), s.sources[i].dir.clone(), s.sources[i].frame);
        // Only JPEG frames are this viewer's: a Sixel frame (for doppel view) has another picture and size.
        let Some(l) = read_live(&dir, true).filter(|l| l.jpeg) else { continue };
        let old = s.shown.as_ref().filter(|(_, d, _)| *d == dir).map(|(_, _, l)| l.clone());
        let wanted = chosen.as_ref() == Some(&dir);
        if chosen.is_some() && !wanted {
            continue;
        }
        if wanted && !takes_chosen(s.ctl.say.release, s.ctl.outstanding.is_some()) {
            continue;
        }
        if old.as_ref() == Some(&l) || (current_alive && !wanted && Some(&dir) != current.as_ref()) {
            continue;
        }
        if old.is_none() && left_behind(l.key() == seen_frame, wanted, quiet, || beating(&dir, l.session) && s.running.contains(&dir)) {
            continue;
        }
        if l.key() == seen_frame && old.as_ref().is_some_and(|o| o.key() != l.key()) {
            continue; // read before and refused (too big, not a JPEG): not read again
        }
        // Another session than the one on screen (or the same folder started again): its pointer, rings and last
        // action belong to the old one.
        let old = old.filter(|o| o.session == l.session);
        let began = s.shown.as_ref().is_none_or(|(_, d, shown)| *d != dir || shown.session != l.session);
        if l.jpeg && old.as_ref().is_none_or(|o| o.key() != l.key()) {
            // Count the frame as shown only once its picture was read: the file may be mid-replace; retry next tick.
            let f = match decode(&s.wic, &dir.join(live_file(l.frame, true))) {
                Decoded::Frame(f) => f,
                Decoded::NotYet => continue,
                Decoded::Refused => {
                    // Not read again, and no news of that session: another one's is taken. Chosen, it is
                    // waited for no more (its picture is not read again either).
                    (s.sources[i].frame, s.sources[i].seen) = (l.key(), None);
                    if wanted {
                        s.chosen = None;
                    }
                    continue;
                }
            };
            // The last picture of all of the desktop stays under those of a part of it (`State::under`).
            let was = s.frame.replace(f);
            match (&old, l.crop) {
                (None, _) | (_, None) => s.under = None,
                (Some(o), Some(_)) if o.crop.is_none() => s.under = was,
                _ => {}
            }
            s.sources[i].frame = l.key();
        }
        // News of it only now, with its picture read: a frame that is announced and cannot be read does not
        // keep the session on screen "alive" while another one shows what it does.
        s.sources[i].seen = Some(now);
        // The log is of the session on screen: it begins anew with another one (only now, when that one's
        // picture is taken: one that is refused leaves the screen and the log as they were).
        let mut late = false;
        if wanted {
            s.chosen = None;
        }
        if began {
            // Only now: while the other session's picture could not be read yet, the one on screen was as it
            // is (its pointer, its last action, whether it is heard from).
            (s.from, s.to, s.ring, s.lock, s.action) = (None, None, None, None, None);
            (s.lost, s.back) = (None, None);
            close_sheet(s, false);
            s.cam.clear(now);
            // The window in front when its picture first comes was there already: it did not come to the
            // front now, and is not gone in on in place of what the agent just did.
            s.front = cam::front(&l.windows).map_or(0, |w| w.id);
            s.log.clear();
            let age = std::fs::metadata(dir.join(AGENT_NAME)).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
            let (started, at) = began_at(age, now);
            logged(&mut s.log, Event::Began { desk: desk(&name, &l).replace(" · ", " "), started }, at);
            // Said in a toast when it opened just now (not one this window comes to late).
            let fresh = started && now.saturating_duration_since(at) < Duration::from_secs(5);
            s.mv.session(true, fresh, now);
            late = !fresh;
        }
        if let Some(a) = &l.action
            && old.as_ref().and_then(|o| o.action.as_ref()).is_none_or(|o| o.n != a.n)
        {
            if let (Some(x), Some(y)) = (a.x, a.y) {
                s.from = s.to.map(|_| pointer_now(s, now)); // the first action: appear there, no glide from a corner
                s.to = Some((x as f64, y as f64));
                s.glide_start = now;
                if !late && (a.kind.contains("click") || a.kind == "set_value") {
                    // When the pointer is there: after its way, or at once where nothing moves.
                    let there = now + if s.from.is_some() && !mv::still() { GLIDE } else { Duration::ZERO };
                    s.ring = Some(((x as f64, y as f64), there));
                    s.lock = Some((a.rect, (x as f64, y as f64), there));
                }
            }
            // What it had done when this window came to its session (one that did not start just now) was
            // some time ago, and when is not known: the pointer is where it went, the status line says it
            // without a time, and it is no row of the log, which begins with this window's coming.
            s.action = Some((a.clone(), (!late).then_some(now)));
            if !late {
                logged(&mut s.log, Event::Did(a.clone()), now);
            }
        }
        // What the desktop could not do: said after the action, and still with those after it.
        if let Some(a) = &l.action {
            for n in a.failed.iter().take(doppel_proto::FAILED_KEPT) {
                failed(&mut s.log, *n);
                if let Some((mine, _)) = s.action.as_mut().filter(|(mine, _)| mine.n == *n && !mine.is_failed()) {
                    mine.failed.insert(0, *n);
                }
            }
        }
        // The camera: what the agent did just now, and the window that came to the front. Not what it had
        // done before this window showed its session: that was some time ago.
        s.cam.set_desk(l.screen_width, l.screen_height, now);
        let unit = s.frame.as_ref().map_or(0.0, |f| unit(hwnd, desk_size(&l, f)));
        if let Some((a, _)) = s.action.as_ref().filter(|(_, t)| *t == Some(now)) {
            let point = a.x.zip(a.y).map(|(x, y)| (x as f64, y as f64));
            let act = match a.kind.as_str() {
                // Typed: where the pointer went last is where it is written, in the control it went to.
                "type" => cam::Act { writing: true, at: s.to, rect: s.lock.filter(|(_, at, _)| Some(*at) == s.to).and_then(|(r, _, _)| r).map(cam::part_of), window: None },
                "set_value" => cam::Act { writing: true, at: point.or(s.to), rect: a.rect.map(cam::part_of), window: None },
                _ => cam::Act { writing: false, at: point, rect: None, window: a.x.zip(a.y).and_then(|p| cam::window_at(&l.windows, p)).map(|w| (w.id, cam::part_of(w.rect))) },
            };
            s.cam.acted(act, unit, now);
        }
        let ahead = cam::front(&l.windows).map(|w| (w.id, cam::part_of(w.rect)));
        if let Some((id, r)) = ahead.filter(|(id, _)| *id != s.front) {
            s.cam.front_changed(id, r, unit, now);
        }
        s.front = ahead.map_or(0, |(id, _)| id);
        s.shown = Some((name, dir, l));
        changed = true;
    }
    changed |= control_tick(s);
    show_shape(s, hwnd);
    // The camera stays where it is while the person is in control or the session is not heard from; what it
    // looks at is asked of the guest as soon as that is another part.
    s.cam.freeze(s.ctl.on || s.lost.is_some(), now);
    s.cam.tick(now);
    if s.shown.as_ref().and_then(|_| s.cam.wanted(now)) != s.asked {
        ask(s, hwnd, now);
    }
    if s.ctl.hold_read.is_none_or(|t| t.elapsed() >= Duration::from_millis(400)) {
        s.ctl.hold_read = Some(now);
        let hold = s.shown.as_ref().and_then(|(_, d, l)| read_hold(d, l.session));
        let of = s.shown.as_ref().map(|(_, d, l)| (d.clone(), l.session));
        changed |= of != s.ctl.hold_of;
        s.ctl.hold_of = of;
        if hold != s.ctl.hold {
            // The agent starts asking for the person: make the taskbar button flash (the window may be behind others).
            let asks = |h: &Option<doppel_proto::Hold>| h.as_ref().is_some_and(|h| !h.person);
            if asks(&hold) && !asks(&s.ctl.hold) {
                // Three times, then the button stays lit until the window comes to the front (FLASHW_TRAY with a count).
                let info = FLASHWINFO { cbSize: std::mem::size_of::<FLASHWINFO>() as u32, hwnd, dwFlags: FLASHW_TRAY, uCount: 3, dwTimeout: 0 };
                let _ = unsafe { FlashWindowEx(&info) };
            }
            // What went wrong before the turn changed is no longer what the line should say (a viewer refused
            // because another was in control went on saying so after that one handed back).
            if !s.ctl.on {
                s.ctl.problem = None;
            }
            s.ctl.hold = hold;
            changed = true;
        }
    }
    let dir = s.shown.as_ref().map(|(_, d, _)| d.clone());
    {
        let mut watched = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
        if *watched != dir {
            *watched = dir.clone();
        }
    }
    if dir.is_some() && (dir != s.agent_dir || now - s.last_beat < Duration::from_millis(40)) {
        let client = dir.as_ref().map(|d| crate::tray::read_small(&d.join(AGENT_NAME))).unwrap_or_default();
        // Among the agents of the sessions running, as the tray gives them: two agents are told apart the same way.
        let clients: Vec<String> = s.running.iter().map(|d| crate::tray::read_small(&d.join(AGENT_NAME))).collect();
        let style = crate::watch_agent::style_among(&client, &clients);
        changed |= style != s.agent;
        s.agent = style;
        s.agent_dir = dir;
    }
    let outlined = s.ctl.left.take_if(|(_, t)| t.elapsed() > OUTLINE_STAYS).is_some() || s.ctl.left.is_some();
    // The bar of a control that just began goes away by itself.
    let bar = control_bar(&s.ctl, now);
    // (What is as it was drawn is kept in every tick, also in one that draws anyway: what goes away in a
    // later tick is seen to go.)
    let bar_changed = std::mem::replace(&mut s.ctl.bar, bar) != bar;
    // The toast is there or gone at once where nothing moves: drawn anew when its time is over.
    let toast = s.mv.toast.filter(|t| now.saturating_duration_since(*t) < TOAST_STAYS).is_some();
    let toast_changed = std::mem::replace(&mut s.toasted, toast) != toast;
    let changed = changed || outlined || bar_changed || toast_changed;
    settle(s, now);
    // What goes on and on, drawn with this timer: the ring that turns and the light that comes and goes
    // while the session is not heard from, the ring from the dot of an agent at work. (The screen that waits
    // for a session is still once its parts have come.)
    let turning = s.lost.is_some() || (!mv::still() && s.shown.is_some() && s.mv.status.get().word == W::Working.s());
    // Once a second, what says how long ago something was: the last action, the session that is heard from
    // again, the one that ended.
    // (Told by the whole seconds each is old, not by where in a second a tick falls: a late tick skips none.)
    // (Each row of the log says its own: the seconds of all of them together change when those of one do.)
    let aged = (
        ages(
            [
                s.action.as_ref().and_then(|(_, t)| *t),
                s.back.filter(|t| t.elapsed() < BACK_SAID + Duration::from_secs(1)),
                s.last.as_ref().filter(|_| s.shown.is_none()).map(|(_, t)| *t),
            ],
            now,
        ),
        s.log.iter().map(|(_, t)| now.saturating_duration_since(*t).as_secs()).sum(),
    );
    let said = std::mem::replace(&mut s.aged, aged) != aged;
    // What was on its way at the last tick and is no more has come to its end: drawn there once, whenever
    // this tick came.
    let moving = in_motion(s, now);
    let ended = s.moved.replace(moving) && !moving;
    changed || turning || said || moving || ended
}

/// How many whole seconds ago each of `times` was at `now`.
fn ages(times: [Option<Instant>; 3], now: Instant) -> [Option<u64>; 3] {
    times.map(|t| t.map(|t| now.saturating_duration_since(t).as_secs()))
}

/// Tell the guest of every session what this window wants to be sent: pictures as large as the picture's
/// room, and of the session on screen only the part the camera looks at (`Camera::wanted`).
fn ask(s: &mut State, hwnd: HWND, now: Instant) {
    let room = layout(client(hwnd), scale(hwnd)).room;
    let shown = s.shown.as_ref().map(|(_, d, _)| d.clone());
    s.asked = shown.as_ref().and_then(|_| s.cam.wanted(now));
    for src in &s.sources {
        let crop = s.asked.filter(|_| Some(&src.dir) == shown.as_ref());
        let v = View { beat: s.beat, viewer: s.viewer, width: (room.right - room.left).max(64) as u32, height: (room.bottom - room.top).max(64) as u32, jpeg: true, crop };
        crate::view::beat_into(&src.dir, true, s.viewer, &encode_view(&v));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_chosen_in_the_tray_is_waited_for_a_while() {
        let s = Duration::from_secs;
        assert!(keeps_chosen(false, false, s(0)) && keeps_chosen(false, false, CHOSEN_WAITS - Duration::from_millis(1)));
        assert!(!keeps_chosen(false, false, CHOSEN_WAITS), "given up: the window follows again");
        assert!(!keeps_chosen(true, false, s(0)), "the person in control here keeps their desktop");
        assert!(!keeps_chosen(false, true, s(0)), "on screen: nothing left to wait for");
    }

    #[test]
    fn a_hand_back_going_out_is_not_dropped_for_a_chosen_session() {
        // ctrl+] was pressed: the hand-back is written next, then answered; the chosen session waits for both.
        assert!(!takes_chosen(true, false) && !takes_chosen(false, true) && !takes_chosen(true, true));
        assert!(takes_chosen(false, false));
        // Waiting, it is kept (not given up before CHOSEN_WAITS) ...
        assert!(keeps_chosen(false, false, Duration::from_millis(500)));
        // ... and the person taking control again is not held up by it: the chosen one is dropped at once.
        assert!(!keeps_chosen(true, false, Duration::ZERO));
    }

    #[test]
    fn an_empty_screen_takes_no_session_whose_server_ended() {
        let alive = |beats: bool, runs: bool| move || beats && runs;
        // A window with nothing on screen and only a session whose server ended (its guest still beats): its last
        // picture is not taken, the screen stays empty.
        assert!(left_behind(true, false, true, alive(true, false)));
        assert!(left_behind(true, false, true, alive(false, true)));
        // Alive, it is taken; chosen in the tray (and running: `tick` drops one that is not), too.
        assert!(!left_behind(true, false, true, alive(true, true)));
        assert!(!left_behind(true, true, false, alive(false, false)));
        // Not quiet: another session's old picture is not news, alive or not; a new picture is.
        assert!(left_behind(true, false, false, alive(true, true)));
        assert!(!left_behind(false, false, false, alive(false, false)));
        // Not asked whether it is alive unless the screen is empty.
        assert!(left_behind(true, false, false, || unreachable!()));
        // The session on screen whose server ended is not asked this at all: it stays, said to be not heard from.
        assert!(hearing(None, false, Instant::now()).0.is_some());
    }

    #[test]
    fn the_session_in_control_is_not_left_for_news() {
        let s = Duration::from_secs;
        assert!(stays(false, Some(s(4))) && !stays(false, Some(s(5))) && !stays(false, None));
        // In control of a desktop that shows nothing new (the person reads a page): kept, whatever another shows.
        assert!(stays(true, Some(s(60))) && stays(true, None));
    }

    #[test]
    fn what_says_how_long_ago_is_drawn_anew_with_each_whole_second() {
        let t = Instant::now();
        let at = |ms| ages([Some(t), None, None], t + Duration::from_millis(ms));
        // Two ticks in one second say the same; a tick that comes late, a second on, says another.
        assert_eq!(at(1001), at(1034));
        assert_ne!(at(2998), at(3051));
        assert_eq!(at(3051)[0], Some(3));
    }

    #[test]
    fn a_session_is_lost_while_its_guest_does_not_beat() {
        let (t0, t1) = (Instant::now(), Instant::now() + Duration::from_secs(3));
        // Heard from all along: nothing to say.
        assert_eq!(hearing(None, true, t1), (None, false));
        // It stops beating: lost since then, and still since then while it stays silent.
        assert_eq!(hearing(None, false, t0), (Some(t0), false));
        assert_eq!(hearing(Some(t0), false, t1), (Some(t0), false));
        // It beats again: back, once.
        assert_eq!(hearing(Some(t0), true, t1), (None, true));
    }
}
