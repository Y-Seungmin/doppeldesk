//! `doppel view`: watch the agent desktop live inside the terminal, as Sixel pictures (Windows Terminal 1.22+ or any
//! Sixel terminal). It finds the running session through the mailbox folders, beats in their `view.json` and prints
//! each new `live.six` the guest writes (see doppel-proto). It starts watching only; Ctrl+] hands the person's
//! clicks, drags, wheel and keys to the agent desktop through `ctl.json` until Ctrl+] again. The agent keeps working
//! through MCP either way.

use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use doppel_proto::{
    Action, CTL_ACK_NAME, CTL_NAME, Control, ControlAck, Live, VIEW_NAME, View, encode_control, live_file, live_meta_name,
    encode_view,
};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Console::{
    CONSOLE_MODE, CONSOLE_SCREEN_BUFFER_INFO, ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT,
    ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, GetConsoleScreenBufferInfo,
    GetNumberOfConsoleInputEvents, GetStdHandle, INPUT_RECORD, KEY_EVENT, ReadConsoleInputW, STD_INPUT_HANDLE,
    STD_OUTPUT_HANDLE, SetConsoleMode,
};

use crate::mailbox::write_in_place;
use crate::view_input::{self, Event, Geometry};

/// Used when the terminal does not answer the cell-size query.
const FALLBACK_CELL: (u32, u32) = (10, 20);
/// SGR mouse reports for presses and the wheel, only while control is on.
const MOUSE_ON: &str = "\x1b[?1000h\x1b[?1006h";
const MOUSE_OFF: &str = "\x1b[?1000l\x1b[?1006l";
/// A control batch the guest has not answered by then is dropped (the session went away).
const CONTROL_TIMEOUT: Duration = Duration::from_secs(3);
/// How often a viewer in control says so when it has no input to send (the guest takes a control it has not heard
/// of for 5 s for gone).
const HOLD_BEAT: Duration = Duration::from_secs(1);

/// What a viewer says about its person's control with the batches it sends.
#[derive(Default)]
pub(crate) struct Say {
    /// In control: said with every batch, and with an empty one when none went out for HOLD_BEAT.
    pub(crate) hold: bool,
    /// Hand the desktop back to the agent: said once, then cleared.
    pub(crate) release: bool,
    last: Option<Instant>,
}

/// Whose turn it is in a session when not the agent's (`guest-alive.json`). None also for another session's file.
pub(crate) fn read_hold(dir: &std::path::Path, session: u64) -> Option<doppel_proto::Hold> {
    let alive = read_alive(dir)?;
    alive.hold.filter(|_| alive.session == session)
}

/// The guest's beat (`guest-alive.json`); None while there is none or it is being replaced.
pub(crate) fn read_alive(dir: &std::path::Path) -> Option<doppel_proto::Alive> {
    serde_json::from_str(&std::fs::read_to_string(dir.join(doppel_proto::GUEST_ALIVE_NAME)).ok()?).ok()
}

struct Console {
    input: HANDLE,
    output: HANDLE,
    saved: (CONSOLE_MODE, CONSOLE_MODE),
}

impl Console {
    /// Raw keys as VT sequences in, VT sequences out, alternate screen, no cursor.
    fn open() -> Result<Self, String> {
        unsafe {
            let input = GetStdHandle(STD_INPUT_HANDLE).map_err(|e| e.to_string())?;
            let output = GetStdHandle(STD_OUTPUT_HANDLE).map_err(|e| e.to_string())?;
            let (mut im, mut om) = (CONSOLE_MODE(0), CONSOLE_MODE(0));
            GetConsoleMode(input, &mut im).map_err(|_| "doppel view needs a terminal (Windows Terminal 1.22 or newer)")?;
            GetConsoleMode(output, &mut om).map_err(|_| "doppel view needs a terminal (Windows Terminal 1.22 or newer)")?;
            let raw_in = (im & !(ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT)) | ENABLE_VIRTUAL_TERMINAL_INPUT;
            SetConsoleMode(input, raw_in).map_err(|e| e.to_string())?;
            let _ = SetConsoleMode(output, om | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
            let c = Console { input, output, saved: (im, om) };
            c.write("\x1b[?1049h\x1b[?25l\x1b[2J");
            Ok(c)
        }
    }

    fn write(&self, s: &str) {
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(s.as_bytes());
        let _ = out.flush();
    }

    /// Characters typed since the last call (terminal replies arrive this way too).
    fn read_chars(&self) -> String {
        let mut s = String::new();
        unsafe {
            loop {
                let mut n = 0u32;
                if GetNumberOfConsoleInputEvents(self.input, &mut n).is_err() || n == 0 {
                    return s;
                }
                let mut recs = vec![INPUT_RECORD::default(); n as usize];
                let mut got = 0u32;
                if ReadConsoleInputW(self.input, &mut recs, &mut got).is_err() {
                    return s;
                }
                let units: Vec<u16> = recs[..got as usize]
                    .iter()
                    .filter(|r| r.EventType as u32 == KEY_EVENT && r.Event.KeyEvent.bKeyDown.as_bool())
                    .map(|r| r.Event.KeyEvent.uChar.UnicodeChar)
                    .filter(|&u| u != 0)
                    .collect();
                s.push_str(&String::from_utf16_lossy(&units));
            }
        }
    }

    /// Text area in cells.
    fn size(&self) -> (u32, u32) {
        let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
        if unsafe { GetConsoleScreenBufferInfo(self.output, &mut info) }.is_err() {
            return (80, 24);
        }
        let w = &info.srWindow;
        ((w.Right - w.Left + 1).max(10) as u32, (w.Bottom - w.Top + 1).max(4) as u32)
    }

    /// Pixel size of one cell: ask the terminal (CSI 16 t, answered as CSI 6 ; h ; w t).
    fn cell(&self) -> (u32, u32) {
        let _ = self.read_chars();
        self.write("\x1b[16t");
        let t0 = Instant::now();
        let mut reply = String::new();
        while t0.elapsed() < Duration::from_millis(500) {
            reply.push_str(&self.read_chars());
            if let Some(cell) = parse_cell_reply(&reply) {
                return cell;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        FALLBACK_CELL
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        self.write(MOUSE_OFF);
        self.write("\x1b[?25h\x1b[?1049l");
        unsafe {
            let _ = SetConsoleMode(self.input, self.saved.0);
            let _ = SetConsoleMode(self.output, self.saved.1);
        }
    }
}

/// "ESC [ 6 ; height ; width t" -> (width, height).
fn parse_cell_reply(s: &str) -> Option<(u32, u32)> {
    let start = s.find("\x1b[6;")? + 4;
    let end = start + s[start..].find('t')?;
    let mut it = s[start..end].split(';').map(|n| n.parse::<u32>().ok());
    let (h, w) = (it.next()??, it.next()??);
    (w > 0 && h > 0).then_some((w, h))
}

pub(crate) struct Source {
    pub(crate) name: String,
    pub(crate) dir: PathBuf,
    /// `Live::key` of the last frame taken from this session.
    pub(crate) frame: (u64, u64),
    pub(crate) seen: Option<Instant>,
}

/// The Sandbox mailbox and one per hidden-desktop server (`hidden/<pid>/mailbox`), wherever a session made one.
pub(crate) fn session_dirs(local: &std::path::Path) -> Vec<(String, PathBuf)> {
    let mut out = vec![("sandbox".to_string(), local.join("sandbox").join("mailbox"))];
    if let Ok(entries) = std::fs::read_dir(local.join("hidden")) {
        for e in entries.flatten() {
            if let Some(pid) = e.file_name().to_str().filter(|n| n.parse::<u32>().is_ok()) {
                out.push((format!("hidden desktop {pid}"), e.path().join("mailbox")));
            }
        }
    }
    out.retain(|(_, d)| d.join(VIEW_NAME).exists());
    out
}

/// Add sessions that appeared and drop those that went away. A new source starts at its current frame, so a
/// frame a stopped session left behind is never shown.
/// `jpeg`: for the window viewer, whose frames are announced apart from the terminal viewer's.
pub(crate) fn refresh(sources: &mut Vec<Source>, local: &std::path::Path, jpeg: bool) {
    let found = session_dirs(local);
    sources.retain(|s| found.iter().any(|(_, d)| *d == s.dir));
    for (name, dir) in found {
        if !sources.iter().any(|s| s.dir == dir) {
            let frame = read_live(&dir, jpeg).map_or((0, 0), |l| l.key());
            sources.push(Source { name, dir, frame, seen: None });
        }
    }
}

pub fn run() -> Result<(), String> {
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?).join("doppeldesk");
    let mut sources: Vec<Source> = Vec::new();
    refresh(&mut sources, &local, false);
    let con = Console::open()?;
    let cell = con.cell();
    // Unique per run, so a guest that saw an earlier viewer still notices this one.
    let mut beat = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_secs());
    let mut last_beat = Instant::now() - Duration::from_secs(10);
    let mut cells = (0, 0);
    let mut shown: Option<(String, u64)> = None;
    let mut shown_live: Option<(PathBuf, Live)> = None;
    let mut last_status = String::new();
    let mut control = false;
    let mut carry = String::new();
    let mut pending: Vec<Action> = Vec::new();
    // The folder and session the pending input was typed at; it is never sent anywhere else.
    let mut pending_for: Option<(PathBuf, u64)> = None;
    let mut outstanding: Option<(u64, Instant)> = None;
    let mut ctl_seq = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_millis() as u64);
    let mut problem: Option<String> = None;
    let mut say = Say::default();
    // Whose turn it is in the session on screen, when not the agent's.
    let mut hold: Option<doppel_proto::Hold> = None;
    let viewer_id = doppel_proto::fresh_id();
    let mut pressed = None;
    loop {
        let (events, rest) = view_input::parse(&(std::mem::take(&mut carry) + &con.read_chars()));
        carry = rest;
        let mut forward = Vec::new();
        for e in events {
            match e {
                Event::Toggle => {
                    // Take control only of a session on screen that names itself (an older guest does not check
                    // which session input was meant for).
                    if !control && !shown_live.as_ref().is_some_and(|(_, l)| l.session != 0) {
                        problem = Some("nothing to control yet (or the agent desktop runs an older helper)".into());
                        last_status.clear();
                        continue;
                    }
                    control = !control;
                    // In control the agent is stopped; leaving control hands the desktop back to it.
                    (say.hold, say.release) = (control, !control);
                    con.write(if control { MOUSE_ON } else { MOUSE_OFF });
                    // Whatever was typed before ctrl+] in this same read, and anything not sent yet, is dropped.
                    forward.clear();
                    pending.clear();
                    pressed = None;
                    problem = None;
                    last_status.clear();
                }
                Event::Text('q' | 'Q') if !control => return Ok(()),
                Event::Key(k) if !control && k == "ctrl+c" => return Ok(()),
                e if control => forward.push(e),
                _ => {}
            }
        }
        if control
            && let Some((dir, l)) = &shown_live
            && l.screen_width > 0
        {
            let here = (dir.clone(), l.session);
            if pending_for.as_ref() != Some(&here) {
                pending.clear(); // typed at another session
                pending_for = Some(here);
            }
            let g = Geometry { cell, picture: (l.width, l.height), screen: (l.screen_width, l.screen_height) };
            pending.extend(view_input::to_actions(forward, &g, &mut pressed));
        }
        if let Some((dir, session)) = pending_for.clone()
            && shown_live.as_ref().is_some_and(|(d, l)| *d == dir && l.session == session)
        {
            send_control(&dir, session, &mut pending, &mut outstanding, &mut ctl_seq, &mut problem, &mut say);
        } else {
            pending.clear();
            say.release = false; // there is no session on screen to hand back to
        }
        // An input failed or got no answer: what was typed after it would land somewhere unexpected. Stop and let the
        // person look and take control again.
        if control && problem.is_some() {
            control = false;
            say = Say::default(); // lost, not handed back: the guest notices the silence
            con.write(MOUSE_OFF);
            pending.clear();
            pressed = None;
            last_status.clear();
        }
        let size = con.size();
        if size != cells {
            cells = size;
            con.write("\x1b[2J");
            shown = None;
            last_status.clear();
            last_beat = Instant::now() - Duration::from_secs(10); // send the new size now
        }
        let (cols, rows) = cells;
        if last_beat.elapsed() >= Duration::from_secs(1) {
            last_beat = Instant::now();
            beat += 1;
            refresh(&mut sources, &local, false);
            let v = View { beat, viewer: viewer_id, width: cols * cell.0, height: (rows - 1) * cell.1, jpeg: false };
            for s in &sources {
                beat_into(&s.dir, false, viewer_id, &encode_view(&v));
            }
            hold = shown_live.as_ref().and_then(|(d, l)| read_hold(d, l.session));
        }
        // Show the session already on screen; switch only when it has gone quiet and another one shows frames. While
        // the person has control, never switch: their clicks and keys must not land on another desktop.
        let current = shown_live.as_ref().map(|(d, _)| d.clone());
        if control && current.as_ref().is_some_and(|d| !sources.iter().any(|s| s.dir == *d)) {
            // The controlled session went away: drop what was still to be sent to it and go back to watching, so the
            // next key cannot reach whatever session shows up next.
            control = false;
            say = Say::default();
            con.write(MOUSE_OFF);
            problem = Some("the session you controlled went away; back to watching".into());
            pending.clear();
            pressed = None;
            outstanding = None;
            shown_live = None;
            shown = None;
        }
        let current = shown_live.as_ref().map(|(d, _)| d.clone());
        let current_alive = current.is_some()
            && (control || sources.iter().any(|s| Some(&s.dir) == current.as_ref() && s.seen.is_some_and(|t| t.elapsed() < Duration::from_secs(5))));
        let mut fresh = None;
        for s in sources.iter_mut() {
            if let Some(l) = read_live(&s.dir, false).filter(|l| l.key() != s.frame && !l.jpeg) {
                s.seen = Some(Instant::now());
                if !current_alive || Some(&s.dir) == current.as_ref() {
                    fresh = Some((s.name.clone(), s.dir.clone(), l));
                } else {
                    s.frame = l.key(); // not shown: nothing to read
                }
            }
        }
        // The frame counts as seen only once its picture was read (it may be mid-replace; retry next round).
        if let Some((name, dir, l)) = fresh
            && let Ok(six) = std::fs::read_to_string(dir.join(live_file(l.frame, false)))
        {
            if let Some(s) = sources.iter_mut().find(|s| s.dir == dir) {
                s.frame = l.key();
            }
            // Same folder, new session (stopped and started again): what the person was controlling is gone.
            if control && shown_live.as_ref().is_some_and(|(d, old)| *d == dir && old.session != l.session) {
                control = false;
                say = Say::default();
                con.write(MOUSE_OFF);
                problem = Some("the session you controlled was restarted; back to watching".into());
                pending.clear();
                pressed = None;
                outstanding = None;
            }
            if shown.is_some_and(|(n, _)| n != name) {
                con.write("\x1b[2J");
            }
            if current.as_ref() != Some(&dir) {
                outstanding = None; // its seq belongs to the other session's ctl.json
            }
            con.write(&format!("\x1b[H{six}"));
            shown = Some((name.clone(), l.frame));
            shown_live = Some((dir.clone(), l));
            last_status.clear(); // a taller picture may have run over the status line
        }
        let status = match &shown {
            Some((name, frame)) => {
                let quiet = sources.iter().filter_map(|s| s.seen).max().map_or(0, |t| t.elapsed().as_secs());
                let still = if quiet >= 5 { format!(", no change for {quiet} s") } else { String::new() };
                let lost = problem.as_ref().map_or(String::new(), |p| format!(" ({p})"));
                if control {
                    format!("doppeldesk view: CONTROL of the {name}, the agent is stopped: your clicks and keys go to it{lost}.  ctrl+]: hand back to the agent")
                } else if let Some(h) = &hold {
                    match (h.person, &h.reason) {
                        (true, _) => format!("doppeldesk view: {name}: a person at another viewer has control, the agent is stopped{lost}.  q: quit"),
                        (false, reason) => format!(
                            "doppeldesk view: the agent asks for you: {}{lost}.  ctrl+]: take control (again: hand back)  q: quit",
                            reason.as_deref().unwrap_or("(no reason given)")
                        ),
                    }
                } else {
                    format!("doppeldesk view: {name}, frame {frame}{still}{lost}.  q: quit  ctrl+]: take control")
                }
            }
            None => {
                let why = problem.as_ref().map_or(String::new(), |p| format!(" ({p})"));
                format!("doppeldesk view: waiting for a session (the agent starts one with session_start){why}.  q: quit")
            }
        };
        let line: String = status.chars().take(cols as usize - 1).collect();
        if line != last_status {
            con.write(&format!("\x1b[{rows};1H\x1b[2K\x1b[7m{line}\x1b[0m"));
            last_status = line;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// One batch in flight: send the next only after the guest answered the last (it would overwrite it otherwise).
pub(crate) fn send_control(
    dir: &std::path::Path,
    session: u64,
    pending: &mut Vec<Action>,
    outstanding: &mut Option<(u64, Instant)>,
    seq: &mut u64,
    problem: &mut Option<String>,
    say: &mut Say,
) {
    if let Some((s, t)) = *outstanding {
        let ack: Option<ControlAck> = std::fs::read_to_string(dir.join(CTL_ACK_NAME)).ok().and_then(|t| serde_json::from_str(&t).ok());
        if let Some(a) = ack.filter(|a| a.seq == s) {
            *outstanding = None;
            if a.error.is_some() {
                *problem = a.error;
                pending.clear(); // typed while that one failed: it would land somewhere unexpected
                return;
            }
        } else if t.elapsed() > CONTROL_TIMEOUT {
            *outstanding = None;
            *problem = Some("some input got no answer".into());
            pending.clear();
            return;
        } else {
            return;
        }
    }
    // Nothing to send: no input, no hand-back, and (in control) the guest heard from this viewer not long ago.
    let heard = say.last.is_some_and(|t| t.elapsed() < HOLD_BEAT);
    if pending.is_empty() && !say.release && (!say.hold || heard) {
        return;
    }
    // As much as fits in the file; a single action too big for it (a huge paste) is dropped.
    let mut n = pending.len();
    loop {
        let expires_ms = doppel_proto::now_ms() + CONTROL_TIMEOUT.as_millis() as u64;
        // The hand-back goes with the last of the input, so nothing typed before it runs after it.
        let release = say.release && n == pending.len();
        let batch = Control { seq: *seq + 1, session, expires_ms, actions: pending[..n].to_vec(), hold: say.hold, release };
        match encode_control(&batch) {
            Ok(raw) => {
                if write_in_place(&dir.join(CTL_NAME), &raw).is_ok() {
                    *seq += 1;
                    *outstanding = Some((*seq, Instant::now()));
                    pending.drain(..n);
                    say.last = Some(Instant::now());
                    say.release &= !release;
                }
                return;
            }
            Err(_) if n <= 1 => {
                pending.clear(); // the rest came after it
                *problem = Some("an input too big to send was dropped".into());
                return;
            }
            Err(_) => n /= 2,
        }
    }
}

/// This viewer's heartbeat, so several viewers can watch one session: in a slot made before boot (`viewer_slot`),
/// which a sandbox guest sees at once, or in its own file (`viewer_file`, about 20 s late there) while no slot is
/// free or the mailbox has none; only where a session made its mailbox.
pub(crate) fn beat_into(dir: &std::path::Path, jpeg: bool, viewer: u64, raw: &[u8]) {
    let slot = pick_slot(dir, jpeg, viewer).map(|i| dir.join(doppel_proto::viewer_slot(jpeg, i)));
    if slot.is_some_and(|path| write_in_place(&path, raw).is_ok()) {
        return;
    }
    let path = dir.join(doppel_proto::viewer_file(jpeg, viewer));
    if write_in_place(&path, raw).is_err() && dir.join(VIEW_NAME).exists() {
        let _ = std::fs::write(&path, raw);
    }
}

/// How long a slot must show the same beat before another viewer takes it (its viewer closed).
const SLOT_QUIET: Duration = Duration::from_secs(3);

/// What one viewer knows about the slots of one mailbox and kind: the one it holds, and per slot the (viewer, beat)
/// seen there and since when.
#[derive(Default)]
struct Slots {
    mine: Option<usize>,
    seen: Vec<((u64, u64), Instant)>,
}

/// The slot this viewer beats in now, or None when none is free (or the mailbox is from before slots).
fn pick_slot(dir: &std::path::Path, jpeg: bool, viewer: u64) -> Option<usize> {
    use std::io::Read;
    use std::sync::Mutex;
    static STATE: Mutex<Option<std::collections::HashMap<PathBuf, Slots>>> = Mutex::new(None);
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let state = state.get_or_insert_with(Default::default);
    let key = dir.join(doppel_proto::viewer_slot(jpeg, 0));
    if !state.contains_key(&key) {
        state.retain(|k, _| k.exists()); // forget the slots of sessions that have gone
    }
    let s = state.entry(key).or_default();
    let now = Instant::now();
    let mut slots = Vec::with_capacity(doppel_proto::VIEWER_SLOTS);
    for i in 0..doppel_proto::VIEWER_SLOTS {
        // Never create a slot (only one made before boot helps). The guest can write these files: read no more than
        // a heartbeat, and use only a slot this viewer can write that is exactly one heartbeat long (the guest reads
        // the whole file).
        let mut raw = Vec::new();
        let read = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(dir.join(doppel_proto::viewer_slot(jpeg, i)))
            .and_then(|f| {
                if f.metadata()?.len() != doppel_proto::VIEW_LEN as u64 {
                    return Err(std::io::Error::other("not one heartbeat long"));
                }
                f.take(doppel_proto::VIEW_LEN as u64).read_to_end(&mut raw)
            });
        let cur = doppel_proto::decode_view(&raw);
        let key = cur.map_or((0, 0), |v| (v.viewer, v.beat));
        if s.seen.len() <= i {
            s.seen.push((key, now));
        } else if s.seen[i].0 != key {
            s.seen[i] = (key, now);
        }
        slots.push(read.ok().map(|_| (cur, now - s.seen[i].1)));
    }
    s.mine = choose_slot(&slots, viewer, s.mine);
    s.mine
}

/// One slot as a viewer sees it: None when the file cannot be used, else what it holds and for how long.
type SlotSeen = Option<(Option<View>, Duration)>;

/// Which slot to beat in. `slots[i]`: None when the slot file cannot be used, else what it holds (None: idle or
/// unreadable) and how long it has shown that same beat. A viewer keeps its slot while it shows only its own beats;
/// when it sees another viewer there (both took it at once), it is the one that saw it that moves, so the two part
/// even when their reads and writes keep the same order. A free slot is idle, its own, or quiet for SLOT_QUIET; the
/// search starts at a slot picked by the id (`start_slot`), so viewers starting together rarely meet at all.
fn choose_slot(slots: &[SlotSeen], viewer: u64, mine: Option<usize>) -> Option<usize> {
    let keep = mine.filter(|&i| matches!(slots.get(i), Some(Some((cur, _))) if cur.is_none_or(|v| v.viewer == viewer)));
    if keep.is_some() {
        return keep;
    }
    let n = slots.len().max(1);
    let start = start_slot(viewer, n);
    (0..n).map(|k| (start + k) % n).find(|&i| {
        Some(i) != mine
            && slots.get(i).is_some_and(|s| s.is_some_and(|(cur, quiet)| cur.is_none_or(|v| v.viewer == viewer || quiet > SLOT_QUIET)))
    })
}

/// Where a viewer starts looking for a free slot. Mixed first: the first id of every process has the same low bits
/// (`fresh_id` is a 100 ns clock with the low bit set).
fn start_slot(viewer: u64, n: usize) -> usize {
    (viewer.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32) as usize % n.max(1)
}

/// The latest frame announced for the viewer kind (`jpeg`: the window viewer).
pub(crate) fn read_live(dir: &std::path::Path, jpeg: bool) -> Option<Live> {
    serde_json::from_str(&std::fs::read_to_string(dir.join(live_meta_name(jpeg))).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::{SlotSeen, View, choose_slot, parse_cell_reply, start_slot};
    use std::time::Duration;

    #[test]
    fn heartbeat_slots() {
        let held = |viewer, secs| Some((Some(View { beat: 5, viewer, width: 1, height: 1, jpeg: false }), Duration::from_secs(secs)));
        let idle = Some((None, Duration::ZERO));
        // Rotate a 4-slot layout so that it begins at the viewer's starting slot.
        let v = 0x1234_5678_9abc_def1_u64;
        let at = |k: usize| (start_slot(v, 4) + k) % 4;
        let place = |pairs: &[(usize, SlotSeen)]| {
            let mut slots = [None; 4];
            for &(k, s) in pairs {
                slots[at(k)] = s;
            }
            slots
        };
        assert_eq!(choose_slot(&place(&[(0, idle), (1, idle), (2, idle), (3, idle)]), v, None), Some(at(0))); // its starting slot
        assert_eq!(choose_slot(&place(&[(0, held(3, 1)), (1, held(4, 1)), (2, idle), (3, idle)]), v, None), Some(at(2))); // next free
        assert_eq!(choose_slot(&place(&[(0, held(3, 1)), (1, held(4, 1)), (2, held(5, 1)), (3, idle)]), v, None), Some(at(3))); // wraps
        assert_eq!(choose_slot(&place(&[(0, held(3, 4)), (1, idle)]), v, None), Some(at(0))); // its viewer closed
        assert_eq!(choose_slot(&place(&[(1, idle)]), v, None), Some(at(1))); // unusable slots are skipped
        assert_eq!(choose_slot(&[None, None], v, None), None); // a mailbox from before slots: own file
        assert_eq!(choose_slot(&[held(3, 1), held(4, 1)], v, None), None); // all taken: own file
        let mine = |s| Some((Some(View { beat: 5, viewer: v, width: 1, height: 1, jpeg: false }), Duration::from_secs(s)));
        assert_eq!(choose_slot(&[mine(9), idle], v, Some(0)), Some(0)); // keeps its own (a still beat is ours)
        assert_eq!(choose_slot(&[held(9, 0), idle], v, Some(0)), Some(1)); // another viewer wrote there: it moves on
        assert_eq!(choose_slot(&[held(3, 0), idle], v, Some(0)), Some(1)); // whatever that viewer's id
        // First ids of different processes differ only above the low bits; they must not all start at one slot.
        let starts: std::collections::HashSet<usize> = (1..=16u64).map(|k| start_slot((k << 20) | 1, 4)).collect();
        assert!(starts.len() > 1, "{starts:?}");
    }

    #[test]
    fn cell_reply() {
        assert_eq!(parse_cell_reply("\x1b[6;20;10t"), Some((10, 20)));
        assert_eq!(parse_cell_reply("junk\x1b[6;24;11tmore"), Some((11, 24)));
        assert_eq!(parse_cell_reply("\x1b[6;20"), None);
        assert_eq!(parse_cell_reply("\x1b[6;0;0t"), None);
    }
}
