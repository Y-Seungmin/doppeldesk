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

/// Whether the session on screen is heard from: its guest beats (`beats`) and it runs (`runs`: in `State::running`; a
/// Sandbox's guest goes on beating when only the host's server ended). Not heard from, it stays with its last
/// picture, said to be disconnected, and no new picture of it is taken.
fn heard(beats: bool, runs: bool) -> bool {
    beats && runs
}

/// The folders of the sessions found that run (`tray::running`: what the tray lists, a hidden desktop's and a
/// Sandbox's alike). Made with each beat, the only place this window looks at processes (`State::running`).
fn running_of(sources: &[Source]) -> Vec<PathBuf> {
    sources.iter().filter(|x| crate::tray::running(&x.name, &x.dir)).map(|x| x.dir.clone()).collect()
}

/// Whether a session not on screen (another folder than the one shown, or the same one started again) comes on
/// screen in this look: the one way a session does. Never one that does not run (`runs`: in `State::running`); then
/// while the one on screen is not kept (`kept`: `stays`), with a picture not read before (`news`), or on an empty
/// screen (`quiet`) when its guest beats (`beats`: looked at only then). The session on screen does not come this
/// way: when its server ends, its last picture stays, said to be not heard from (`hearing`).
fn comes_on(runs: bool, kept: bool, news: bool, quiet: bool, beats: impl FnOnce() -> bool) -> bool {
    runs && !kept && (news || (quiet && beats()))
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
        s.running = running_of(&s.sources);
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
            let (lost, back) = hearing(s.lost, heard(beating(d, l.session), s.running.contains(d)), now);
            changed |= lost != s.lost;
            s.lost = lost;
            if back {
                s.back = Some(now);
            }
        }
        quiet = !s.ctl.on && s.shown.as_ref().is_none_or(|(_, d, l)| !s.sources.iter().any(|x| x.dir == *d) || !heard(beating(d, l.session), s.running.contains(d)));
        if quiet {
            s.sources.sort_by_key(|x| asking(&x.dir));
        }
        ask(s, hwnd, now);
    }
    // Stay on the session shown while it is alive; otherwise take whichever has news.
    let current = s.shown.as_ref().map(|(_, d, _)| d.clone());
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
        if old.as_ref() == Some(&l) {
            continue;
        }
        // Another session than the one on screen (or the same folder started again): it comes on screen only this way.
        let began = s.shown.as_ref().is_none_or(|(_, d, shown)| *d != dir || shown.session != l.session);
        let kept = current_alive && Some(&dir) != current.as_ref();
        if began && !comes_on(s.running.contains(&dir), kept, l.key() != seen_frame, quiet, || beating(&dir, l.session)) {
            continue;
        }
        if !began && !s.running.contains(&dir) {
            continue; // the session on screen whose server ended: its last picture stays (`heard`)
        }
        if l.key() == seen_frame && old.as_ref().is_some_and(|o| o.key() != l.key()) {
            continue; // read before and refused (too big, not a JPEG): not read again
        }
        // Its pointer, rings and last action belong to the old one.
        let old = old.filter(|o| o.session == l.session);
        if l.jpeg && old.as_ref().is_none_or(|o| o.key() != l.key()) {
            // Count the frame as shown only once its picture was read: the file may be mid-replace; retry next tick.
            let f = match decode(&s.wic, &dir.join(live_file(l.frame, true))) {
                Decoded::Frame(f) => f,
                Decoded::NotYet => continue,
                Decoded::Refused => {
                    // Not read again, and no news of that session: another one's is taken.
                    (s.sources[i].frame, s.sources[i].seen) = (l.key(), None);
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
    fn a_session_comes_on_screen_only_while_it_runs() {
        let beats = || true;
        // The review's case: A on screen went away (the screen is empty); B, a Sandbox whose server ended, left a
        // picture not read before (its guest may still beat): not taken. Running, it is.
        assert!(!comes_on(false, false, true, true, beats));
        assert!(comes_on(true, false, true, true, beats));
        // Not running: not by news either.
        assert!(!comes_on(false, false, true, false, beats));
        // Running: an old picture only on an empty screen while its guest beats (asked only then); news unless the
        // one on screen is kept.
        assert!(comes_on(true, false, false, true, beats) && !comes_on(true, false, false, true, || false));
        assert!(!comes_on(true, false, false, false, || unreachable!()));
        assert!(!comes_on(true, true, true, false, beats));
        // The session on screen does not come this way: when its server ends, its last picture stays, said to be
        // not heard from.
        assert!(hearing(None, false, Instant::now()).0.is_some());
    }

    /// A session's folders under `local` as a doppel server leaves them: a mailbox with its view file, `ready.json` and
    /// a beat just written; a Sandbox's `server.pid` beside it, a hidden desktop's folder named by its server. `server`:
    /// this test's own pid runs as a doppel*.exe; one of a program that ended does not.
    fn session_at(local: &std::path::Path, sandbox: bool, server: u32) -> PathBuf {
        let mailbox = if sandbox { local.join("sandbox").join("mailbox") } else { local.join("hidden").join(server.to_string()).join("mailbox") };
        std::fs::create_dir_all(&mailbox).unwrap();
        for name in [doppel_proto::VIEW_NAME, doppel_proto::READY_NAME, doppel_proto::GUEST_ALIVE_NAME] {
            std::fs::write(mailbox.join(name), "{}").unwrap();
        }
        if sandbox {
            std::fs::write(local.join("sandbox").join(doppel_proto::SERVER_PID_NAME), server.to_string()).unwrap();
        }
        mailbox
    }

    fn ended_pid() -> u32 {
        let mut child = std::process::Command::new("cmd").args(["/c", "exit"]).spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        pid
    }

    #[test]
    fn sessions_that_run_are_told_alike_for_both_backends() {
        let local = std::env::temp_dir().join(format!("doppel-running-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&local);
        let mailbox = session_at(&local, true, ended_pid());
        let mut sources = Vec::new();
        refresh(&mut sources, &local, true);
        // A Sandbox whose server ended, its last picture still there: not running.
        assert!(running_of(&sources).is_empty());
        // Its server running (this test is a doppel*.exe): running.
        std::fs::write(local.join("sandbox").join(doppel_proto::SERVER_PID_NAME), std::process::id().to_string()).unwrap();
        assert_eq!(running_of(&sources), vec![mailbox.clone()]);
        // A hidden desktop's session is told running by the same check as a Sandbox's.
        let (hidden, gone) = (session_at(&local, false, std::process::id()), session_at(&local, false, ended_pid()));
        refresh(&mut sources, &local, true);
        let running = running_of(&sources);
        assert!(running.contains(&hidden) && running.contains(&mailbox) && !running.contains(&gone), "{running:?}");
        let _ = std::fs::remove_dir_all(&local);
    }

    #[test]
    fn the_session_on_screen_is_disconnected_when_only_its_server_ended() {
        let local = std::env::temp_dir().join(format!("doppel-heard-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&local);
        // A Sandbox on screen: its guest goes on beating (session 7), its host's `doppel mcp` ended.
        let mailbox = session_at(&local, true, ended_pid());
        std::fs::write(mailbox.join(doppel_proto::GUEST_ALIVE_NAME), r#"{"session":7}"#).unwrap();
        let mut sources = Vec::new();
        refresh(&mut sources, &local, true);
        assert!(beating(&mailbox, 7));
        assert!(!heard(beating(&mailbox, 7), running_of(&sources).contains(&mailbox)), "said to be disconnected, no new picture taken");
        let name = sources.iter().find(|x| x.dir == mailbox).unwrap().name.clone();
        let server_runs = || crate::tray::Server::open(&name, &mailbox).is_some_and(|s| s.runs());
        assert!(!server_runs(), "control of it ends (`ctl::back_to_watching`)");
        // Its server running: heard from.
        std::fs::write(local.join("sandbox").join(doppel_proto::SERVER_PID_NAME), std::process::id().to_string()).unwrap();
        assert!(heard(beating(&mailbox, 7), running_of(&sources).contains(&mailbox)));
        assert!(server_runs());
        // Its guest's beat 20 s late, its server running: not among those that run, but control of it is not ended
        // for that (input that gets no answer ends it).
        let beat = std::fs::File::options().write(true).open(mailbox.join(doppel_proto::GUEST_ALIVE_NAME)).unwrap();
        beat.set_modified(std::time::SystemTime::now() - Duration::from_secs(20)).unwrap();
        drop(beat);
        assert!(!running_of(&sources).contains(&mailbox) && server_runs());
        // Its guest silent, server or not: not heard from (as before).
        assert!(!heard(beating(&mailbox, 8), true));
        let _ = std::fs::remove_dir_all(&local);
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
