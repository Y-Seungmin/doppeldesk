//! Mailbox protocol between the host (`doppel`) and the helper inside Windows Sandbox (`doppel-guest`).
//!
//! Files the host creates or renames in a mapped folder reach the guest about 20 s late, while in-place
//! writes to an existing file are seen at once. So the host overwrites one fixed file, `inbox.json`,
//! padded to [`INBOX_LEN`] bytes, and the guest treats a request as new when its `seq` is higher than the
//! last one it handled. Replies go the other way as `res-<seq>.json` (guest -> host is not delayed).
//! `inbox.json` must exist before the sandbox boots; one request is in flight at a time.
//!
//! A viewer (`doppel view`) works beside the agent without touching the inbox: it overwrites `view.json` in place
//! (also created before boot) with a heartbeat and the picture size it wants, and while the heartbeat keeps
//! changing the guest writes the screen as Sixel to `live.six` whenever it changes, announced by `live.json`.
//! When the person at the viewer takes control, their clicks and keys go through `ctl.json` (also created before
//! boot, overwritten in place, padded to [`INBOX_LEN`]) as a batch of actions with the viewer's own seq; the guest
//! runs them and answers `ctl-ack.json`, and only then may the viewer write the next batch. A viewer in control
//! says so in its batches (`Control::hold`, at least once a second, with or without input): the agent's requests are
//! refused meanwhile, until the viewer hands back (`Control::release`) or falls silent. The agent asks for the person
//! with `Action::HandOff`; whose turn it is goes out in `guest-alive.json` (`Alive::hold`) for the tray and the viewers.

use serde::{Deserialize, Serialize};

pub const INBOX_NAME: &str = "inbox.json";
pub const READY_NAME: &str = "ready.json";
pub const INBOX_LEN: usize = 4096;
pub const VIEW_NAME: &str = "view.json";
pub const VIEW_LEN: usize = 256;
/// The picture of one frame, named by its number: `live.json` names the frame, so a viewer reads the picture that
/// belongs to it, never one replaced in between. The guest keeps the last few.
pub fn live_file(frame: u64, jpeg: bool) -> String {
    format!("live-{frame:06}.{}", if jpeg { "jpg" } else { "six" })
}
pub const LIVE_META_NAME: &str = "live.json";
/// The window viewer's own pair (`doppel watch`, JPEG frames): view.json / live.json are the terminal viewer's (Sixel),
/// so both can run at once without taking each other's frames.
pub const VIEW_JPEG_NAME: &str = "view-jpeg.json";
pub const LIVE_JPEG_META_NAME: &str = "live-jpeg.json";

/// The heartbeat file of one viewer (`jpeg`: a window viewer), so several of a kind can watch at once: each beats in
/// its own file and the guest serves them all. `view.json` / `view-jpeg.json` are still read, for older viewers.
/// A viewer uses its own file only when no slot (`viewer_slot`) is free: a sandbox guest sees it about 20 s late.
pub fn viewer_file(jpeg: bool, viewer: u64) -> String {
    format!("view-{}-{viewer:016x}.json", if jpeg { "jpeg" } else { "six" })
}

/// Heartbeat slots per viewer kind, made idle with the mailbox before boot, so a viewer's beats reach a sandbox guest
/// at once (a file the host creates there shows up about 20 s late). A viewer takes a free one.
pub const VIEWER_SLOTS: usize = 4;
pub fn viewer_slot(jpeg: bool, slot: usize) -> String {
    format!("view-{}-slot{slot}.json", if jpeg { "jpeg" } else { "six" })
}

/// Whether `name` is one viewer's own file (`viewer_file`): the guest deletes those once their viewer is gone, never
/// a slot or any other file.
pub fn is_own_viewer_file(name: &str, jpeg: bool) -> bool {
    let prefix = if jpeg { "view-jpeg-" } else { "view-six-" };
    name.strip_prefix(prefix)
        .and_then(|rest| rest.strip_suffix(".json"))
        .is_some_and(|id| id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Whether `name` is a heartbeat file of the viewer kind (`viewer_file`, or the older shared one).
pub fn is_viewer_file(name: &str, jpeg: bool) -> bool {
    let (shared, prefix) = if jpeg { (VIEW_JPEG_NAME, "view-jpeg-") } else { (VIEW_NAME, "view-six-") };
    name == shared || (name.starts_with(prefix) && name.ends_with(".json"))
}

/// The frame announcement of the viewer kind.
pub fn live_meta_name(jpeg: bool) -> &'static str {
    if jpeg { LIVE_JPEG_META_NAME } else { LIVE_META_NAME }
}
/// The frame for a window viewer (`doppel watch`): full colour instead of Sixel.
/// The MCP client's name (`clientInfo.name`, e.g. "claude-code"), written by the server at session start, so a
/// viewer can tell which agent is driving.
pub const AGENT_NAME: &str = "agent.txt";
/// The MCP server's process id, written next to (not in) a Sandbox session's mailbox, where the Sandbox cannot write:
/// its `ready.json` stays behind when the session ends, so the tray counts the session as running only while this
/// process lives.
pub const SERVER_PID_NAME: &str = "server.pid";
/// Rewritten by the guest every GUEST_BEAT while it runs (guest -> host is not delayed), so the tray can tell an agent's
/// Sandbox still running from one the person opened by hand after closing the agent's.
pub const GUEST_ALIVE_NAME: &str = "guest-alive.json";
pub const GUEST_BEAT: std::time::Duration = std::time::Duration::from_secs(2);
pub const CTL_NAME: &str = "ctl.json";
pub const CTL_ACK_NAME: &str = "ctl-ack.json";

/// A batch of input from the person at the viewer. Only click, drag, type_text, key and scroll are run.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Control {
    pub seq: u64,
    /// The session (`Live::session`) the person was looking at; the guest runs the batch only if it is its own, so
    /// input meant for a stopped session never reaches the next one started in the same folder.
    #[serde(default)]
    pub session: u64,
    /// Unix time in ms after which the viewer has given up on this batch: inputs not started by then are not run.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub expires_ms: u64,
    pub actions: Vec<Action>,
    /// Which viewer run sent this (its `View::viewer`): control belongs to one viewer, and only that one can keep it
    /// or end it. 0: a viewer older than this.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub viewer: u64,
    /// The person at this viewer is in control: the agent's requests are refused until `release`, or until this
    /// viewer has not said so for a few seconds.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hold: bool,
    /// The person hands the desktop back: ends this viewer's control and answers the agent's request for them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub release: bool,
    /// With `hold`: 0 asks for control (such a batch carries no input); otherwise the token the guest gave this
    /// viewer's control (`ControlAck::token`). A batch with the token of a control that has ended is not run.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub token: u64,
}

/// The longest reason `hand_off` shows the person, in characters.
pub const REASON_MAX: usize = 200;

/// Text from the agent (or from a file anyone could write) made plain before a person is shown it in a terminal
/// line, a window or a balloon: every control character (CR, LF, ESC, tab, C1...), every character that is not
/// drawn or turns the text around (zero-width, bidirectional marks and overrides, line separators) and every kind
/// of space becomes one space, runs of them become one, and the text is cut to `max` characters.
pub fn plain(text: &str, max: usize) -> String {
    let mut out = String::new();
    for c in text.chars() {
        let hidden = matches!(c as u32, 0x00AD | 0x061C | 0x180E | 0x200B..=0x200F | 0x2028..=0x202E | 0x2060..=0x206F | 0xFEFF | 0xFFF9..=0xFFFB | 0xE0000..=0xE007F);
        if c.is_control() || c.is_whitespace() || hidden {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
        } else {
            out.push(c);
        }
    }
    let cut: String = out.trim_end().chars().take(max).collect();
    cut.trim_end().to_string()
}

/// What the guest writes into `guest-alive.json` every GUEST_BEAT, and at once when `hold` changes.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Alive {
    pub session: u64,
    /// Whose turn it is, when not the agent's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<Hold>,
}

/// A turn that is not the agent's: a person in control at a viewer, or the agent waiting for the person it asked for.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Hold {
    /// A viewer is in control (else the agent asked and waits).
    pub person: bool,
    /// What the agent asked the person for, if it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Unix time in ms the state began.
    pub since_ms: u64,
}

/// The guest's answer: the last control batch it ran.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct ControlAck {
    pub seq: u64,
    /// The first input of the batch that failed, if any (the ones after it were not run).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The viewer whose batch this answers (`Control::viewer`): batch numbers are each viewer's own. A guest from
    /// before control belonged to a viewer leaves it out (0); such a guest does not stop the agent either.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub viewer: u64,
    /// The viewer in control after this batch (0: nobody), and the token of that control. A viewer is in control
    /// only while this names it.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub holder: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub token: u64,
    /// The batch began a drag on a window's frame (`DragLive`): the window it holds. The viewer draws where the
    /// window is going at once; the picture shows it there a moment later.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<Held>,
    /// What is under the point the batch asked about last (`Action::Hover`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub over: Option<Over>,
    /// This guest answers `Action::Hover`. An older one cannot read a batch that holds one and would leave it
    /// without an answer, so a viewer sends none until an answer has said this.
    #[serde(default, skip_serializing_if = "is_false")]
    pub hovers: bool,
}

/// What a point of the agent desktop (`at`) is of the window there, as a press there would be taken (`part`:
/// what WM_NCHITTEST calls it; 0 where there is no window, or one that takes no input now). A viewer shows the
/// pointer for it: sizing arrows over a border that sizes.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Default)]
pub struct Over {
    pub at: [i32; 2],
    pub part: isize,
}

/// A window held by its frame for a drag: where it was when the drag began (x, y, w, h), by which part it is held
/// (what WM_NCHITTEST calls it), how far its borders may size it (`dragged`'s limits), and how far inside its
/// rectangle the frame that shows is (left, top, right, bottom).
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Default)]
pub struct Held {
    pub start: [i32; 4],
    pub part: isize,
    pub limits: [i32; 4],
    #[serde(default)]
    pub inset: [i32; 4],
    /// Where the press of that drag was: the answer may come when the next drag has begun.
    #[serde(default)]
    pub from: [i32; 2],
}

impl Held {
    /// The frame that shows (left, top, right, bottom) once the pointer is (dx, dy) from where the drag began.
    pub fn shows(&self, dx: i32, dy: i32) -> Option<[i32; 4]> {
        let [x, y, w, h] = dragged(self.start, self.part, dx, dy, self.limits)?.map(i64::from);
        let [l, t, r, b] = self.inset.map(i64::from);
        let fit = |v: i64| v.clamp(i32::MIN as i64, i32::MAX as i64) as i32;
        Some([fit(x + l), fit(y + t), fit(x + w - r), fit(y + h - b)])
    }
}

/// Where a window at `at` (x, y, w, h) is after its frame's `part` was dragged by (dx, dy): the title bar moves
/// it, a border or corner sizes it, never past `limits` (the least width and height, the most width and height).
/// None for a part that is not dragged this way.
pub fn dragged(at: [i32; 4], part: isize, dx: i32, dy: i32, limits: [i32; 4]) -> Option<[i32; 4]> {
    // Which of its edges go with the pointer: left, top, right, bottom.
    let (l, t, r, b) = match part {
        2 => (1, 1, 1, 1),  // HTCAPTION
        10 => (1, 0, 0, 0), // HTLEFT
        11 => (0, 0, 1, 0), // HTRIGHT
        12 => (0, 1, 0, 0), // HTTOP
        13 => (1, 1, 0, 0), // HTTOPLEFT
        14 => (0, 1, 1, 0), // HTTOPRIGHT
        15 => (0, 0, 0, 1), // HTBOTTOM
        16 => (1, 0, 0, 1), // HTBOTTOMLEFT
        17 => (0, 0, 1, 1), // HTBOTTOMRIGHT
        _ => return None,
    };
    let [x, y, w, h] = at.map(i64::from);
    let [min_w, min_h, max_w, max_h] = limits.map(i64::from);
    let (dx, dy) = (dx as i64, dy as i64);
    let (mut left, mut top, mut right, mut bottom) = (x + l * dx, y + t * dy, x + w + r * dx, y + h + b * dy);
    // The edge that was dragged stops where the window would get too small or too big; the other one stays.
    if l != r {
        let w = (right - left).clamp(min_w, max_w.max(min_w));
        if l == 1 { left = right - w } else { right = left + w }
    }
    if t != b {
        let h = (bottom - top).clamp(min_h, max_h.max(min_h));
        if t == 1 { top = bottom - h } else { bottom = top + h }
    }
    let fit = |v: i64| v.clamp(i32::MIN as i64, i32::MAX as i64) as i32;
    Some([fit(left), fit(top), fit(right - left), fit(bottom - top)])
}


/// Bytes for `ctl.json` (always [`INBOX_LEN`] long); an error if the batch does not fit.
pub fn encode_control(c: &Control) -> Result<Vec<u8>, String> {
    let mut body = serde_json::to_vec(c).map_err(|e| e.to_string())?;
    if body.len() > INBOX_LEN {
        return Err(format!("control batch is {} bytes, the file holds {}", body.len(), INBOX_LEN));
    }
    body.resize(INBOX_LEN, b' ');
    Ok(body)
}

/// A batch newer than `done`, or None (idle file, old batch, or caught mid-write).
pub fn decode_control(raw: &[u8], done: u64) -> Option<Control> {
    let text = String::from_utf8_lossy(raw);
    let c: Control = serde_json::from_str(text.trim_matches(|c: char| c == '\0' || c.is_whitespace())).ok()?;
    (c.seq > done).then_some(c)
}

/// What the viewer writes into `view.json`. `beat` goes up about once a second while it runs; the picture is fit
/// inside `width` x `height` pixels.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Default)]
pub struct View {
    pub beat: u64,
    /// Different for every viewer run (`fresh_id`): a new one gets a picture even when the screen has not changed.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub viewer: u64,
    pub width: u32,
    pub height: u32,
    /// JPEG frames (a window viewer) instead of Sixel (the terminal viewer); see `live_file`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub jpeg: bool,
    /// A window viewer that has zoomed in: only this part of the agent desktop (x, y, w, h in its pixels), fit
    /// inside `width` x `height` without growing it, so the part stays sharp. The guest cuts it to the screen
    /// and says what it sent (`Live::crop`); it sends the whole desktop when several window viewers watch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<[i32; 4]>,
}

/// The last thing done on the agent desktop, so a viewer can show it: a pointer moving to (x, y), a line of text.
/// `n` goes up with every action. Coordinates are agent desktop pixels; actions without a point leave them out.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct LastAction {
    pub n: u64,
    /// click, right_click, double_click, type, key, scroll, drag, launch, set_value
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<i32>,
    /// The control acted on (left, top, right, bottom), when known (actions by ref).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<[i32; 4]>,
    /// What was typed, the key chord, the program, or the control's name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// The numbers (`n`) of the last actions the desktop could not do (the agent's call ended in an error),
    /// the newest first, at most `FAILED_KEPT`. An action is told before it is made, so that a viewer's
    /// pointer goes there with it; that it failed is told after it, with the same action and still with
    /// those after it: a viewer that looks only when the next action has begun learns of it all the same.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<u64>,
}

/// How many of the actions that failed are told on (`LastAction::failed`), and looked at by a viewer.
pub const FAILED_KEPT: usize = 8;

impl LastAction {
    /// Whether this action itself is one of those that failed.
    pub fn is_failed(&self) -> bool {
        self.failed.iter().take(FAILED_KEPT).any(|n| *n == self.n)
    }
}

/// What the guest writes into `live.json` after each new frame, and when the last action changes.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Live {
    pub frame: u64,
    pub width: u32,
    pub height: u32,
    /// The agent desktop's own size, to turn a point on the picture into desktop pixels.
    #[serde(default)]
    pub screen_width: u32,
    #[serde(default)]
    pub screen_height: u32,
    #[serde(default)]
    pub jpeg: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<LastAction>,
    /// Different for every guest run (`fresh_id`): tells a restarted session in the same folder from the old one.
    #[serde(default)]
    pub session: u64,
    /// The minimized windows (at most MINIMIZED_MAX): the agent desktop has no taskbar, so a viewer offers them
    /// to the person in control, to bring back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub minimized: Vec<Minimized>,
    /// The windows in the picture, front to back (at most WINDOWS_MAX): on the hidden desktop the ones that
    /// were drawn into it, each where it was drawn. A window viewer follows the front one and draws its own
    /// backdrop where none of them is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<WinRect>,
    /// The part of the agent desktop the picture shows (x, y, w, h), when not all of it (`View::crop`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<[i32; 4]>,
    /// The picture was put together of the windows told (`windows`), on a plain ground of the guest's own where
    /// none of them is (the hidden desktop draws no wallpaper): there a window viewer may draw its own backdrop.
    #[serde(default, skip_serializing_if = "is_false")]
    pub composed: bool,
    /// Where the caret of the window in front is (left, top, right, bottom, agent desktop pixels), while a person
    /// has control: a window viewer draws what the person's IME is composing there. Only the place, never text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caret: Option<[i32; 4]>,
}

/// A window in the picture: the part of its frame that is on the screen (left, top, right, bottom), a number
/// that stays the same while it is the same window (its handle; told apart by it, never used to act), and what
/// kind of window it is.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Default)]
pub struct WinRect {
    pub rect: [i32; 4],
    #[serde(default, skip_serializing_if = "is_zero")]
    pub id: u64,
    #[serde(default, skip_serializing_if = "WinKind::is_normal")]
    pub kind: WinKind,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum WinKind {
    #[default]
    Normal,
    Menu,
    Tooltip,
}

impl WinKind {
    fn is_normal(&self) -> bool {
        *self == WinKind::Normal
    }

    /// By the window's class: a menu (`#32768`) and a tooltip are Windows' own classes; anything else is a
    /// window like any other.
    pub fn of_class(class: &str) -> WinKind {
        match class {
            "#32768" => WinKind::Menu,
            "tooltips_class32" => WinKind::Tooltip,
            _ => WinKind::Normal,
        }
    }
}

pub const WINDOWS_MAX: usize = 64;

/// `asked` (x, y, w, h) cut to `bound` (x0, y0, x1, y1); None when nothing of it is inside.
pub fn clamp_rect(asked: [i32; 4], bound: [i32; 4]) -> Option<[i32; 4]> {
    let [x, y, w, h] = asked;
    let (x0, y0) = (x.max(bound[0]), y.max(bound[1]));
    let (x1, y1) = (x.saturating_add(w).min(bound[2]), y.saturating_add(h).min(bound[3]));
    (x1 > x0 && y1 > y0).then_some([x0, y0, x1 - x0, y1 - y0])
}

/// A minimized window as the viewers are told of it: its handle on the agent desktop, its title, cut to
/// MINIMIZED_TITLE characters, and whose it is: its process's id and when that process began (FILETIME; 0 when
/// it could not be read). A viewer sends all of it back to have it restored (`Action::Window`); the guest takes
/// none of it on trust, and restores only the window that still is all of that: the button a person pressed was
/// drawn for that window, and a handle and a title are used again by another program's window.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Minimized {
    pub hwnd: u64,
    pub title: String,
    #[serde(default)]
    pub pid: u32,
    #[serde(default)]
    pub began: u64,
}

pub const MINIMIZED_MAX: usize = 8;
pub const MINIMIZED_TITLE: usize = 60;

impl Live {
    /// What tells one frame from another: the frame number alone restarts at 1 when a session in the same folder
    /// is started again.
    pub fn key(&self) -> (u64, u64) {
        (self.session, self.frame)
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// The most that is read of a small control or state file of the mailbox (a request, an answer to a viewer, a
/// beat, a frame's announcement: all well under 5 KB).
pub const SMALL_MAX: u64 = 64 * 1024;
/// The most that is read of a reply to a request (`res-<seq>.json`; the biggest are trees of a few 100 KB).
pub const REPLY_MAX: u64 = 16 * 1024 * 1024;
/// The most that is read of a picture (a screenshot, a live frame).
pub const PICTURE_MAX: u64 = 64 * 1024 * 1024;

/// All of what `f` holds, when that is at most `max` bytes. The mailbox is written from the agent desktop, and a
/// Sandbox guest can put anything there: no file of it is read into memory without a limit. A bigger one is an
/// error (`InvalidData`), never a cut-off read: half a file would be taken for the whole.
pub fn read_capped_from(f: impl std::io::Read, max: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut raw = Vec::new();
    f.take(max + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 > max {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("the file is bigger than the {max} bytes read of it")));
    }
    Ok(raw)
}

/// `read_capped_from` for the file at `path`.
pub fn read_capped(path: &std::path::Path, max: u64) -> std::io::Result<Vec<u8>> {
    read_capped_from(std::fs::File::open(path)?, max)
}

/// Whether `s` is one Sixel picture and nothing else: `ESC P` parameters `q` data `ESC \`, the data only of what
/// Sixel data is made of (sixels `?`..`~`, digits, `;`, and `# $ - ! "`). `doppel view` writes a frame to the
/// person's terminal as it is, so anything else in it (another escape sequence such as OSC 52 or a title, a
/// control character, a second string) would be run by that terminal: such a frame is not shown.
pub fn sixel_ok(s: &[u8]) -> bool {
    let Some(body) = s.strip_prefix(b"\x1bP").and_then(|b| b.strip_suffix(b"\x1b\\")) else { return false };
    let Some(q) = body.iter().position(|&c| c == b'q') else { return false };
    body[..q].iter().all(|c| c.is_ascii_digit() || *c == b';')
        && body[q + 1..].iter().all(|&c| matches!(c, b'?'..=b'~' | b'0'..=b'9' | b';' | b'#' | b'$' | b'-' | b'!' | b'"'))
}

/// Unix time in ms, for `Request::expires_ms`.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// A number that differs between runs and processes (never 0), for `View::viewer` and `Live::session`.
pub fn fresh_id() -> u64 {
    // The clock ticks in 100 ns on Windows, so two calls can read the same time: a counter tells them apart.
    static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
    (nanos.wrapping_add(n.wrapping_mul(0x9E37_79B9_7F4A_7C15)) ^ (std::process::id() as u64).rotate_left(40)) | 1
}

pub fn encode_view(v: &View) -> Vec<u8> {
    let mut body = serde_json::to_vec(v).unwrap_or_default();
    body.resize(VIEW_LEN, b' ');
    body
}

/// None for the idle file written before boot, or one caught mid-write.
pub fn decode_view(raw: &[u8]) -> Option<View> {
    let text = String::from_utf8_lossy(raw);
    serde_json::from_str::<View>(text.trim_matches(|c: char| c == '\0' || c.is_whitespace())).ok().filter(|v| v.beat > 0)
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    Ping,
    Screenshot {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scale: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        quality: Option<u8>,
        /// Only this part (x, y, w, h): screen pixels, or relative to `window` when that is given.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        region: Option<[i32; 4]>,
        /// Only this window's rectangle (title substring, front-most match).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window: Option<String>,
    },
    Click {
        x: i32,
        y: i32,
        #[serde(default)]
        button: Button,
        #[serde(default)]
        double: bool,
        /// From a viewer: the second press of a double click whose first click was sent already (a person's
        /// double click arrives as a click and then this). Where clicks are posted messages it is the
        /// double-click message and the release only; where they are real input it is one more click, which the
        /// system itself makes a double click.
        #[serde(default, skip_serializing_if = "is_false")]
        second: bool,
    },
    /// Unicode text into the focused control. The host splits long text over several requests.
    TypeText { text: String },
    /// One key chord, parsed by [`parse_chord`].
    Key { keys: String },
    /// Wheel notches at (x, y); positive `dy` scrolls down.
    Scroll { x: i32, y: i32, dy: i32 },
    /// Press at (from_x, from_y), move to (to_x, to_y) in small steps, release.
    Drag {
        from_x: i32,
        from_y: i32,
        to_x: i32,
        to_y: i32,
        #[serde(default)]
        button: Button,
    },
    /// A left drag a person makes at a viewer, passed on while it is made, so that a window dragged by its title
    /// bar or border follows the pointer: `begin` once the press has moved, `move` for each place after it,
    /// `end` at the release. All carry where the press was (`from`: it names the drag) and where the pointer is
    /// now. A drag that began anywhere else (a slider, a selection) is made whole at its `end`, like `Drag`.
    DragLive {
        from_x: i32,
        from_y: i32,
        to_x: i32,
        to_y: i32,
        part: DragPart,
    },
    /// From a viewer whose person is in control: what is under the pointer at (x, y)? Nothing is pressed or
    /// moved; the answer is `ControlAck::over`. Only for a guest that says it answers (`ControlAck::hovers`).
    Hover { x: i32, y: i32 },
    Launch {
        command: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        args: Vec<String>,
    },
    ListWindows,
    /// Click the element a ui_tree ref names (`@4.12`): its own action when it has one, else a pointer click.
    ClickRef {
        #[serde(rename = "ref")]
        target: String,
        #[serde(default)]
        button: Button,
        #[serde(default)]
        double: bool,
    },
    /// Put a value into the element a ref names (Value pattern).
    SetValue {
        #[serde(rename = "ref")]
        target: String,
        value: String,
    },
    ClipboardGet,
    /// The agent asks for the person (`reason`), takes that back (`cancel`), or with neither asks whose turn it is.
    /// The one request answered while it is not the agent's turn.
    HandOff {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        cancel: bool,
        /// session_stop is about to stop the session: when it is the agent's turn, no viewer is given control from
        /// now on (`closing` in the reply). In one request with the answer, so nobody takes control in between.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        stop: bool,
    },
    /// `append`: add to the text already there (the host sends long text in pieces).
    ClipboardSet {
        text: String,
        #[serde(default)]
        append: bool,
    },
    /// Wait until the screen has not changed for `quiet_ms` (a blinking caret aside), at most `timeout_ms`.
    WaitIdle { quiet_ms: u32, timeout_ms: u32 },
    /// Wait until the window whose title contains `window` (front-most match) is more than one colour in a picture,
    /// at most `timeout_ms`: one that has just opened may not have drawn itself yet. Answers `painted` (false when
    /// the time ran out; left out when the window is not there) and `waited_ms`.
    WaitPainted { window: String, timeout_ms: u32 },
    /// UI Automation tree. `window`: title substring (default the foreground window); `depth` default 6;
    /// `find`: only the controls whose name or id contains this, searched through the whole window.
    UiTree {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        depth: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        find: Option<String>,
        /// Tree mode: also list controls UI Automation reports as offscreen (left out by default).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        offscreen: bool,
    },
    /// Restore, minimize, maximize, raise, close or move a top-level window found by title substring; `rect`
    /// (x, y, w, h) only for `move`. The guest reads the window back and fails when it did not change.
    Window {
        window: String,
        /// The very window meant, by its handle, with `window` its title as it was told (`Minimized`): not
        /// looked for by title then. The guest acts only on a window of its own desktop that has both, and
        /// restores it only while it is minimized.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hwnd: Option<u64>,
        /// With `hwnd`: whose window it was when it was told (`Minimized::pid`, `Minimized::began`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        owner: Option<(u32, u64)>,
        op: WindowOp,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rect: Option<[i32; 4]>,
    },
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum WindowOp {
    Restore,
    Minimize,
    Maximize,
    Front,
    Close,
    Move,
}

impl WindowOp {
    pub fn name(self) -> &'static str {
        match self {
            WindowOp::Restore => "restore",
            WindowOp::Minimize => "minimize",
            WindowOp::Maximize => "maximize",
            WindowOp::Front => "front",
            WindowOp::Close => "close",
            WindowOp::Move => "move",
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Button {
    #[default]
    Left,
    Right,
    Middle,
}

/// Which part of a drag a `DragLive` is.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum DragPart {
    Begin,
    Move,
    End,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Request {
    pub seq: u64,
    /// Unix time in ms after which the host no longer waits: the guest does not start the request then (0: no limit).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub expires_ms: u64,
    #[serde(flatten)]
    pub action: Action,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Response {
    pub seq: u64,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Action-specific fields (file name of a screenshot, timings, ...).
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub data: serde_json::Map<String, serde_json::Value>,
}

/// The empty inbox written before boot.
pub fn empty_inbox() -> Vec<u8> {
    pad(br#"{"seq":0}"#.to_vec())
}

/// Bytes the host writes over `inbox.json` (always exactly [`INBOX_LEN`] long).
pub fn encode_inbox(req: &Request) -> Result<Vec<u8>, String> {
    let body = serde_json::to_vec(req).map_err(|e| e.to_string())?;
    if body.len() > INBOX_LEN {
        return Err(format!("request is {} bytes, inbox holds {}", body.len(), INBOX_LEN));
    }
    Ok(pad(body))
}

/// What the host leaves in `inbox.json` once request `seq` was answered: no action and nothing the request
/// carried (a value, a typed text), only its number and when it was sent (unix ms; the tray tells from it when
/// the agent last acted). To the guest it is no request: it has done `seq`.
pub fn answered_inbox(seq: u64, sent_ms: u64) -> Vec<u8> {
    pad(format!(r#"{{"seq":{seq},"sent_ms":{sent_ms}}}"#).into_bytes())
}

pub enum Inbox {
    /// Nothing new: seq not above `done`, or the file is mid-write / unreadable.
    Idle,
    New(Request),
    /// seq is new but the action is unknown or malformed; reply with an error so the host does not hang.
    Bad { seq: u64, error: String },
}

/// What the guest makes of the inbox text, given the last seq it handled.
pub fn decode_inbox(raw: &[u8], done: u64) -> Inbox {
    let text = String::from_utf8_lossy(raw);
    let text = text.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else { return Inbox::Idle };
    let Some(seq) = value.get("seq").and_then(|s| s.as_u64()) else { return Inbox::Idle };
    if seq <= done {
        return Inbox::Idle;
    }
    match serde_json::from_value::<Request>(value) {
        Ok(req) => Inbox::New(req),
        Err(e) => Inbox::Bad { seq, error: e.to_string() },
    }
}

/// A virtual key and whether it needs `KEYEVENTF_EXTENDEDKEY`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Key {
    pub vk: u16,
    pub extended: bool,
}

const MODIFIERS: [&str; 4] = ["ctrl", "shift", "alt", "win"];

fn key_by_name(name: &str) -> Option<Key> {
    let plain = |vk| Some(Key { vk, extended: false });
    let ext = |vk| Some(Key { vk, extended: true });
    let b = name.as_bytes();
    if b.len() == 1 && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit()) {
        return plain(b[0].to_ascii_uppercase() as u16);
    }
    if let Some(n) = name.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()).filter(|n| (1..=24).contains(n)) {
        return plain(0x6F + n);
    }
    match name {
        "ctrl" | "control" => plain(0x11),
        "shift" => plain(0x10),
        "alt" => plain(0x12),
        "win" | "super" | "meta" | "cmd" => ext(0x5B),
        "enter" | "return" => plain(0x0D),
        "esc" | "escape" => plain(0x1B),
        "tab" => plain(0x09),
        "space" => plain(0x20),
        "backspace" => plain(0x08),
        "delete" | "del" => ext(0x2E),
        "insert" | "ins" => ext(0x2D),
        "home" => ext(0x24),
        "end" => ext(0x23),
        "pageup" | "pgup" => ext(0x21),
        "pagedown" | "pgdn" => ext(0x22),
        "left" => ext(0x25),
        "up" => ext(0x26),
        "right" => ext(0x27),
        "down" => ext(0x28),
        "capslock" => plain(0x14),
        "printscreen" | "prtsc" => ext(0x2C),
        "menu" | "apps" => ext(0x5D),
        "pause" => plain(0x13),
        ";" => plain(0xBA),
        "=" | "plus" => plain(0xBB),
        "," => plain(0xBC),
        "-" | "minus" => plain(0xBD),
        "." => plain(0xBE),
        "/" => plain(0xBF),
        "`" => plain(0xC0),
        "[" => plain(0xDB),
        "\\" => plain(0xDC),
        "]" => plain(0xDD),
        "'" => plain(0xDE),
        _ => None,
    }
}

/// "ctrl+shift+s" -> keys in press order. Modifiers first, then at most one other key; release is the reverse.
/// Whether a chord is a standard copy, cut or paste shortcut (ctrl+c/x/v, ctrl+insert, shift+insert, shift+delete),
/// which on the hidden desktop reads or replaces the user's own clipboard.
pub fn touches_clipboard(chord: &str) -> bool {
    let Ok(keys) = parse_chord(chord) else { return false };
    let has = |vk: u16| keys.iter().any(|k| k.vk == vk);
    let (ctrl, shift) = (has(0x11), has(0x10));
    (ctrl && (has(0x43) || has(0x58) || has(0x56) || has(0x2D))) || (shift && (has(0x2D) || has(0x2E)))
}

pub fn parse_chord(chord: &str) -> Result<Vec<Key>, String> {
    let parts: Vec<String> = chord.split('+').map(|p| p.trim().to_ascii_lowercase()).collect();
    let mut keys = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        let key = key_by_name(p).ok_or_else(|| format!("unknown key {p:?} in {chord:?}"))?;
        let is_mod = MODIFIERS.iter().any(|m| key_by_name(m) == Some(key));
        if !is_mod && i + 1 != parts.len() {
            return Err(format!("{chord:?}: only modifiers (ctrl, shift, alt, win) may come before the last key"));
        }
        if keys.contains(&key) {
            return Err(format!("{chord:?}: {p:?} appears twice"));
        }
        keys.push(key);
    }
    Ok(keys)
}

pub fn response_name(seq: u64) -> String {
    format!("res-{seq:06}.json")
}

/// The JPEG a screenshot request leaves next to its response. The host takes only this name for that request.
pub fn shot_name(seq: u64) -> String {
    format!("shot-{seq:06}.jpg")
}

fn pad(mut body: Vec<u8>) -> Vec<u8> {
    body.resize(INBOX_LEN, b' ');
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blanked_request_file_is_no_request() {
        assert!(matches!(decode_inbox(&[b' '; INBOX_LEN], 0), Inbox::Idle));
        // What the host leaves of an answered request: the guest has done that number.
        let left = answered_inbox(7, 1_700_000_000_000);
        assert_eq!(left.len(), INBOX_LEN);
        assert!(matches!(decode_inbox(&left, 7), Inbox::Idle) && matches!(decode_inbox(&left, 9), Inbox::Idle));
        assert!(!String::from_utf8_lossy(&left).contains("action"));
        assert!(decode_control(&[b' '; INBOX_LEN], 0).is_none());
    }

    #[test]
    fn a_file_is_read_up_to_a_limit() {
        assert_eq!(read_capped_from(&b"12345"[..], 5).unwrap(), b"12345");
        assert_eq!(read_capped_from(&b""[..], 0).unwrap(), b"");
        let e = read_capped_from(&b"123456"[..], 5).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidData);
        // Endless input is not read to its end.
        assert!(read_capped_from(std::io::repeat(b'x'), 1024).is_err());
        let path = std::env::temp_dir().join(format!("doppel-capped-{}", std::process::id()));
        std::fs::write(&path, vec![b' '; 100]).unwrap();
        assert_eq!(read_capped(&path, 100).unwrap().len(), 100);
        assert!(read_capped(&path, 99).is_err());
        let _ = std::fs::remove_file(&path);
        assert_eq!(read_capped(&path, 99).unwrap_err().kind(), std::io::ErrorKind::NotFound);
    }

    #[test]
    fn only_a_sixel_picture_is_a_sixel_picture() {
        let ok = b"\x1bP0;1;0q\"1;1;2;7#0;2;0;0;0#5;2;100;0;0#5!4~$#0??-\x1b\\";
        assert!(sixel_ok(ok));
        assert!(sixel_ok(b"\x1bPq\x1b\\"));
        for bad in [
            &b""[..],
            b"~~~~",                                              // no DCS around it
            b"\x1bP0;1;0q~~~",                                    // not ended
            b"\x1bP0;1;0q~~\x1b\\\x1b]52;c;aGk=\x07",              // a clipboard write after the picture
            b"\x1bP0;1;0q~~\x1b]0;CONTROL\x07~~\x1b\\",          // a title inside
            b"\x1bP0;1;0q~~\x1b\\\x1bP0;1;0q~~\x1b\\",            // two strings
            b"\x1bP0;1;0q~~\x1b[2J~~\x1b\\",                    // a CSI inside
            b"\x1bP0;1;0q~~\n~~\x1b\\",                         // a control character
            b"\x1bP0;1;0q~~\x9d~~\x1b\\",                       // an 8-bit control (C1 OSC)
            b"\x1bP0;1;0q~~ ~~\x1b\\",                          // a space
            b"\x1bP0;1 0q~~\x1b\\",                             // parameters that are not numbers
            b"\x1bP$q\x1b\\",                                   // DECRQSS (a query), not a picture: no q after numbers
            b"\x1b]52;c;aGk=\x1b\\",
        ] {
            assert!(!sixel_ok(bad), "{:?}", String::from_utf8_lossy(bad));
        }
    }

    #[test]
    fn fresh_ids_are_never_zero_and_differ() {
        let (a, b) = (fresh_id(), fresh_id());
        assert!(a != 0 && b != 0);
        assert_ne!(a, b);
    }

    #[test]
    fn finds_copy_and_paste_chords() {
        for c in ["ctrl+c", "ctrl+x", "ctrl+v", "Ctrl+Shift+V", "ctrl+insert", "shift+insert", "shift+delete"] {
            assert!(touches_clipboard(c), "{c}");
        }
        for c in ["ctrl+s", "c", "v", "ctrl+a", "delete", "insert", "alt+f4", "ctrl+banana"] {
            assert!(!touches_clipboard(c), "{c}");
        }
    }

    #[test]
    fn viewer_files_are_told_apart_by_kind() {
        let (j, s) = (viewer_file(true, 0xab), viewer_file(false, 0xab));
        assert_eq!(j, "view-jpeg-00000000000000ab.json");
        assert!(is_viewer_file(&j, true) && !is_viewer_file(&j, false));
        assert!(is_viewer_file(&s, false) && !is_viewer_file(&s, true));
        assert!(is_viewer_file("view.json", false) && is_viewer_file("view-jpeg.json", true));
        assert!(!is_viewer_file("view-jpeg.json", false) && !is_viewer_file("live.json", false));
        assert!(is_viewer_file(&viewer_slot(true, 3), true) && is_viewer_file(&viewer_slot(false, 0), false));
        assert!(is_own_viewer_file(&j, true) && !is_own_viewer_file(&j, false));
        assert!(!is_own_viewer_file(&viewer_slot(true, 0), true) && !is_own_viewer_file("view-jpeg.json", true));
        assert!(!is_own_viewer_file("view-jpeg-notes.json", true));
    }

    #[test]
    fn frame_pictures_are_named_by_frame() {
        assert_eq!(live_file(12, true), "live-000012.jpg");
        assert_eq!(live_file(12, false), "live-000012.six");
    }

    #[test]
    fn shot_names_follow_the_request() {
        assert_eq!(shot_name(42), "shot-000042.jpg");
        assert_ne!(shot_name(42), INBOX_NAME);
    }

    #[test]
    fn plain_text_has_no_control_or_hidden_characters() {
        // What a terminal would obey: carriage return, line feed, escape sequences, backspace, bell, C1 controls.
        assert_eq!(plain("sign in\r\nOK: done\x1b[2J\x1b]0;title\x07 now\x08\u{9b}31m", 200), "sign in OK: done [2J ]0;title now 31m");
        // Hidden and direction-changing characters, and odd spaces.
        assert_eq!(plain("a\u{202e}b\u{2066}c\u{200b}d\u{feff}e\u{2028}f\u{a0}\u{3000}g\u{e0041}h", 200), "a b c d e f g h");
        assert_eq!(plain("  \t two   spaces\n\n", 200), "two spaces");
        assert!(plain("\x1b\r\n\u{202e}", 200).is_empty());
        for c in (0..=0x9f).filter_map(char::from_u32).filter(|c| c.is_control()) {
            assert_eq!(plain(&format!("a{c}b"), 200), "a b", "{:#x}", c as u32);
        }
        // Cut by characters, never in the middle of one, and no space left at the end.
        assert_eq!(plain(&"\u{d55c}".repeat(300), REASON_MAX).chars().count(), REASON_MAX);
        assert_eq!(plain("abc def", 4), "abc");
        assert_eq!(plain("plain words stay", 200), "plain words stay");
    }

    #[test]
    fn control_ack_carries_the_first_error_and_reads_old_acks() {
        let old: ControlAck = serde_json::from_str(r#"{"seq":7}"#).unwrap();
        assert_eq!(old, ControlAck { seq: 7, ..Default::default() });
        assert_eq!((old.viewer, old.holder, old.token), (0, 0, 0), "an older guest names no viewer and no holder");
        let a = ControlAck { seq: 8, error: Some("no window at 1,2".into()), viewer: 3, holder: 3, token: 99, ..Default::default() };
        assert_eq!(serde_json::from_str::<ControlAck>(&serde_json::to_string(&a).unwrap()).unwrap(), a);
        // What is under the pointer, from a guest that answers that; an older guest says neither.
        assert!(!old.hovers && old.over.is_none());
        let a = ControlAck { seq: 9, over: Some(Over { at: [640, 300], part: 11 }), hovers: true, ..Default::default() };
        let text = serde_json::to_string(&a).unwrap();
        assert!(text.contains(r#""over":{"at":[640,300],"part":11}"#) && text.contains(r#""hovers":true"#), "{text}");
        assert_eq!(serde_json::from_str::<ControlAck>(&text).unwrap(), a);
        assert_eq!(serde_json::to_string(&Action::Hover { x: 640, y: 300 }).unwrap(), r#"{"action":"hover","x":640,"y":300}"#);
    }

    #[test]
    fn round_trip_and_seq_gate() {
        let req = Request { seq: 7, expires_ms: 0, action: Action::Click { x: 350, y: 250, button: Button::Right, double: true, second: false } };
        let raw = encode_inbox(&req).unwrap();
        assert_eq!(raw.len(), INBOX_LEN);
        assert!(matches!(decode_inbox(&raw, 6), Inbox::New(r) if r == req));
        assert!(matches!(decode_inbox(&raw, 7), Inbox::Idle));
    }

    #[test]
    fn empty_and_torn_inbox_are_idle() {
        assert!(matches!(decode_inbox(&empty_inbox(), 0), Inbox::Idle));
        assert!(matches!(decode_inbox(br#"{"seq":9,"act"#, 0), Inbox::Idle));
    }

    #[test]
    fn click_defaults_to_single_left() {
        let Inbox::New(r) = decode_inbox(br#"{"seq":1,"action":"click","x":1,"y":2}"#, 0) else { panic!() };
        assert_eq!(r.action, Action::Click { x: 1, y: 2, button: Button::Left, double: false, second: false });
        // The second press of a viewer's double click; a click without it is written as before.
        let second = Action::Click { x: 1, y: 2, button: Button::Left, double: false, second: true };
        let json = serde_json::to_string(&second).unwrap();
        assert!(json.contains(r#""second":true"#) && serde_json::from_str::<Action>(&json).unwrap() == second);
        assert!(!serde_json::to_string(&r.action).unwrap().contains("second"));
    }

    #[test]
    fn a_held_window_is_told_with_the_answer_and_drawn_where_it_goes() {
        let held = Held { start: [100, 100, 800, 600], part: 2, limits: [1, 1, i32::MAX, i32::MAX], inset: [7, 0, 7, 7], from: [300, 110] };
        let a = ControlAck { seq: 9, held: Some(held), ..Default::default() };
        let json = serde_json::to_string(&a).unwrap();
        assert_eq!(serde_json::from_str::<ControlAck>(&json).unwrap(), a);
        // An answer without one is written as before.
        assert!(!serde_json::to_string(&ControlAck { seq: 9, ..Default::default() }).unwrap().contains("held"));
        // The frame that shows, moved with the pointer; by a border, only that edge.
        assert_eq!(held.shows(30, -40), Some([137, 60, 923, 653]));
        let by_left = Held { part: 10, limits: [300, 40, 1000, 700], ..held };
        assert_eq!(by_left.shows(50, 99), Some([157, 100, 893, 693]));
        assert_eq!(by_left.shows(5000, 0), Some([607, 100, 893, 693]), "it stops at the window's least width");
        assert_eq!(Held { part: 1, ..held }.shows(5, 5), None);
    }

    #[test]
    fn a_part_of_a_drag_names_itself() {
        let part = Action::DragLive { from_x: 1, from_y: 2, to_x: 3, to_y: 4, part: DragPart::Begin };
        assert_eq!(serde_json::to_string(&part).unwrap(), r#"{"action":"drag_live","from_x":1,"from_y":2,"to_x":3,"to_y":4,"part":"begin"}"#);
        let end: Action = serde_json::from_str(r#"{"action":"drag_live","from_x":1,"from_y":2,"to_x":9,"to_y":8,"part":"end"}"#).unwrap();
        assert_eq!(end, Action::DragLive { from_x: 1, from_y: 2, to_x: 9, to_y: 8, part: DragPart::End });
        // Without its part it is no drag at all: never taken for a whole one.
        assert!(serde_json::from_str::<Action>(r#"{"action":"drag_live","from_x":1,"from_y":2,"to_x":9,"to_y":8}"#).is_err());
    }

    #[test]
    fn chords_parse_in_press_order() {
        let k = parse_chord("Ctrl+Shift+S").unwrap();
        assert_eq!(k.iter().map(|k| k.vk).collect::<Vec<_>>(), [0x11, 0x10, 0x53]);
        assert_eq!(parse_chord("alt+f4").unwrap()[1].vk, 0x73);
        assert!(parse_chord("down").unwrap()[0].extended);
        assert_eq!(parse_chord("win").unwrap().len(), 1);
        assert!(parse_chord("s+ctrl").is_err());
        assert!(parse_chord("ctrl+").is_err());
        assert!(parse_chord("ctrl+ctrl").is_err());
        assert!(parse_chord("ctrl+banana").is_err());
    }

    #[test]
    fn windows_and_a_crop_are_left_out_when_there_are_none_and_older_files_still_read() {
        // What a guest and a viewer from before write: read as no windows, no crop.
        let old: Live = serde_json::from_str(r#"{"frame":3,"width":960,"height":600,"jpeg":true,"session":5}"#).unwrap();
        assert!(old.windows.is_empty() && old.crop.is_none() && !old.composed);
        assert_eq!(decode_view(br#"{"beat":4,"viewer":7,"width":960,"height":600,"jpeg":true}"#).unwrap().crop, None);
        // And what is written without them is what was written before.
        let json = serde_json::to_string(&old).unwrap();
        assert!(!json.contains("windows") && !json.contains("crop") && !json.contains("composed"), "{json}");
        let composed = Live { composed: true, ..old.clone() };
        assert_eq!(serde_json::from_str::<Live>(&serde_json::to_string(&composed).unwrap()).unwrap(), composed);
        assert!(!serde_json::to_string(&View { beat: 1, ..Default::default() }).unwrap().contains("crop"));
        let menu = WinRect { rect: [10, 20, 110, 220], id: 0x1234, kind: WinKind::Menu };
        let live = Live { windows: vec![WinRect { rect: [0, 0, 800, 600], id: 9, kind: WinKind::Normal }, menu], crop: Some([100, 50, 640, 400]), ..old };
        let json = serde_json::to_string(&live).unwrap();
        assert!(json.contains(r#"{"rect":[0,0,800,600],"id":9}"#) && json.contains(r#""kind":"menu""#), "{json}");
        assert_eq!(serde_json::from_str::<Live>(&json).unwrap(), live);
        assert_eq!((WinKind::of_class("#32768"), WinKind::of_class("tooltips_class32")), (WinKind::Menu, WinKind::Tooltip));
        assert_eq!((WinKind::of_class("Chrome_WidgetWin_1"), WinKind::of_class("")), (WinKind::Normal, WinKind::Normal));
        // A heartbeat with the largest numbers and a crop still fits its file whole.
        let big = View { beat: u64::MAX, viewer: u64::MAX, width: u32::MAX, height: u32::MAX, jpeg: true, crop: Some([i32::MIN; 4]) };
        assert!(serde_json::to_vec(&big).unwrap().len() <= VIEW_LEN);
        assert_eq!(decode_view(&encode_view(&big)), Some(big));
    }

    #[test]
    fn regions_are_cut_to_the_screen() {
        let screen = [0, 0, 1920, 1200];
        assert_eq!(clamp_rect([100, 100, 400, 300], screen), Some([100, 100, 400, 300]));
        assert_eq!(clamp_rect([1800, 1100, 300, 300], screen), Some([1800, 1100, 120, 100]));
        assert_eq!(clamp_rect([-50, -50, 100, 100], screen), Some([0, 0, 50, 50]));
        assert_eq!(clamp_rect([2500, 1500, 10, 10], screen), None);
        assert_eq!(clamp_rect([i32::MAX, 0, i32::MAX, 10], screen), None);
        assert_eq!(clamp_rect([10, 10, 0, 5], screen), None);
    }

    #[test]
    fn view_round_trip_and_idle() {
        let v = View { beat: 3, viewer: 77, width: 960, height: 600, jpeg: true, crop: None };
        let raw = encode_view(&v);
        assert_eq!(raw.len(), VIEW_LEN);
        assert_eq!(decode_view(&raw), Some(v));
        assert_eq!(decode_view(&encode_view(&View::default())), None);
        assert_eq!(decode_view(br#"{"beat":4,"wid"#), None);
    }

    #[test]
    fn control_round_trip_and_seq_gate() {
        let c = Control {
            seq: 2,
            session: 9,
            actions: vec![Action::Click { x: 5, y: 6, button: Button::Left, double: false, second: false }, Action::Key { keys: "enter".into() }],
            ..Default::default()
        };
        // A batch from a viewer older than hand-off holds nothing; a keepalive carries no input.
        let old: Control = serde_json::from_str(r#"{"seq":4,"session":9,"actions":[]}"#).unwrap();
        assert!(!old.hold && !old.release);
        let keep = Control { seq: 5, session: 9, hold: true, ..Default::default() };
        assert_eq!(decode_control(&encode_control(&keep).unwrap(), 4), Some(keep));
        let raw = encode_control(&c).unwrap();
        assert_eq!(raw.len(), INBOX_LEN);
        assert_eq!(decode_control(&raw, 1), Some(c.clone()));
        assert_eq!(decode_control(&raw, 2), None);
        assert_eq!(decode_control(&encode_control(&Control::default()).unwrap(), 0), None);
        let big = Control { seq: 3, session: 9, actions: vec![Action::TypeText { text: "x".repeat(INBOX_LEN) }], ..Default::default() };
        assert!(encode_control(&big).is_err());
    }

    #[test]
    fn unknown_action_is_reported_not_skipped() {
        assert!(matches!(decode_inbox(br#"{"seq":3,"action":"dance"}"#, 2), Inbox::Bad { seq: 3, .. }));
    }

    #[test]
    fn ref_and_window_requests_keep_their_wire_names_and_deadline() {
        use serde_json::json;
        let cases = [
            (Action::ClickRef { target: "@4.2".into(), button: Button::Middle, double: true },
             json!({"action":"click_ref", "ref":"@4.2", "button":"middle", "double":true})),
            (Action::SetValue { target: "@4.3".into(), value: "한글".into() },
             json!({"action":"set_value", "ref":"@4.3", "value":"한글"})),
            (Action::Window { window: "Notes".into(), hwnd: Some(12), owner: Some((17, 9001)), op: WindowOp::Restore, rect: None },
             json!({"action":"window", "window":"Notes", "hwnd":12, "owner":[17,9001], "op":"restore"})),
            (Action::HandOff { reason: None, cancel: false, stop: true }, json!({"action":"hand_off", "stop":true})),
        ];
        for (action, mut expected) in cases {
            let request = Request { seq: 18, expires_ms: 1_700_000_000_123, action };
            expected["seq"] = json!(18);
            expected["expires_ms"] = json!(1_700_000_000_123_u64);
            let raw = encode_inbox(&request).unwrap();
            assert_eq!(serde_json::from_slice::<serde_json::Value>(&raw).unwrap(), expected);
            assert!(matches!(decode_inbox(&raw, 17), Inbox::New(r) if r == request));
        }
    }

    #[test]
    fn older_requests_keep_their_defaults() {
        use serde_json::json;
        let cases = [
            (json!({"action":"screenshot"}), Action::Screenshot { scale: None, quality: None, region: None, window: None }),
            (json!({"action":"ui_tree"}), Action::UiTree { window: None, depth: None, find: None, offscreen: false }),
            (json!({"action":"hand_off"}), Action::HandOff { reason: None, cancel: false, stop: false }),
            (json!({"action":"click_ref","ref":"@1.2"}), Action::ClickRef { target: "@1.2".into(), button: Button::Left, double: false }),
            (json!({"action":"clipboard_set","text":"replace"}), Action::ClipboardSet { text: "replace".into(), append: false }),
            (json!({"action":"launch","command":"editor.exe"}), Action::Launch { command: "editor.exe".into(), args: vec![] }),
            (json!({"action":"window","window":"Notes","op":"front"}),
             Action::Window { window: "Notes".into(), hwnd: None, owner: None, op: WindowOp::Front, rect: None }),
            (json!({"action":"drag","from_x":2,"from_y":3,"to_x":4,"to_y":5}),
             Action::Drag { from_x: 2, from_y: 3, to_x: 4, to_y: 5, button: Button::Left }),
        ];
        for (mut message, action) in cases {
            message["seq"] = json!(5);
            let raw = serde_json::to_vec(&message).unwrap();
            let Inbox::New(request) = decode_inbox(&raw, 4) else { panic!("older request was refused: {message}") };
            assert_eq!(request, Request { seq: 5, expires_ms: 0, action });
        }
    }

    #[test]
    fn a_malformed_action_is_answered_only_for_a_new_valid_sequence() {
        let missing_value = br#"{"seq":9,"action":"set_value","ref":"@2.3"}"#;
        assert!(matches!(decode_inbox(missing_value, 8), Inbox::Bad { seq: 9, error } if error.contains("value")));
        for done in [9, 10] {
            assert!(matches!(decode_inbox(missing_value, done), Inbox::Idle));
        }
        for raw in [&br#"{"action":"ping"}"#[..], br#"{"seq":-1,"action":"ping"}"#, br#"{"seq":"9","action":"ping"}"#] {
            assert!(matches!(decode_inbox(raw, 0), Inbox::Idle));
        }
    }

    #[test]
    fn inbox_limit_counts_escaped_utf8_bytes_including_the_envelope() {
        // These sizes are properties of the wire format, independent of the serializer's implementation.
        let envelope = br#"{"seq":1,"action":"type_text","text":""}"#;
        let escaped_prefix = r#"한😀\n\""#;
        let text = format!("한😀\n\"{}", "a".repeat(4096 - envelope.len() - escaped_prefix.len()));
        let mut request = Request { seq: 1, expires_ms: 0, action: Action::TypeText { text } };
        let raw = encode_inbox(&request).unwrap();
        assert_eq!(raw.len(), 4096);
        assert!(matches!(decode_inbox(&raw, 0), Inbox::New(decoded) if decoded == request));
        let Action::TypeText { text } = &mut request.action else { unreachable!() };
        text.push('!');
        assert_eq!(encode_inbox(&request).unwrap_err(), "request is 4097 bytes, inbox holds 4096");
    }

    #[test]
    fn key_aliases_keep_virtual_keys_and_extended_flags() {
        for (name, vk, extended) in [
            (" F1 ", 0x70, false), ("f24", 0x87, false), ("7", 0x37, false),
            ("return", 0x0d, false), ("esc", 0x1b, false), ("plus", 0xbb, false),
            ("cmd", 0x5b, true), ("PgDn", 0x22, true), ("prtsc", 0x2c, true), ("apps", 0x5d, true),
        ] {
            assert_eq!(parse_chord(name).unwrap(), [Key { vk, extended }], "{name}");
        }
        for bad in ["f0", "f25"] {
            assert!(parse_chord(bad).unwrap_err().contains("unknown key"), "{bad}");
        }
        assert!(parse_chord("super+cmd+a").unwrap_err().contains("appears twice"));
        assert_eq!(parse_chord(" Meta + Control + 7 ").unwrap(), [
            Key { vk: 0x5b, extended: true }, Key { vk: 0x11, extended: false }, Key { vk: 0x37, extended: false },
        ]);
    }

    #[test]
    fn clipboard_shortcuts_recognize_aliases_and_distinguish_modifiers() {
        for chord in [" Control + X ", "control+ins", "SHIFT + Del", "shift+ins"] {
            assert!(touches_clipboard(chord), "{chord}");
        }
        for chord in ["control+del", "shift+c", "alt+ins", "cmd+v"] {
            assert!(!touches_clipboard(chord), "{chord}");
        }
    }
}
