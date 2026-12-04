//! Runs inside Windows Sandbox (started by the .wsb logon command), or on the hidden desktop the host creates on
//! Windows Home (`--hidden`). Reads `inbox.json` in place, writes `res-<seq>.json` through a temp file + rename.
//! See `doppel-proto` for why. Built into doppel.exe (`run`), not a program of its own.
//!
//! Usage: doppel guest [mailbox dir] [--hidden], or doppel.exe copied as doppel-guest.exe [mailbox dir] [--hidden]
//! (default C:\agent\mailbox). `--hidden` never uses SendInput or SetCursorPos, which would act on the user's own
//! desktop.

mod capture;
mod caret;
mod changes;
mod effects;
mod clipboard;
mod hidden_input;
mod input;
mod input_log;
mod launch;
mod refs;
mod live;
mod hold;
mod sixel;
mod ui_tree;
mod window_ctl;
mod windows_list;

use std::fs::{self, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use doppel_proto::{
    Action, CTL_ACK_NAME, CTL_NAME, ControlAck, INBOX_NAME, Inbox, READY_NAME, Request, Response, decode_control,
    decode_inbox, response_name,
};

/// Whose turn it is when not the agent's, as last published in `guest-alive.json` (the beat thread repeats it).
static HOLD: std::sync::Mutex<Option<doppel_proto::Hold>> = std::sync::Mutex::new(None);

/// The beat thread and the main loop both write `guest-alive.json`: under this one lock from reading the state to
/// the file being in place, so an older state is never written over a newer one.
fn beat(dir: &Path, session: u64) {
    let hold = HOLD.lock().unwrap_or_else(|e| e.into_inner());
    put(dir, doppel_proto::GUEST_ALIVE_NAME, &serde_json::to_value(doppel_proto::Alive { session, hold: hold.clone() }).unwrap_or_default());
}

/// Tell the tray and the viewers at once when the turn changes (they would see it up to a beat late otherwise).
fn publish(dir: &Path, session: u64, turns: &hold::Turns) {
    live::held(turns.holder().0 != 0);
    let now = turns.info();
    let mut last = HOLD.lock().unwrap_or_else(|e| e.into_inner());
    if *last != now {
        *last = now;
        put(dir, doppel_proto::GUEST_ALIVE_NAME, &serde_json::to_value(doppel_proto::Alive { session, hold: last.clone() }).unwrap_or_default());
    }
}

/// The windows as they were when the first turn of the person's began that the agent has not been told of yet.
static TOLD_FROM: std::sync::Mutex<Option<changes::Snap>> = std::sync::Mutex::new(None);

/// The turn changed. Refs from before a person's control are void; when the agent may act again, it gets a note
/// with what changed meanwhile.
fn turn_changed(turns: &mut hold::Turns, before: &mut Option<changes::Snap>, change: hold::Change) {
    if change.control_ended {
        refs::void_all();
    }
    if let Some(back) = change.back {
        // While the agent has not had the last note, what changed is counted from the start of the first turn it
        // has not been told of, and the note is added to (`Turns::tell`), not replaced.
        let mut told = TOLD_FROM.lock().unwrap_or_else(|e| e.into_inner());
        if turns.note().is_none() {
            *told = None;
        }
        let from = told.take().or(before.take());
        let changed = from.as_ref().map(|b| changes::diff(b, &changes::snap())).unwrap_or_default();
        turns.tell(back, &changed);
        *told = from;
    }
    if turns.info().is_none() {
        *before = None; // the agent's turn: the next person's turn is compared with the windows as they are then
    }
}

/// What a request that could not start in time is told; nothing of it ran.
const EXPIRED: &str = "expired before it could run (the agent desktop was busy); nothing was done";

/// One request of the agent's: hand_off is answered whatever the turn, the rest only when it is the agent's.
fn agent(dir: &Path, req: Request, hidden: bool, turns: &mut hold::Turns, before: &mut Option<changes::Snap>) -> Response {
    let now = doppel_proto::now_ms();
    if let Action::HandOff { reason, cancel, stop } = &req.action {
        let closing = *stop && turns.close();
        if *cancel {
            let change = turns.cancel(now);
            turn_changed(turns, before, change);
        } else if let Some(r) = reason {
            // The host made it plain already; a reason is shown to a person, so it is not taken on trust.
            turns.ask(&doppel_proto::plain(r, doppel_proto::REASON_MAX), now);
            before.get_or_insert_with(changes::snap);
        }
        let mut res = Response { seq: req.seq, ok: true, ..Default::default() };
        let info = turns.info();
        let state = match &info {
            Some(h) if h.person => "person",
            Some(_) => "asked",
            None => "agent",
        };
        res.data.insert("state".into(), state.into());
        if closing {
            res.data.insert("closing".into(), true.into());
        }
        if let Some(h) = info {
            res.data.insert("since_s".into(), (now.saturating_sub(h.since_ms) / 1000).into());
            if let Some(r) = h.reason {
                res.data.insert("reason".into(), r.into());
            }
        }
        if let Some(n) = turns.note() {
            res.data.insert("person".into(), n.into());
        }
        return res;
    }
    if let Some(why) = turns.refusal(now) {
        return Response { seq: req.seq, ok: false, error: Some(why), ..Default::default() };
    }
    let acting = hold::acts(&req.action);
    let mut res = handle(dir, req.seq, req.action, hidden, req.expires_ms);
    if let Some(n) = turns.note() {
        res.data.insert("person".into(), n.into());
    }
    // The desktop took the request up (it ran, failed part of the way, or was turned down, such as a void ref): the
    // agent has had the note with the reply to an action. One that expired before anything ran does not count.
    if acting && res.error.as_deref() != Some(EXPIRED) {
        turns.acted();
    }
    res
}

const FILE_SHARE_READ_WRITE_DELETE: u32 = 0x1 | 0x2 | 0x4;

/// Running on the hidden desktop (`--hidden`), for code far from `main` that behaves differently there.
pub static HIDDEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// This run's session id (`Live::session`); viewer input is run only when it names this one.
pub static SESSION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The guest, with its own arguments (`args`: those after `doppel guest`, or after doppel-guest.exe).
pub fn run(args: &[String]) {
    // No console window: it would sit on the agent's desktop and cover the apps it works with, and the apps it starts
    // would share it. doppel.exe is a console program: the one the Sandbox's logon command gives it is let go of at
    // once (the hidden desktop starts it with none).
    let _ = unsafe { windows::Win32::System::Console::FreeConsole() };
    // Physical pixels for capture and clicks, and COM for WIC.
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    let hidden = args.iter().any(|a| a == "--hidden");
    HIDDEN.store(hidden, std::sync::atomic::Ordering::Relaxed);
    let session = doppel_proto::fresh_id();
    SESSION.store(session, std::sync::atomic::Ordering::Relaxed);
    let dir = args.iter().find(|a| !a.starts_with("--")).map(PathBuf::from);
    let dir = dir.unwrap_or_else(|| PathBuf::from(r"C:\agent\mailbox"));
    let ready = serde_json::json!({ "version": env!("CARGO_PKG_VERSION"), "user": std::env::var("USERNAME").ok(), "hidden": hidden });
    put(&dir, READY_NAME, &ready);
    let inbox = dir.join(INBOX_NAME);
    let mut done = 0u64;
    let ctl = dir.join(CTL_NAME);
    {
        let dir = dir.clone();
        std::thread::spawn(move || live::run(dir, hidden));
    }
    {
        let dir = dir.clone();
        std::thread::spawn(move || {
            loop {
                beat(&dir, session);
                std::thread::sleep(doppel_proto::GUEST_BEAT);
            }
        });
    }
    // A reply (and a viewer ack) whose file could not be written yet. The request is done (`done` moved on), so it is
    // not run again; only posting is retried, until it works or the host moves on to a newer request.
    let mut unsent: Option<Response> = None;
    let mut unsent_ack: Option<ControlAck> = None;
    // A batch that was read and could not be blanked in `ctl.json` yet (its bytes): tried again every round.
    let mut unwiped: Option<Vec<u8>> = None;
    // Whose turn it is, and the windows as they were when it stopped being the agent's.
    let mut turns = hold::Turns::default();
    let mut before: Option<changes::Snap> = None;
    // The control (viewer and token) the drag being passed on was begun under: it is not gone on with under another.
    let mut pulled_under = (0u64, 0u64);
    loop {
        if let Some(res) = unsent.take()
            && !put(&dir, &response_name(res.seq), &serde_json::to_value(&res).unwrap_or_default())
        {
            unsent = Some(res);
        }
        if let Some(ack) = unsent_ack.take()
            && !put(&dir, CTL_ACK_NAME, &serde_json::to_value(&ack).unwrap_or_default())
        {
            unsent_ack = Some(ack);
        }
        // The person's batches are read before the agent's request: a control asked for (Ctrl+]) while the agent's
        // last request ran is given before the agent's next one runs, and a step of a type_text or batch that comes
        // after it is refused.
        // A batch that could not be blanked: again, unless the viewer has written another one over it meanwhile
        // (that one is read below like any other).
        if unwiped.as_ref().is_some_and(|old| wipe(&ctl, old)) {
            unwiped = None;
        }
        // Input from the person at the viewer. Only plain input is run; replies would have nowhere to go.
        let batch = read_shared(&ctl).and_then(|raw| decode_control(&raw, 0).map(|c| (raw, c))).filter(|(_, c)| new_batch(&ctl_done(), c.viewer, c.seq));
        if let Some((raw, c)) = batch {
            // What the person typed is in that file as plain text: it is blanked as soon as it was read (the viewer
            // writes its next batch only after the answer to this one).
            unwiped = (!wipe(&ctl, &raw)).then_some(raw);
            let now = doppel_proto::now_ms();
            // Nothing of a batch is applied when it is for another session, when its viewer has given up on it (a
            // hold applied then would stop the agent for a person who was told it did not work), or when the turn
            // does not let it (`Turns::admit`: input only from the viewer in control, with its token).
            let mut error = if c.session != session {
                Some("that input was meant for an earlier session; nothing was run".to_string())
            } else if c.expires_ms != 0 && now > c.expires_ms {
                Some("the viewer had already given up on it (the agent desktop was busy); nothing was run".to_string())
            } else {
                let b = hold::Batch { viewer: c.viewer, token: c.token, hold: c.hold, input: !c.actions.is_empty() };
                match turns.admit(&b, now) {
                    Ok(started) => {
                        if started {
                            before.get_or_insert_with(changes::snap);
                        }
                        None
                    }
                    Err(e) => Some(e),
                }
            };
            let refused = error.is_some();
            if !refused {
                let expires_ms = c.expires_ms;
                if pulled_under != (c.viewer, c.token) {
                    hidden_input::forget_pull();
                    pulled_under = (c.viewer, c.token);
                }
                error = run_inputs(c.actions, |a| {
                    if expires_ms != 0 && doppel_proto::now_ms() > expires_ms {
                        Some("the viewer had already given up on it (the agent desktop was busy)".to_string())
                    } else if viewer_may(&a) {
                        // Of a drag that is passed on while it is made, its begin and its end are recorded.
                        // A question about what is under the pointer is no input: it changes nothing on the
                        // desktop, is not recorded, and ends no drag.
                        let asks = matches!(a, Action::Hover { .. });
                        let step = matches!(a, Action::DragLive { part: doppel_proto::DragPart::Move, .. });
                        let what = (input_log::on() && !step && !asks).then(|| input_log::describe(&a));
                        hidden_input::forget_part();
                        if !matches!(a, Action::DragLive { .. } | Action::Hover { .. }) {
                            hidden_input::forget_pull();
                        }
                        let error = handle(&dir, 0, a, hidden, 0).error;
                        // After each one, not after the batch: a click followed by ten chords is seen after the click.
                        if !asks {
                            live::input_ran();
                        }
                        if let Some(what) = what {
                            input_log::line(&dir, &format!("{what} part={} -> {}", hidden_input::last_part(), input_log::outcome(error.as_deref())));
                        }
                        error
                    } else {
                        Some("only clicks, drags, typing, keys, scrolling and bringing a window back can come from the viewer".to_string())
                    }
                });
            }
            // The hand-back is the person's word, not input: it counts also after an input before it failed.
            // With the token of its control it ends that control; with none it is "done" from a viewer not in control.
            if !refused && c.release {
                let now = doppel_proto::now_ms();
                let change = if c.token != 0 { turns.release(c.viewer, now) } else { turns.answer(now) };
                turn_changed(&mut turns, &mut before, change);
            }
            publish(&dir, session, &turns);
            if error.is_some() {
                // Not the error's words: they quote window titles and keys.
                input_log::line(&dir, &format!("batch of viewer {:x} answered with an error", c.viewer));
            }
            ran_batch(&mut ctl_done(), c.viewer, c.seq);
            let (holder, token) = turns.holder();
            let ack = ControlAck { seq: c.seq, error, viewer: c.viewer, holder, token, held: hidden_input::take_held(), over: hidden_input::take_over(), hovers: true };
            unsent_ack = (!put(&dir, CTL_ACK_NAME, &serde_json::to_value(&ack).unwrap_or_default())).then_some(ack);
        }
        // Whether a viewer in control fell silent is judged right after its batches were read (just above), and
        // only from the time the guest was listening (`Turns::tick`): a hold that waited in ctl.json while this
        // loop was busy keeps the control.
        let change = turns.tick(doppel_proto::now_ms());
        turn_changed(&mut turns, &mut before, change);
        publish(&dir, session, &turns);
        if let Some(raw) = read_shared(&inbox) {
            let reply = match decode_inbox(&raw, done) {
                Inbox::Idle => None,
                Inbox::New(req) => {
                    unsent = None; // the host gave up waiting for that reply and sent this request
                    if req.expires_ms != 0 && doppel_proto::now_ms() > req.expires_ms {
                        // The host has stopped waiting and told its caller it timed out: doing it now would surprise.
                        Some(Response { seq: req.seq, ok: false, error: Some(EXPIRED.to_string()), ..Default::default() })
                    } else {
                        Some(agent(&dir, req, hidden, &mut turns, &mut before))
                    }
                }
                Inbox::Bad { seq, error } => Some(Response { seq, ok: false, error: Some(error), ..Default::default() }),
            };
            // The turn as the reply leaves it is out before the reply is: whoever reads both sees them agree.
            publish(&dir, session, &turns);
            if let Some(res) = reply {
                done = res.seq;
                if !put(&dir, &response_name(res.seq), &serde_json::to_value(&res).unwrap_or_default()) {
                    unsent = Some(res);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// What a viewer may send for the person in control: input, and bringing back a minimized window it names by
/// handle (the agent desktop has no taskbar to do it from). No other window action, and none by title alone.
fn viewer_may(a: &Action) -> bool {
    matches!(
        a,
        Action::Click { .. }
            | Action::Drag { .. }
            | Action::DragLive { .. }
            | Action::Hover { .. }
            | Action::TypeText { .. }
            | Action::Key { .. }
            | Action::Scroll { .. }
            | Action::Window { op: doppel_proto::WindowOp::Restore, hwnd: Some(_), .. }
    )
}

/// What became of one input of a viewer's batch.
#[derive(Debug, PartialEq)]
enum Ran {
    Done,
    /// It found nothing to act on, and nothing was done: a click, drag or wheel where no window is (a person
    /// clicks the empty desktop all the time; found in the first test together, 2026-11-27: it threw them out
    /// of control), or the button of a window that is gone or not minimized any more.
    Missed,
    Failed(String),
}

fn viewer_ran(error: Option<String>) -> Ran {
    match error {
        None => Ran::Done,
        Some(e) if e.starts_with("no window at ") || e.starts_with(windows_list::NOTHING_DONE) => Ran::Missed,
        Some(e) => Ran::Failed(e),
    }
}

/// Run a viewer's inputs in order (`run` gives each one's failure, if it failed) and stop at the first that did
/// not do what was meant: keys or clicks after it would land somewhere the person did not expect. A failure is
/// the batch's error, which ends the person's control at the viewer. A miss is no error (the control stays),
/// but what came after it in the batch is not run either: typed after a click on a window that was gone, it
/// would go to another window.
fn run_inputs(actions: Vec<Action>, mut run: impl FnMut(Action) -> Option<String>) -> Option<String> {
    let total = actions.len();
    for (i, a) in actions.into_iter().enumerate() {
        match viewer_ran(run(a)) {
            Ran::Done => {}
            Ran::Missed => return None,
            Ran::Failed(e) => return Some(format!("input {} of {total} failed, the rest skipped: {e}", i + 1)),
        }
    }
    None
}

/// Whether a viewer's batch is one the guest has not run yet.
fn new_batch(done: &[(u64, u64)], viewer: u64, seq: u64) -> bool {
    done.iter().find(|d| d.0 == viewer).is_none_or(|d| seq > d.1)
}

/// The last batch run of each viewer (its id, its batch number): the numbers are each viewer's own. Here and not
/// in the loop, so that a wait of the agent's can look at it (`control_asked`).
static CTL_DONE: std::sync::Mutex<Vec<(u64, u64)>> = std::sync::Mutex::new(Vec::new());

fn ctl_done() -> std::sync::MutexGuard<'static, Vec<(u64, u64)>> {
    CTL_DONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// A person asks for control of this session at a viewer, in a batch the loop has not run yet and its viewer still
/// waits for. A wait of the agent's (wait_for: the screen still, a window's first picture) stops for it: the loop
/// takes up the person's batches only between the agent's requests, and a viewer gives up after 3 s.
pub(crate) fn control_asked(dir: &Path) -> bool {
    read_shared(&dir.join(CTL_NAME))
        .is_some_and(|raw| asks_control(&raw, SESSION.load(std::sync::atomic::Ordering::Relaxed), &ctl_done(), doppel_proto::now_ms()))
}

/// `control_asked`, of `raw` as read from `ctl.json`. Only a hold with no token and no input: any other batch of a
/// viewer not in control is refused when it is read (`Turns::admit`), and while the agent's request runs nobody is.
fn asks_control(raw: &[u8], session: u64, done: &[(u64, u64)], now: u64) -> bool {
    decode_control(raw, 0).is_some_and(|c| {
        c.hold && c.token == 0 && c.actions.is_empty() && c.session == session && (c.expires_ms == 0 || now <= c.expires_ms) && new_batch(done, c.viewer, c.seq)
    })
}

/// How many viewers' batch numbers are remembered (the least recent is forgotten first).
const CTL_VIEWERS: usize = 32;

fn ran_batch(done: &mut Vec<(u64, u64)>, viewer: u64, seq: u64) {
    done.retain(|d| d.0 != viewer);
    done.push((viewer, seq));
    if done.len() > CTL_VIEWERS {
        done.remove(0);
    }
}

/// Blank `ctl.json` in place (it is never replaced: see doppel-proto) if it still holds the batch `read` (its
/// bytes as they were read). True when nothing of that batch is left in the file: it was blanked, or a viewer has
/// written another batch over it, which is left alone. False: it could not be done now, try again.
fn wipe(path: &Path, read: &[u8]) -> bool {
    use std::io::{Seek, SeekFrom, Write};
    let Ok(mut f) = OpenOptions::new().read(true).write(true).share_mode(FILE_SHARE_READ_WRITE_DELETE).open(path) else { return false };
    // A file that is bigger than any batch no longer holds the batch read: left alone.
    let now = match doppel_proto::read_capped_from(&mut f, doppel_proto::SMALL_MAX) {
        Ok(now) => now,
        Err(e) => return e.kind() == std::io::ErrorKind::InvalidData,
    };
    if now != read {
        return true;
    }
    f.seek(SeekFrom::Start(0)).is_ok() && f.write_all(&vec![b' '; now.len().max(doppel_proto::INBOX_LEN)]).is_ok()
}

/// `second` (the second press of a person's double click) is a viewer's word: input from viewers is handled with
/// `seq` 0. In a request of the agent's it means nothing, and the click is a whole one.
fn from_viewer(seq: u64, second: bool) -> bool {
    second && seq == 0
}

fn clipboard_reply(res: &mut Response, text: Option<String>) {
    let prefix = text.map(|text| {
        res.data.insert("chars".into(), text.chars().count().into());
        text.chars().take(clipboard::MAX_GET_CHARS).collect::<String>()
    });
    res.data.insert("text".into(), prefix.into());
}

fn handle(dir: &Path, seq: u64, action: Action, hidden: bool, expires_ms: u64) -> Response {
    let mut res = Response { seq, ok: true, ..Default::default() };
    // For the agent's input: what it changed (windows opened, closed, renamed, the front one), so it need not look
    // again. A click, key or launch may take a moment to show its window; look a little longer for those.
    let wait = match &action {
        Action::Launch { .. } => Some(Duration::from_millis(1000)),
        // Clicks, keys and typing get the graded effect instead (effects.rs).
        Action::Click { .. } | Action::ClickRef { .. } | Action::Key { .. } | Action::TypeText { .. } => None,
        Action::Scroll { .. } | Action::Drag { .. } | Action::SetValue { .. } | Action::Window { .. } => {
            Some(Duration::ZERO)
        }
        _ => None,
    }
    .filter(|_| seq != 0); // not for input from the person at the viewer
    let before = wait.map(|_| changes::snap());
    let effect_before = (seq != 0 && effects::applies(&action)).then(|| effects::before(&action, hidden));
    // The look before can be slow (a window that is slow to draw, a slow UI Automation provider): if the host has
    // stopped waiting meanwhile, acting now would surprise; do nothing, as for a request that expired in the inbox.
    if expires_ms != 0 && doppel_proto::now_ms() > expires_ms {
        res.ok = false;
        res.error = Some(EXPIRED.into());
        return res;
    }
    // What the agent does is shown to whoever watches. What the person does at a viewer (seq 0) is not noted at all:
    // the note goes into live.json and the viewers' status lines, and it may be a password.
    // It is noted before it is made (a viewer's pointer goes there with it); one that then cannot be done is
    // told as failed (`failed_since`, below).
    let noted = live::noted();
    match &action {
        _ if seq == 0 => {}
        Action::Click { x, y, button, double, .. } => {
            let kind = match (button, double) {
                (doppel_proto::Button::Right, _) => "right_click",
                (_, true) => "double_click",
                _ => "click",
            };
            live::note(kind, Some((*x, *y)), "");
        }
        // Never what is typed (it may be a password, and nothing tells): only that something was typed.
        Action::TypeText { .. } => live::note("type", None, ""),
        Action::Key { keys } => live::note("key", None, keys),
        Action::Scroll { x, y, dy } => live::note("scroll", Some((*x, *y)), if *dy > 0 { "down" } else { "up" }),
        Action::Drag { to_x, to_y, .. } => live::note("drag", Some((*to_x, *to_y)), ""),
        Action::Launch { command, .. } => live::note("launch", None, command),
        Action::Window { window, op, .. } => live::note("window", None, &format!("{window}\u{1f}{}", op.name())),
        _ => {} // ClickRef and SetValue note themselves, with the control's place and name
    }
    let outcome: Result<(), String> = match action {
        // hand_off is answered before this (see `agent`); a viewer cannot send one.
        Action::Ping | Action::HandOff { .. } => Ok(()),
        Action::Screenshot { scale, quality, region, window } => {
            let name = doppel_proto::shot_name(seq);
            let tmp = dir.join(format!(".tmp-{name}"));
            capture::crop_for(region, window.as_deref())
                .and_then(|crop| {
                    if let Some(c) = &crop {
                        res.data.insert("region".into(), c.rect.to_vec().into());
                        if let Some(asked) = c.asked {
                            res.data.insert("asked".into(), asked.to_vec().into());
                        }
                    }
                    capture::screenshot_jpeg(&tmp, scale.unwrap_or(1.0).clamp(0.1, 1.0), quality.unwrap_or(80), hidden, crop.map(|c| c.rect))
                        .map_err(|e| e.to_string())
                })
                .and_then(|shot| {
                    fs::rename(&tmp, dir.join(&name)).map_err(|e| e.to_string())?;
                    let d = &mut res.data;
                    d.insert("file".into(), name.into());
                    d.insert("width".into(), shot.width.into());
                    d.insert("height".into(), shot.height.into());
                    d.insert("source".into(), vec![shot.source.0, shot.source.1].into());
                    d.insert("bytes".into(), shot.bytes.into());
                    d.insert("t_capture_ms".into(), (shot.t_capture_ms as u64).into());
                    d.insert("t_encode_ms".into(), (shot.t_encode_ms as u64).into());
                    Ok(())
                })
        }
        Action::Click { x, y, button, double, second } if hidden => hidden_input::click(x, y, button, double, from_viewer(seq, second)).map(|note| {
            if let Some(n) = note {
                res.data.insert("note".into(), n.into());
            }
        }),
        Action::TypeText { text } if hidden => hidden_input::type_text(&text),
        Action::Key { keys } if hidden => hidden_input::key(&keys),
        Action::Scroll { x, y, dy } if hidden => hidden_input::scroll(x, y, dy),
        Action::Drag { from_x, from_y, to_x, to_y, button } if hidden => hidden_input::drag((from_x, from_y), (to_x, to_y), button),
        // A person's, from a viewer (`seq` 0): the agent has `drag`.
        Action::DragLive { .. } if seq != 0 => Err("drag_live comes from a viewer only; use drag".to_string()),
        Action::DragLive { from_x, from_y, to_x, to_y, part } if hidden => hidden_input::drag_live((from_x, from_y), (to_x, to_y), part),
        // With real input the system moves the window itself while the button is held: the whole drag at its end.
        Action::DragLive { from_x, from_y, to_x, to_y, part: doppel_proto::DragPart::End } => {
            input::drag((from_x, from_y), (to_x, to_y), doppel_proto::Button::Left).map_err(|e| e.to_string())
        }
        Action::DragLive { .. } => Ok(()),
        Action::Hover { .. } if seq != 0 => Err("hover comes from a viewer only".to_string()),
        // With real input the pointer in the picture is the system's own, with its own shape.
        Action::Hover { x, y } => {
            if hidden {
                hidden_input::hover(x, y);
            }
            Ok(())
        }
        Action::Click { x, y, button, double, .. } => {
            // Real input (the second press of a viewer's double click is one more click: the system pairs them): Windows drops the click itself when a modal window holds the input; say so instead of "clicked".
            // Not WindowFromPoint: it passes over disabled windows, which are exactly the ones blocked by a modal.
            // A disabled control there hands the click to its window, as with real input: say so.
            // The note is worked out before the click: a button that disables itself when pressed has done its work.
            match hidden_input::window_at(x, y).and_then(windows_list::click_blocked) {
                Some(why) => Err(why),
                None => {
                    let note = hidden_input::disabled_note(x, y);
                    input::click(x, y, button, double).map_err(|e| e.to_string()).map(|_| {
                        if let Some(n) = note {
                            res.data.insert("note".into(), n.into());
                        }
                    })
                }
            }
        }
        Action::TypeText { text } => input::type_text(&text),
        Action::Key { keys } => input::key(&keys),
        Action::Scroll { x, y, dy } => input::scroll(x, y, dy).map_err(|e| e.to_string()),
        Action::Drag { from_x, from_y, to_x, to_y, button } => {
            input::drag((from_x, from_y), (to_x, to_y), button).map_err(|e| e.to_string())
        }
        Action::Launch { command, args } => {
            // In the session's folder (hidden\<pid>, beside the mailbox), which is removed when the session ends; this
            // guest runs for one session. Numbered: a folder an earlier session of this server left (a program still
            // held a file in it when it ended) is not used again.
            static PROFILES: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
            let profiles = PROFILES.get_or_init(|| profiles_dir(dir.parent().unwrap_or(dir)));
            launch::launch(&command, &args, !hidden, profiles).map(|(pid, added)| {
                res.data.insert("pid".into(), pid.into());
                if !added.args.is_empty() {
                    res.data.insert("added".into(), added.args.into());
                    res.data.insert("profile".into(), added.profile.iter().map(|f| f.display().to_string()).collect::<Vec<_>>().into());
                    res.data.insert("profile_made".into(), added.made.into());
                }
            })
        }
        Action::ClipboardGet => clipboard::get().map(|text| clipboard_reply(&mut res, text)),
        Action::ClipboardSet { text, append } => clipboard::set(&text, append),
        Action::ClickRef { target, button, double } => refs::click(&target, button, double, hidden).map(|how| {
            res.data.insert("how".into(), how.into());
        }),
        Action::SetValue { target, value } => refs::set_value(&target, &value).map(|how| {
            res.data.insert("how".into(), how.into());
        }),
        Action::ListWindows => windows_list::list().map(|w| {
            res.data.insert("windows".into(), w.into());
        }),
        Action::WaitIdle { quiet_ms, timeout_ms } => {
            changes::wait_idle(Duration::from_millis(quiet_ms as u64), Duration::from_millis(timeout_ms as u64), hidden, || control_asked(dir)).map(|ms| {
                res.data.insert("waited_ms".into(), ms.into());
            })
        }
        Action::WaitPainted { window, timeout_ms } => {
            let (painted, ms) = changes::wait_painted(&window, Duration::from_millis(timeout_ms as u64), hidden, || control_asked(dir));
            if let Some(painted) = painted {
                res.data.insert("painted".into(), painted.into());
            }
            res.data.insert("waited_ms".into(), ms.into());
            Ok(())
        }
        Action::UiTree { window, depth, find, offscreen } => ui_tree::tree(window.as_deref(), depth.unwrap_or(6).clamp(1, 30), find.as_deref(), offscreen).map(|t| {
            res.data.insert("tree".into(), t.text.into());
            if t.too_deep {
                res.data.insert("too_deep".into(), true.into());
            }
            if t.left_out > 0 {
                res.data.insert("left_out".into(), t.left_out.into());
            }
            res.data.insert("nodes".into(), t.nodes.into());
            res.data.insert("truncated".into(), t.truncated.into());
            if t.minimized {
                res.data.insert("minimized".into(), true.into());
            }
            if t.blind_menu {
                res.data.insert("blind_menu".into(), true.into());
            }
        }),
        Action::Window { window, hwnd, owner, op, rect } => window_ctl::act(&window, hwnd, owner, op, rect).map(|how| {
            res.data.insert("how".into(), how.into());
        }),
    };
    match outcome {
        Err(e) => {
            live::failed_since(noted);
            res.ok = false;
            res.error = Some(e);
        }
        Ok(()) => {
            if let (Some(b), Some(w)) = (&before, wait) {
                let c = changes::after(b, w);
                if !c.is_empty() {
                    res.data.insert("changes".into(), c.into());
                }
            }
            if let Some(b) = &effect_before {
                res.data.insert("effect".into(), effects::after(b).into());
            }
        }
    }
    res
}

/// The folder for the profiles `launch` makes in the session's folder `session`: `profiles\<n>`, the first number
/// that is not there yet.
fn profiles_dir(session: &Path) -> std::path::PathBuf {
    let all = session.join("profiles");
    (1u32..).map(|n| all.join(n.to_string())).find(|p| !p.exists()).unwrap_or(all)
}

/// The host keeps the file open for writing, so open with full sharing.
fn read_shared(path: &Path) -> Option<Vec<u8>> {
    let f = OpenOptions::new().read(true).share_mode(FILE_SHARE_READ_WRITE_DELETE).open(path).ok()?;
    // Requests, input batches and viewers' beats are a few KB; a bigger file is none of them and is not read.
    doppel_proto::read_capped_from(f, doppel_proto::SMALL_MAX).ok()
}

/// Write `name` through a temp file + rename. False when either step failed.
fn put(dir: &Path, name: &str, value: &serde_json::Value) -> bool {
    let tmp = dir.join(format!(".tmp-{name}"));
    fs::write(&tmp, value.to_string()).is_ok() && fs::rename(&tmp, dir.join(name)).is_ok()
}

#[cfg(test)]
mod clipboard_reply_tests {
    use super::*;

    #[test]
    fn a_clipboard_reply_counts_all_characters_and_returns_the_first_100000() {
        let data = |text| {
            let mut res = Response::default();
            clipboard_reply(&mut res, text);
            serde_json::Value::Object(res.data)
        };
        assert_eq!(data(None), serde_json::json!({"text": null}));
        assert_eq!(data(Some(String::new())), serde_json::json!({"text": "", "chars": 0}));
        let prefix = "가".repeat(99_999) + "😀";
        assert_eq!(data(Some(prefix.clone() + "끝")), serde_json::json!({"text": prefix, "chars": 100_001}));
    }
}

#[cfg(test)]
mod viewer_tests {
    use super::{Action, Ran, run_inputs, viewer_may, viewer_ran};
    use doppel_proto::WindowOp;

    #[test]
    fn a_viewer_sends_input_and_brings_windows_back_by_handle_and_nothing_else() {
        let window = |op, hwnd| Action::Window { window: "x".into(), hwnd, owner: None, op, rect: None };
        assert!(viewer_may(&Action::Key { keys: "a".into() }) && viewer_may(&window(WindowOp::Restore, Some(7))));
        // Not by title alone: a title is looked for, and may find another window.
        assert!(!viewer_may(&window(WindowOp::Restore, None)));
        for op in [WindowOp::Close, WindowOp::Minimize, WindowOp::Maximize, WindowOp::Front, WindowOp::Move] {
            assert!(!viewer_may(&window(op, Some(7))) && !viewer_may(&window(op, None)), "{op:?}");
        }
        assert!(!viewer_may(&Action::ListWindows));
    }

    #[test]
    fn a_click_on_the_empty_desktop_and_a_stale_button_are_misses_not_failures() {
        assert_eq!(viewer_ran(None), Ran::Done);
        assert_eq!(viewer_ran(Some("no window at 1700,1000".into())), Ran::Missed);
        assert_eq!(viewer_ran(Some(format!("{}that window is gone (see list_windows)", crate::windows_list::NOTHING_DONE))), Ran::Missed);
        assert_eq!(viewer_ran(Some("the window did not answer".into())), Ran::Failed("the window did not answer".into()));
    }

    #[test]
    fn what_comes_after_a_miss_in_a_batch_is_not_run_and_the_batch_has_no_error() {
        // Four keys; the second one ends as `second` says. What the batch answers, and which keys ran.
        fn play(second: Option<&str>) -> (Option<String>, Vec<String>) {
            let key = |k: &str| Action::Key { keys: k.into() };
            let mut ran = Vec::new();
            let error = run_inputs(vec![key("a"), key("second"), key("b"), key("c")], |a| {
                let Action::Key { keys } = a else { unreachable!() };
                ran.push(keys.clone());
                second.filter(|_| keys == "second").map(str::to_string)
            });
            (error, ran)
        }
        assert_eq!(play(None), (None, ["a", "second", "b", "c"].map(String::from).to_vec()));
        // A miss: the rest is skipped, and the viewer is told of no error (it keeps control).
        assert_eq!(play(Some("no window at 5,5")), (None, ["a", "second"].map(String::from).to_vec()));
        // A failure: the rest is skipped, and the error names the input.
        let (error, ran) = play(Some("the window did not answer"));
        assert_eq!(error.as_deref(), Some("input 2 of 4 failed, the rest skipped: the window did not answer"));
        assert_eq!(ran, ["a", "second"]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_go_into_the_first_numbered_folder_not_there_yet() {
        /// The test's own folder, made by it (create_dir fails on one already there), removed when the test ends, also
        /// when it fails.
        struct Gone(std::path::PathBuf);
        impl Drop for Gone {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let dir = std::env::temp_dir().join(format!("doppel-profiles-{}", std::process::id()));
        std::fs::create_dir(&dir).expect("a folder of the test's own, not one there already");
        let session = Gone(dir);
        let n = |k: &str| session.0.join("profiles").join(k);
        assert_eq!(profiles_dir(&session.0), n("1"), "none there yet");
        for k in ["1", "2"] {
            std::fs::create_dir_all(n(k)).unwrap();
        }
        assert_eq!(profiles_dir(&session.0), n("3"), "left by earlier sessions of this server");
        std::fs::remove_dir_all(n("1")).unwrap();
        assert_eq!(profiles_dir(&session.0), n("1"), "a number that is free again");
    }

    #[test]
    fn only_a_viewers_click_can_be_a_second_press() {
        assert!(from_viewer(0, true));
        assert!(!from_viewer(7, true) && !from_viewer(0, false) && !from_viewer(7, false));
    }

    #[test]
    fn a_read_batch_is_blanked_and_a_newer_one_is_left_alone() {
        let path = std::env::temp_dir().join(format!("doppel-wipe-{}.json", std::process::id()));
        let batch = |seq| doppel_proto::encode_control(&doppel_proto::Control { seq, viewer: 7, actions: vec![Action::TypeText { text: "hunter2".into() }], ..Default::default() }).unwrap();
        let first = batch(1);
        fs::write(&path, &first).unwrap();
        // Someone holds the file so that it cannot be written: not blanked now, to be tried again.
        let lock = OpenOptions::new().read(true).share_mode(0x1).open(&path).unwrap();
        assert!(!wipe(&path, &first));
        assert_eq!(fs::read(&path).unwrap(), first);
        drop(lock);
        // Tried again: blank, nothing of the typed text left.
        assert!(wipe(&path, &first));
        let after = fs::read(&path).unwrap();
        assert!(after.len() == doppel_proto::INBOX_LEN && after.iter().all(|b| *b == b' '));
        assert!(wipe(&path, &first), "already blank: nothing left to do");
        // The blanking failed and the viewer wrote its next batch meanwhile: that one is not blanked, it is read.
        let second = batch(2);
        fs::write(&path, &second).unwrap();
        assert!(wipe(&path, &first));
        assert_eq!(fs::read(&path).unwrap(), second);
        assert!(doppel_proto::decode_control(&fs::read(&path).unwrap(), 0).is_some_and(|c| c.seq == 2));
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn batch_numbers_are_each_viewers_own() {
        let mut done = Vec::new();
        assert!(new_batch(&done, 1, 5_000));
        ran_batch(&mut done, 1, 5_000);
        assert!(!new_batch(&done, 1, 5_000) && !new_batch(&done, 1, 4_999) && new_batch(&done, 1, 5_001));
        // A viewer started earlier counts lower: its batches run all the same, before and after the other's.
        assert!(new_batch(&done, 2, 17));
        ran_batch(&mut done, 2, 17);
        ran_batch(&mut done, 1, 5_001);
        assert!(new_batch(&done, 2, 18) && !new_batch(&done, 2, 17));
        for v in 10..10 + CTL_VIEWERS as u64 + 5 {
            ran_batch(&mut done, v, 1);
        }
        assert_eq!(done.len(), CTL_VIEWERS);
    }

    #[test]
    fn a_wait_stops_only_for_a_viewer_asking_for_control_of_this_session_that_still_waits() {
        let batch = |over: serde_json::Value| {
            let mut b = serde_json::json!({"seq": 9, "session": 7, "viewer": 3, "hold": true, "token": 0, "actions": [], "expires_ms": 2_000});
            b.as_object_mut().unwrap().extend(over.as_object().unwrap().clone());
            serde_json::to_vec(&b).unwrap()
        };
        let asks = |raw: &[u8]| asks_control(raw, 7, &[(3, 8)], 1_000);
        assert!(asks(&batch(serde_json::json!({}))));
        assert!(asks(&batch(serde_json::json!({"expires_ms": 0}))), "a batch with no time limit");
        for (why, over) in [
            ("not a hold", serde_json::json!({"hold": false})),
            ("the beat of a control (a token)", serde_json::json!({"token": 5})),
            ("input with it", serde_json::json!({"actions": [{"action": "click", "x": 1, "y": 1}]})),
            ("another session", serde_json::json!({"session": 8})),
            ("its viewer gave up on it", serde_json::json!({"expires_ms": 999})),
            ("run already", serde_json::json!({"seq": 8})),
        ] {
            assert!(!asks(&batch(over)), "{why}");
        }
        // Blanked after it was read, or nothing there.
        assert!(!asks(&[b' '; 64]) && !asks(b""));
    }
}
