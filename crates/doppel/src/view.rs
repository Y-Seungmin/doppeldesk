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
    /// This viewer run (`View::viewer`): control is its own, no other viewer's.
    pub(crate) viewer: u64,
    /// Wants control: said with every batch, and with an empty one when none went out for HOLD_BEAT.
    pub(crate) hold: bool,
    /// Hand the desktop back to the agent: said once, then cleared.
    pub(crate) release: bool,
    /// The guest's answer named this viewer as the one in control: until then it only asked for it, and shows no
    /// control and passes no input on.
    pub(crate) acked: bool,
    /// The token the guest gave this viewer's control (0: none yet): sent back with every batch of that control,
    /// so the guest runs nothing sent after the control ended.
    token: u64,
    last: Option<Instant>,
    /// The window the drag that was begun last holds by its frame, as the guest told it.
    pub(crate) held: Option<doppel_proto::Held>,
    /// What is under the point this viewer asked about last (`Action::Hover`), and whether the guest answers
    /// that at all (none is sent until it has said so).
    pub(crate) over: Option<doppel_proto::Over>,
    pub(crate) hovers: bool,
}

impl Say {
    pub(crate) fn of(viewer: u64) -> Self {
        Say { viewer, ..Default::default() }
    }

    /// Back to watching, saying nothing more.
    pub(crate) fn clear(&mut self) {
        *self = Say::of(self.viewer);
    }

    /// The person asks for control (true) or leaves it (false). Leaving a control this viewer was given hands the
    /// desktop back; leaving before the guest gave it says nothing (it would answer the agent's request for a
    /// person who never had the desktop; a hold the guest took meanwhile lapses by itself).
    pub(crate) fn turn(&mut self, on: bool) {
        let had = !on && self.acked;
        *self = Say { hold: on, release: had, token: if had { self.token } else { 0 }, ..Say::of(self.viewer) };
    }
}

/// The most of `guest-alive.json` that is read (it holds a session id and a reason of 200 characters at most).
const ALIVE_MAX: u64 = 64 * 1024;

/// Whose turn it is in a session when not the agent's (`guest-alive.json`). None also for another session's file.
pub(crate) fn read_hold(dir: &std::path::Path, session: u64) -> Option<doppel_proto::Hold> {
    let alive = read_alive(dir)?;
    alive.hold.filter(|_| alive.session == session)
}

/// Whether that session's guest is alive: its beat names the session and was written in the last 5 s. A viewer
/// with nothing alive on screen takes such a session though it shows nothing new (an agent that asked for the
/// person and waits changes nothing on its desktop).
pub(crate) fn beating(dir: &std::path::Path, session: u64) -> bool {
    let fresh = beat_modified(dir).is_ok_and(|t| t.elapsed().map_or(true, |a| a < Duration::from_secs(5)));
    fresh && read_alive(dir).is_some_and(|a| a.session == session)
}

/// When the guest last beat: the time its beat file was written. A file bigger than a beat ever is, is no beat
/// (`NotFound`, as if it were not there), however new: nobody reads it (`read_alive`), so it keeps no session alive.
pub(crate) fn beat_modified(dir: &std::path::Path) -> std::io::Result<std::time::SystemTime> {
    let m = std::fs::metadata(dir.join(doppel_proto::GUEST_ALIVE_NAME))?;
    if m.len() > ALIVE_MAX {
        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "the beat file is too big to be a beat"));
    }
    m.modified()
}

/// A frame for the terminal from what was read of its file: the picture when it is one Sixel picture and nothing
/// else (`sixel_ok`; it is written to this terminal as it is), or why it is refused. Neither: not there yet, try
/// again.
fn frame_text(read: std::io::Result<Vec<u8>>) -> (Option<String>, Option<&'static str>) {
    match read {
        Ok(raw) => match String::from_utf8(raw).ok().filter(|s| doppel_proto::sixel_ok(s.as_bytes())) {
            Some(six) => (Some(six), None),
            None => (None, Some("frame refused: not a Sixel picture")),
        },
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => (None, Some("frame refused: too big")),
        Err(_) => (None, None),
    }
}

/// The status line with a notice about the picture, right after the program's name so a narrow terminal does not
/// cut it off.
fn with_notice(notice: Option<&str>, status: String) -> String {
    match notice {
        Some(n) => status.replacen("doppeldesk view:", &format!("doppeldesk view: [{n}]"), 1),
        None => status,
    }
}

/// Whether a session asks for the person just now.
pub(crate) fn asking(dir: &std::path::Path) -> bool {
    read_alive(dir).and_then(|a| a.hold).is_some_and(|h| !h.person)
}

/// The guest's beat (`guest-alive.json`); None while there is none or it is being replaced. The reason in it is
/// shown to the person (a status line, a window, a balloon) and the file is only a file: it is made plain again.
pub(crate) fn read_alive(dir: &std::path::Path) -> Option<doppel_proto::Alive> {
    // The file comes from the agent desktop (a Sandbox guest can write anything there) and is read again and again
    // by the viewers and the tray: never more than ALIVE_MAX of it is taken into memory, and a bigger one is no beat.
    let raw = doppel_proto::read_capped(&dir.join(doppel_proto::GUEST_ALIVE_NAME), ALIVE_MAX).ok()?;
    let mut alive: doppel_proto::Alive = serde_json::from_slice(&raw).ok()?;
    if let Some(r) = alive.hold.as_mut().and_then(|h| h.reason.as_mut()) {
        *r = doppel_proto::plain(r, doppel_proto::REASON_MAX);
    }
    Some(alive)
}

struct Console {
    input: HANDLE,
    output: HANDLE,
    saved: (CONSOLE_MODE, CONSOLE_MODE),
    /// A Ctrl+] was pressed and ] not let go yet (`view_input::typed`).
    pressed: std::cell::Cell<bool>,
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
            let c = Console { input, output, saved: (im, om), pressed: std::cell::Cell::new(false) };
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
                let keys = recs[..got as usize].iter().filter(|r| r.EventType as u32 == KEY_EVENT).map(|r| {
                    let k = &r.Event.KeyEvent;
                    (k.bKeyDown.as_bool(), k.wVirtualKeyCode, k.uChar.UnicodeChar)
                });
                let mut pressed = self.pressed.get();
                let units = view_input::typed(keys, &mut pressed);
                self.pressed.set(pressed);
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
    // Nothing alive is on screen (looked at once a second): a session that is alive is taken without a new frame.
    let mut quiet = false;
    // About the picture only (a frame that was refused). Not a `problem`: that ends the person's control.
    let mut notice: Option<&'static str> = None;
    let viewer_id = doppel_proto::fresh_id();
    let mut say = Say::of(viewer_id);
    // Whose turn it is in the session on screen, when not the agent's.
    let mut hold: Option<doppel_proto::Hold> = None;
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
                    say.turn(control);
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
                // Until the guest said this viewer has control, nothing typed is passed on.
                e if control && say.acked => forward.push(e),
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
            say.clear(); // lost, not handed back: the guest notices the silence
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
            let v = View { beat, viewer: viewer_id, width: cols * cell.0, height: (rows - 1) * cell.1, jpeg: false, crop: None };
            for s in &sources {
                beat_into(&s.dir, false, viewer_id, &encode_view(&v));
            }
            hold = shown_live.as_ref().and_then(|(d, l)| read_hold(d, l.session));
            quiet = !control && shown_live.as_ref().is_none_or(|(d, l)| !sources.iter().any(|s| s.dir == *d) || !beating(d, l.session));
            if quiet {
                sources.sort_by_key(|s| asking(&s.dir)); // the one that asks is looked at last, and stays
            }
        }
        // Show the session already on screen; switch only when it has gone quiet and another one shows frames. While
        // the person has control, never switch: their clicks and keys must not land on another desktop.
        let current = shown_live.as_ref().map(|(d, _)| d.clone());
        if control && current.as_ref().is_some_and(|d| !sources.iter().any(|s| s.dir == *d)) {
            // The controlled session went away: drop what was still to be sent to it and go back to watching, so the
            // next key cannot reach whatever session shows up next.
            control = false;
            say.clear();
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
            // Not the session on screen: another folder, or the same folder started again (a Sandbox mailbox).
            let other = |l: &Live| shown_live.as_ref().is_none_or(|(d, old)| *d != s.dir || old.session != l.session);
            if let Some(l) = read_live(&s.dir, false).filter(|l| !l.jpeg && (l.key() != s.frame || (quiet && other(l) && beating(&s.dir, l.session)))) {
                s.seen = Some(Instant::now());
                if !current_alive || Some(&s.dir) == current.as_ref() {
                    fresh = Some((s.name.clone(), s.dir.clone(), l));
                } else {
                    s.frame = l.key(); // not shown: nothing to read
                }
            }
        }
        quiet = false; // looked once; again in a second
        // The frame counts as seen only once its picture was read (it may be mid-replace; retry next round).
        let fresh = fresh.and_then(|(name, dir, l)| {
            let (six, refused) = frame_text(doppel_proto::read_capped(&dir.join(live_file(l.frame, false)), doppel_proto::PICTURE_MAX));
            if let Some(s) = sources.iter_mut().find(|s| s.dir == dir).filter(|_| six.is_some() || refused.is_some()) {
                s.frame = l.key(); // read: shown, or refused and not read again
                if refused.is_some() {
                    s.seen = None; // no news of that session: another one's is taken
                }
            }
            if six.is_some() || refused.is_some() {
                notice = refused;
            }
            six.map(|six| (name, dir, l, six))
        });
        if let Some((name, dir, l, six)) = fresh {
            // Same folder, new session (stopped and started again): what the person was controlling is gone.
            if control && shown_live.as_ref().is_some_and(|(d, old)| *d == dir && old.session != l.session) {
                control = false;
                say.clear();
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
                if control && !say.acked {
                    format!("doppeldesk view: taking control of the {name}...{lost}")
                } else if control {
                    format!("doppeldesk view: CONTROL of the {name}, the agent is stopped: your clicks and keys go to it{lost}.  ctrl+]: end control and hand back to the agent")
                } else if let Some(h) = &hold {
                    match (h.person, &h.reason) {
                        (true, _) => format!("doppeldesk view: {name}: a person at another viewer has control, the agent is stopped{lost}.  q: quit"),
                        (false, reason) => format!(
                            "doppeldesk view: the agent asks for you: {}{lost}.  ctrl+]: take control (ctrl+] again ends it and hands back)  q: quit",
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
        let line: String = with_notice(notice, status).chars().take(cols as usize - 1).collect();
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
        let ack: Option<ControlAck> = doppel_proto::read_capped(&dir.join(CTL_ACK_NAME), doppel_proto::SMALL_MAX).ok().and_then(|t| serde_json::from_slice(&t).ok());
        // Batch numbers are each viewer's own: an answer to another viewer's batch of the same number is not this
        // one's. A guest from before that names no viewer.
        if let Some(a) = ack.filter(|a| a.seq == s && (a.viewer == say.viewer || a.viewer == 0)) {
            *outstanding = None;
            if let Some(e) = a.error {
                // Shown on the status line (in `doppel view`, of a terminal): the file is the agent desktop's, so
                // it is made plain text first, like a reason.
                *problem = Some(doppel_proto::plain(&e, 300));
                pending.clear(); // typed while that one failed: it would land somewhere unexpected
                return;
            }
            if a.held.is_some() {
                say.held = a.held;
            }
            if a.over.is_some() {
                say.over = a.over;
            }
            say.hovers = a.hovers;
            if say.hold {
                // In control only when the guest says so. One that names no viewer is from before turns: it would
                // run the input while the agent goes on acting, so control is not taken.
                (say.acked, say.token) = (a.holder == say.viewer && a.token != 0, a.token);
                if !say.acked {
                    *problem = Some(if a.viewer == 0 {
                        "this session's helper is from an older doppeldesk and cannot stop the agent while you are in control; control was not taken (start the session again with this version)".into()
                    } else {
                        "the agent desktop did not give this viewer control".into()
                    });
                    pending.clear();
                    return;
                }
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
        // The token of this viewer's control goes with all of it, the hand-back too; "done" without control has none.
        let token = say.token;
        let batch = Control { seq: *seq + 1, session, expires_ms, actions: pending[..n].to_vec(), viewer: say.viewer, hold: say.hold, release, token };
        match encode_control(&batch) {
            Ok(raw) => {
                match write_in_place(&dir.join(CTL_NAME), &raw) {
                    Ok(()) => {
                        *seq += 1;
                        *outstanding = Some((*seq, Instant::now()));
                        pending.drain(..n);
                        say.last = Some(Instant::now());
                        if release {
                            (say.release, say.token) = (false, 0);
                        }
                    }
                    // Nothing reached the guest: the agent is not stopped and no input went. Say so; the caller
                    // goes back to watching (a hand-back that could not be written is tried again).
                    Err(e) => {
                        *problem = Some(format!("could not write to the agent desktop's input file ({CTL_NAME}): {e}"));
                        pending.clear();
                    }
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
    serde_json::from_slice(&doppel_proto::read_capped(&dir.join(live_meta_name(jpeg)), doppel_proto::SMALL_MAX).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::{SlotSeen, View, choose_slot, parse_cell_reply, start_slot};
    use std::time::Duration;

    /// A viewer is in control only once the guest answered its hold; a batch that cannot be written, or that the
    /// guest refuses, is a problem to show and leaves it watching.
    #[test]
    fn control_starts_only_when_the_guest_answered_the_hold() {
        use super::{Say, send_control};
        use doppel_proto::{CTL_ACK_NAME, CTL_NAME, ControlAck, decode_control};
        let dir = std::env::temp_dir().join(format!("doppel-say-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut pending, mut outstanding, mut seq, mut problem) = (Vec::new(), None, 100u64, None);
        // No input file to write to: nothing reached the guest, and it says so.
        let mut say = Say::of(7);
        say.turn(true);
        send_control(&dir, 1, &mut pending, &mut outstanding, &mut seq, &mut problem, &mut say);
        assert!(problem.as_deref().is_some_and(|p| p.starts_with("could not write to the agent desktop's input file")), "{problem:?}");
        assert!(!say.acked && outstanding.is_none() && seq == 100);
        // Written: asked for (token 0), not in control yet.
        std::fs::write(dir.join(CTL_NAME), vec![b' '; doppel_proto::INBOX_LEN]).unwrap();
        problem = None;
        send_control(&dir, 1, &mut pending, &mut outstanding, &mut seq, &mut problem, &mut say);
        let sent = || decode_control(&std::fs::read(dir.join(CTL_NAME)).unwrap(), 0).unwrap();
        assert_eq!((sent().seq, sent().viewer, sent().hold, sent().release, sent().token), (101, 7, true, false, 0));
        assert!(!say.acked && problem.is_none());
        let ack = |a: ControlAck| std::fs::write(dir.join(CTL_ACK_NAME), serde_json::to_string(&a).unwrap()).unwrap();
        // An answer to another viewer's batch of the same number is not this one's.
        ack(ControlAck { seq: 101, viewer: 8, holder: 8, token: 5, ..Default::default() });
        send_control(&dir, 1, &mut pending, &mut outstanding, &mut seq, &mut problem, &mut say);
        assert!(!say.acked && problem.is_none() && outstanding.is_some());
        // The guest refuses (another viewer is in control): a problem, no control.
        ack(ControlAck { seq: 101, viewer: 7, holder: 8, token: 5, error: Some("another viewer is in control of this agent desktop; nothing was run".into()), ..Default::default() });
        send_control(&dir, 1, &mut pending, &mut outstanding, &mut seq, &mut problem, &mut say);
        assert!(!say.acked && problem.as_deref().is_some_and(|p| p.starts_with("another viewer")));
        // A guest from before turns answers "done" and names nobody: it does not stop the agent, so no control.
        problem = None;
        say.turn(true);
        send_control(&dir, 1, &mut pending, &mut outstanding, &mut seq, &mut problem, &mut say);
        ack(ControlAck { seq: 102, ..Default::default() });
        send_control(&dir, 1, &mut pending, &mut outstanding, &mut seq, &mut problem, &mut say);
        assert!(!say.acked && problem.as_deref().is_some_and(|p| p.contains("older doppeldesk")), "{problem:?}");
        // Leaving before control was given says nothing: no hand-back goes out for a control never had.
        say.turn(false);
        assert!(!say.release && !say.hold);
        // The guest gives it: in control from then on, and every batch of that control carries its token.
        problem = None;
        say.turn(true);
        send_control(&dir, 1, &mut pending, &mut outstanding, &mut seq, &mut problem, &mut say);
        assert!(!say.acked);
        ack(ControlAck { seq: 103, viewer: 7, holder: 7, token: 42, ..Default::default() });
        send_control(&dir, 1, &mut pending, &mut outstanding, &mut seq, &mut problem, &mut say);
        assert!(say.acked && problem.is_none());
        pending.push(doppel_proto::Action::Key { keys: "enter".into() });
        send_control(&dir, 1, &mut pending, &mut outstanding, &mut seq, &mut problem, &mut say);
        assert_eq!((sent().seq, sent().hold, sent().token, sent().actions.len()), (104, true, 42, 1));
        // The guest says the control ended (it had not heard from this viewer): a problem, back to watching.
        ack(ControlAck { seq: 104, viewer: 7, error: Some("your control of the agent desktop had ended".into()), ..Default::default() });
        send_control(&dir, 1, &mut pending, &mut outstanding, &mut seq, &mut problem, &mut say);
        assert!(problem.as_deref().is_some_and(|p| p.starts_with("your control")));
        // Handing back a control this viewer has says release once, under the same viewer id.
        problem = None;
        say.turn(true);
        send_control(&dir, 1, &mut pending, &mut outstanding, &mut seq, &mut problem, &mut say);
        ack(ControlAck { seq: 105, viewer: 7, holder: 7, token: 43, ..Default::default() });
        send_control(&dir, 1, &mut pending, &mut outstanding, &mut seq, &mut problem, &mut say);
        assert!(say.acked);
        say.turn(false);
        send_control(&dir, 1, &mut pending, &mut outstanding, &mut seq, &mut problem, &mut say);
        assert_eq!((sent().seq, sent().viewer, sent().hold, sent().release, sent().token), (106, 7, false, true, 43));
        assert!(!say.acked && !say.release);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_session_beats_only_with_its_own_fresh_beat() {
        let dir = std::env::temp_dir().join(format!("doppel-beating-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!super::beating(&dir, 9) && !super::asking(&dir), "no beat file");
        let path = dir.join(doppel_proto::GUEST_ALIVE_NAME);
        std::fs::write(&path, r#"{"session":9,"hold":{"person":false,"reason":"sign in","since_ms":5}}"#).unwrap();
        assert!(super::beating(&dir, 9) && super::asking(&dir));
        assert!(!super::beating(&dir, 8), "another session's beat");
        std::fs::write(&path, r#"{"session":9,"hold":{"person":true,"reason":null,"since_ms":5}}"#).unwrap();
        assert!(super::beating(&dir, 9) && !super::asking(&dir), "a person in control is not asked for");
        // An old beat is a dead guest's.
        let f = std::fs::File::options().write(true).open(&path).unwrap();
        f.set_modified(std::time::SystemTime::now() - Duration::from_secs(6)).unwrap();
        drop(f);
        assert!(!super::beating(&dir, 9));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_refused_frame_is_a_notice_that_fits_the_line() {
        use std::io::{Error, ErrorKind};
        let good = "\x1bP0;1;0q~~-\x1b\\".to_string();
        assert_eq!(super::frame_text(Ok(good.clone().into_bytes())), (Some(good), None));
        assert_eq!(super::frame_text(Ok(b"\x1bP0;1;0q~~\x1b\\\x1b]52;c;aGk=\x07".to_vec())), (None, Some("frame refused: not a Sixel picture")));
        assert_eq!(super::frame_text(Ok(vec![0xff, 0xfe])), (None, Some("frame refused: not a Sixel picture")));
        assert_eq!(super::frame_text(Err(Error::from(ErrorKind::InvalidData))), (None, Some("frame refused: too big")));
        // Not there yet (or held): nothing is said, it is read again.
        assert_eq!(super::frame_text(Err(Error::from(ErrorKind::NotFound))), (None, None));
        // On 80 columns the notice is whole, whatever the line says after it.
        let waiting = "doppeldesk view: waiting for a session (the agent starts one with session_start).  q: quit".to_string();
        for n in ["frame refused: not a Sixel picture", "frame refused: too big"] {
            let line: String = super::with_notice(Some(n), waiting.clone()).chars().take(79).collect();
            assert!(line.starts_with("doppeldesk view: [") && line.contains(n), "{line}");
        }
        assert_eq!(super::with_notice(None, waiting.clone()), waiting);
    }

    #[test]
    fn an_answers_error_is_made_plain_before_it_is_shown() {
        use super::{CTL_ACK_NAME, Say, send_control};
        use std::time::Instant;
        let dir = std::env::temp_dir().join(format!("doppel-ackerr-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut pending, mut outstanding, mut seq, mut problem) = (vec![], Some((7u64, Instant::now())), 7u64, None);
        let mut say = Say::of(5);
        let ack = doppel_proto::ControlAck { seq: 7, error: Some("no\x1b]52;c;aGk=\x07\nway\r\u{9b}2J".into()), viewer: 5, ..Default::default() };
        std::fs::write(dir.join(CTL_ACK_NAME), serde_json::to_string(&ack).unwrap()).unwrap();
        send_control(&dir, 9, &mut pending, &mut outstanding, &mut seq, &mut problem, &mut say);
        let p = problem.unwrap();
        assert!(p.starts_with("no") && p.contains("way") && !p.chars().any(|c| c.is_control()), "{p:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_beat_file_too_big_is_no_beat() {
        let dir = std::env::temp_dir().join(format!("doppel-bigbeat-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(super::beat_modified(&dir).unwrap_err().kind(), std::io::ErrorKind::NotFound);
        let path = dir.join(doppel_proto::GUEST_ALIVE_NAME);
        std::fs::write(&path, r#"{"session":9,"hold":null}"#).unwrap();
        assert!(super::beat_modified(&dir).is_ok() && super::beating(&dir, 9));
        std::fs::write(&path, " ".repeat(super::ALIVE_MAX as usize + 1)).unwrap();
        assert_eq!(super::beat_modified(&dir).unwrap_err().kind(), std::io::ErrorKind::NotFound, "new, but not a beat");
        assert!(!super::beating(&dir, 9));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_frames_announcement_and_an_answer_are_read_up_to_a_limit() {
        use super::{CTL_ACK_NAME, Say, send_control};
        use std::time::Instant;
        let dir = std::env::temp_dir().join(format!("doppel-small-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let live = r#"{"frame":3,"width":8,"height":6,"screen_width":80,"screen_height":60,"jpeg":true,"action":null,"session":9}"#;
        let pad = " ".repeat(doppel_proto::SMALL_MAX as usize);
        std::fs::write(dir.join(doppel_proto::live_meta_name(true)), live).unwrap();
        assert_eq!(super::read_live(&dir, true).map(|l| l.frame), Some(3));
        std::fs::write(dir.join(doppel_proto::live_meta_name(true)), format!("{live}{pad}")).unwrap();
        assert!(super::read_live(&dir, true).is_none(), "valid JSON, but far bigger than an announcement");
        // An answer to a viewer that is too big is no answer: the batch stays outstanding (and times out).
        let (mut pending, mut outstanding, mut seq, mut problem) = (vec![], Some((7u64, Instant::now())), 7u64, None);
        let mut say = Say::of(5);
        std::fs::write(dir.join(CTL_ACK_NAME), format!(r#"{{"seq":7,"error":"x","viewer":5,"holder":0,"token":0}}{pad}"#)).unwrap();
        send_control(&dir, 9, &mut pending, &mut outstanding, &mut seq, &mut problem, &mut say);
        assert!(outstanding.is_some() && problem.is_none());
        std::fs::write(dir.join(CTL_ACK_NAME), r#"{"seq":7,"error":"x","viewer":5,"holder":0,"token":0}"#).unwrap();
        send_control(&dir, 9, &mut pending, &mut outstanding, &mut seq, &mut problem, &mut say);
        assert!(outstanding.is_none() && problem.as_deref() == Some("x"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_guests_beat_is_read_up_to_a_limit() {
        let dir = std::env::temp_dir().join(format!("doppel-alive-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(doppel_proto::GUEST_ALIVE_NAME);
        let beat = r#"{"session":9,"hold":{"person":false,"reason":"sign\u001b[2J in","since_ms":5}}"#;
        std::fs::write(&path, beat).unwrap();
        let alive = super::read_alive(&dir).unwrap();
        assert_eq!((alive.session, alive.hold.unwrap().reason.as_deref()), (9, Some("sign [2J in")));
        // Valid JSON still, but far bigger than a beat ever is: not read into memory, no beat.
        std::fs::write(&path, format!("{beat}{}", " ".repeat(super::ALIVE_MAX as usize))).unwrap();
        assert!(super::read_alive(&dir).is_none());
        std::fs::write(&path, format!("{beat}{}", " ".repeat(super::ALIVE_MAX as usize - beat.len()))).unwrap();
        assert!(super::read_alive(&dir).is_some(), "exactly the limit is read");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn heartbeat_slots() {
        let held = |viewer, secs| Some((Some(View { beat: 5, viewer, width: 1, height: 1, jpeg: false, crop: None }), Duration::from_secs(secs)));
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
        let mine = |s| Some((Some(View { beat: 5, viewer: v, width: 1, height: 1, jpeg: false, crop: None }), Duration::from_secs(s)));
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
