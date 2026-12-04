//! The v1 MCP tools. Every tool is declared with its final arguments so clients can see the shape now;
//! the bodies are filled in backend by backend.

use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use doppel_proto::{Action, Button, WindowOp};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, Implementation, RequestMetaObject, ServerCapabilities, ServerConfig};
use rmcp::{Peer, RoleServer, ServerHandler, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use tokio::sync::Mutex;

use crate::hidden::Hidden;
use crate::mailbox::Mailbox;
use crate::sandbox::{self, Sandbox};

pub enum Session {
    Sandbox(Sandbox),
    Hidden(Hidden),
}

impl Session {
    fn mailbox(&mut self) -> &mut Mailbox {
        match self {
            Session::Sandbox(s) => &mut s.mailbox,
            Session::Hidden(h) => &mut h.mailbox,
        }
    }

    /// Dropping a Hidden session kills its job; a Sandbox has its own processes ended (`sandbox::end`: only the ones
    /// of the Sandbox it started). Ok: the processes of a hidden session outside its job (packaged apps) that could
    /// not be ended.
    fn stop(&mut self) -> Result<Vec<u32>, String> {
        match self {
            Session::Sandbox(s) => {
                if !s.killed {
                    sandbox::end(&s.owned);
                    s.killed = true;
                }
                sandbox::wait_gone(&s.owned).map(|()| Vec::new())
            }
            Session::Hidden(h) => Ok(h.end_strays()),
        }
    }

    /// The hidden desktop's clipboard is the user's own: reading it could hand the agent whatever the user copied
    /// (a password), writing it replaces that. Only the user can allow it, in the server's environment.
    fn clipboard_allowed(&self) -> Result<(), String> {
        if let Session::Hidden(_) = self
            && std::env::var(SHARED_CLIPBOARD_ENV).as_deref() != Ok("1")
        {
            return Err(format!(
                "the hidden desktop shares the user's own clipboard, so clipboard_get, clipboard_set and the copy, cut \
                 and paste keys (ctrl+c/x/v, ctrl+insert, shift+insert, shift+delete) are off there; type text with \
                 type_text instead. The user can allow them by setting {SHARED_CLIPBOARD_ENV}=1 in this MCP server's \
                 environment. In Windows Sandbox the clipboard is separate and always available."
            ));
        }
        Ok(())
    }
}

/// One agent desktop per server. The lock also keeps one mailbox request in flight at a time.
#[derive(Clone, Default)]
pub struct Doppel {
    session: Arc<Mutex<Option<Session>>>,
    /// Goes up with every session_start and session_stop (changed under the session lock), so a call made of several
    /// requests (long type_text, batch) can tell that the session it started on is gone.
    generation: Arc<std::sync::atomic::AtomicU64>,
}

tokio::task_local! {
    /// The session generation a multi-request call is pinned to (see `Doppel::pinned`).
    static PINNED: u64;
}

impl Doppel {
    /// Called when the MCP client goes away, so no agent desktop is left running. A Windows Sandbox the person is
    /// using (in control, or asked to come) is left open for them, as session_stop would refuse to stop it: closing it
    /// would throw away what they are doing; they close its window when done. A hidden desktop ends with this server
    /// either way, as before.
    pub async fn shutdown(&self) {
        let mut guard = self.session.lock().await;
        if let Some(s @ Session::Sandbox(_)) = guard.as_mut()
            && let Err(why) = may_stop(s).await
        {
            eprintln!("doppel mcp: the client went away; its Windows Sandbox is left open: {why}");
            return;
        }
        if let Some(mut s) = guard.take() {
            let _ = s.stop();
        }
    }

    async fn ask(&self, action: Action, timeout: Duration) -> Result<(doppel_proto::Response, Vec<u8>), String> {
        self.ask_until(action, Instant::now() + timeout).await
    }

    async fn ask_until(&self, action: Action, deadline: Instant) -> Result<(doppel_proto::Response, Vec<u8>), String> {
        let mut all = self.ask_all(vec![action], deadline, false).await?;
        Ok(all.remove(0))
    }

    /// Run requests one after another on the same session, holding the lock throughout, so a session_stop/start in
    /// between cannot send the later ones (or the clipboard check's verdict) to another desktop. Stops at the first error.
    /// `deadline` covers waiting for the session lock too.
    async fn ask_all(&self, actions: Vec<Action>, deadline: Instant, clipboard: bool) -> Result<Vec<(doppel_proto::Response, Vec<u8>)>, String> {
        let mut guard = tokio::time::timeout_at(deadline.into(), self.session.lock())
            .await
            .map_err(|_| "no reply from the agent desktop in time: another call was still using it".to_string())?;
        if let Ok(pinned) = PINNED.try_with(|g| *g)
            && pinned != self.generation.load(std::sync::atomic::Ordering::SeqCst)
        {
            return Err("the session was stopped or restarted during this call; the rest was not run".into());
        }
        let session = guard.as_mut().ok_or("no session: call session_start first")?;
        if clipboard {
            session.clipboard_allowed()?;
        }
        let mb = session.mailbox();
        let mut out = Vec::with_capacity(actions.len());
        for action in actions {
            let shot = matches!(action, Action::Screenshot { .. });
            let r = mb.request(action, deadline).await?;
            // Only a screenshot brings a file, and only under the name the host expects for that request.
            let file = match (shot, r.data.get("file").and_then(|f| f.as_str())) {
                (true, Some(name)) if name == doppel_proto::shot_name(r.seq) => mb.take_file(name)?,
                (true, other) => return Err(format!("the screenshot reply names an unexpected file: {other:?}")),
                (false, _) => Vec::new(),
            };
            out.push((r, file));
        }
        Ok(out)
    }

    async fn do_click(&self, a: ClickArgs) -> Result<String, String> {
        let button = a.button.into();
        match (a.target, a.x, a.y) {
            (Some(target), None, None) => {
                let (r, _) = self.ask(Action::ClickRef { target: target.clone(), button, double: a.double }, Duration::from_secs(10)).await?;
                Ok(format!("{target}: {}{}", r.data.get("how").and_then(|h| h.as_str()).unwrap_or("clicked"), changes(&r)))
            }
            (None, Some(x), Some(y)) => {
                let (r, _) = self.ask(Action::Click { x, y, button, double: a.double, second: false }, Duration::from_secs(10)).await?;
                let note = r.data.get("note").and_then(|n| n.as_str()).map(|n| format!(" ({n})")).unwrap_or_default();
                Ok(format!("clicked {x},{y}{note}{}", changes(&r)))
            }
            _ => Err("click takes either ref (from ui_tree) or both x and y".into()),
        }
    }

    async fn do_set_value(&self, a: SetValueArgs) -> Result<String, String> {
        let (r, _) = self.ask(Action::SetValue { target: a.target.clone(), value: a.value }, Duration::from_secs(10)).await?;
        Ok(format!("{}: {}{}", a.target, r.data.get("how").and_then(|h| h.as_str()).unwrap_or("value set"), changes(&r)))
    }

    async fn do_window(&self, a: WindowArgs) -> Result<String, String> {
        let op = match a.action {
            WindowAction::Restore => WindowOp::Restore,
            WindowAction::Minimize => WindowOp::Minimize,
            WindowAction::Maximize => WindowOp::Maximize,
            WindowAction::Front => WindowOp::Front,
            WindowAction::Close => WindowOp::Close,
            WindowAction::Move => WindowOp::Move,
        };
        let rect = match (op, a.x, a.y, a.w, a.h) {
            (WindowOp::Move, Some(x), Some(y), Some(w), Some(h)) => Some([x, y, w, h]),
            (WindowOp::Move, ..) => return Err("move needs x, y, w and h".into()),
            _ => None,
        };
        let (r, _) = self.ask(Action::Window { window: a.window, hwnd: None, owner: None, op, rect }, Duration::from_secs(10)).await?;
        Ok(format!("{}{}", r.data.get("how").and_then(|h| h.as_str()).unwrap_or("done"), changes(&r)))
    }

    async fn do_type_text(&self, a: TypeTextArgs) -> Result<String, String> {
        // The inbox holds 4096 bytes; 500 chars stay under it even when every char is escaped.
        let chars: Vec<char> = a.text.chars().collect();
        self.pinned(async {
            // The effect after the last piece is the effect of the whole call (earlier pieces' lines would read as
            // separate results).
            let mut seen = String::new();
            let mut shown = false;
            for chunk in chars.chunks(500) {
                let (r, _) = self.ask(Action::TypeText { text: chunk.iter().collect() }, Duration::from_secs(30)).await?;
                // A later piece that showed nothing does not undo what an earlier piece showed (graded from the reply's
                // data, not its text, which may quote what was typed).
                let unverified = |r: &doppel_proto::Response| {
                    r.data.get("effect").and_then(|e| e.get(0)).and_then(|l| l.as_str()).is_some_and(|l| l.starts_with("unverified"))
                };
                if !(unverified(&r) && shown) {
                    seen = changes(&r);
                    shown = !unverified(&r) && r.data.get("effect").is_some();
                }
            }
            Ok(format!("typed {} chars{seen}", chars.len()))
        })
        .await
    }

    /// Run `f` pinned to the current session: a request it makes after a session_stop or session_start fails instead
    /// of acting on the new desktop. Calls already pinned (a type_text inside a batch) keep the outer pin.
    async fn pinned<T>(&self, f: impl std::future::Future<Output = T>) -> T {
        if PINNED.try_with(|_| ()).is_ok() {
            return f.await;
        }
        PINNED.scope(self.generation.load(std::sync::atomic::Ordering::SeqCst), f).await
    }

    async fn do_key(&self, a: KeyArgs) -> Result<String, String> {
        doppel_proto::parse_chord(&a.keys)?;
        // Copy and paste keys reach the user's own clipboard on the hidden desktop: the same rule as the clipboard tools.
        let clipboard = doppel_proto::touches_clipboard(&a.keys);
        let r = self.ask_all(vec![Action::Key { keys: a.keys.clone() }], Instant::now() + Duration::from_secs(10), clipboard).await?;
        Ok(format!("pressed {}{}", a.keys, changes(&r[0].0)))
    }

    async fn do_drag(&self, a: DragArgs) -> Result<String, String> {
        let action = Action::Drag { from_x: a.from_x, from_y: a.from_y, to_x: a.to_x, to_y: a.to_y, button: a.button.into() };
        let (r, _) = self.ask(action, Duration::from_secs(10)).await?;
        Ok(format!("dragged {},{} -> {},{}{}", a.from_x, a.from_y, a.to_x, a.to_y, changes(&r)))
    }

    async fn do_scroll(&self, a: ScrollArgs) -> Result<String, String> {
        let (r, _) = self.ask(Action::Scroll { x: a.x, y: a.y, dy: a.dy }, Duration::from_secs(10)).await?;
        Ok(format!("scrolled {} at {},{}{}", a.dy, a.x, a.y, changes(&r)))
    }

    async fn do_launch(&self, a: LaunchArgs) -> Result<String, String> {
        let (r, _) = self.ask(Action::Launch { command: a.command.clone(), args: a.args }, Duration::from_secs(30)).await?;
        Ok(format!("launched {} (pid {}){}{}", a.command, r.data.get("pid").cloned().unwrap_or_default(), added(&r), changes(&r)))
    }

    async fn windows(&self) -> Result<serde_json::Value, String> {
        self.windows_until(Instant::now() + Duration::from_secs(10)).await
    }

    async fn windows_until(&self, deadline: Instant) -> Result<serde_json::Value, String> {
        let (r, _) = self.ask_until(Action::ListWindows, deadline).await?;
        Ok(r.data.get("windows").cloned().unwrap_or_default())
    }

    /// Poll every 250 ms until the condition holds. Polling here saves the agent a round trip per look.
    async fn do_wait_for(&self, a: WaitForArgs) -> Result<String, String> {
        let limit = Duration::from_millis(a.timeout_ms.unwrap_or(10_000).clamp(100, 60_000));
        let wait = match (a.title, a.title_gone, a.control, a.idle) {
            (Some(t), None, None, None | Some(false)) => Wait::Title(t),
            (None, Some(t), None, None | Some(false)) => Wait::TitleGone(t),
            (None, None, Some(c), None | Some(false)) => Wait::Control(c),
            (None, None, None, Some(true)) => {
                // One request: the guest watches the screen itself, no round trip per look.
                let quiet = a.quiet_ms.unwrap_or(500).clamp(100, 10_000);
                let action = Action::WaitIdle { quiet_ms: quiet as u32, timeout_ms: limit.as_millis() as u32 };
                let (r, _) = self.ask(action, limit + Duration::from_secs(2)).await?;
                let ms = r.data.get("waited_ms").and_then(|v| v.as_u64()).unwrap_or(0);
                return Ok(format!("the screen has been still for {quiet} ms (waited {:.1} s)", ms as f64 / 1000.0));
            }
            _ => return Err("wait_for takes exactly one of title, title_gone, control, idle".into()),
        };
        // One deadline for every look and the pauses between them: no look starts after it, and none outlives it.
        let t0 = Instant::now();
        let deadline = t0 + limit;
        // What the last answered look saw, for the timeout message when the final look gets no answer in time.
        let mut last_seen = "nothing yet".to_string();
        loop {
            let (met, seen) = match &wait {
                Wait::Title(t) | Wait::TitleGone(t) => {
                    let ws = match self.windows_until(deadline).await {
                        Ok(ws) => ws,
                        Err(e) if e.starts_with("no reply") || e.starts_with("late reply") => {
                            return Err(format!(
                                "timed out after {:.1} s waiting for {}; last seen: {last_seen}",
                                t0.elapsed().as_secs_f64(),
                                wait.describe()
                            ));
                        }
                        Err(e) => return Err(e),
                    };
                    let hit = title_match(&ws, t);
                    let met = matches!(wait, Wait::Title(_)) == hit.is_some();
                    (met.then(|| hit.unwrap_or_default()), titles(&ws))
                }
                Wait::Control(c) => {
                    let action = Action::UiTree { window: a.window.clone(), depth: None, find: Some(c.clone()), offscreen: false };
                    match self.ask_until(action, deadline).await {
                        Ok((r, _)) => {
                            let tree = r.data.get("tree").and_then(|t| t.as_str()).unwrap_or_default().to_string();
                            (Some(tree).filter(|t| !t.is_empty()), "no match yet".to_string())
                        }
                        // The window may not be open yet; keep waiting for it.
                        Err(e) if e.starts_with("no window title contains") => (None, e),
                        // Busy for now (a page loading, a save): what is waited for may come when it answers again.
                        Err(e) if e.contains(" does not answer ") => (None, e),
                        Err(e) if e.starts_with("no reply") || e.starts_with("late reply") => (None, last_seen.clone()),
                        Err(e) => return Err(e),
                    }
                }
            };
            last_seen = seen.clone();
            let secs = t0.elapsed().as_secs_f64();
            // Found, but only after the time was up: the caller was promised a timeout by then.
            let met = met.filter(|_| Instant::now() <= deadline);
            if let Some(found) = met {
                return Ok(match &wait {
                    Wait::Title(_) => format!("window {found:?} after {secs:.1} s{}", self.first_paint(&found, deadline).await),
                    Wait::TitleGone(t) => format!("no window title contains {t:?} after {secs:.1} s"),
                    Wait::Control(_) => format!("after {secs:.1} s:\n{}", found.trim_end()),
                });
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left < Duration::from_millis(250) {
                tokio::time::sleep(left).await; // too little time for another look: give up at the deadline, not before
                return Err(format!("timed out after {:.1} s waiting for {}; last seen: {seen}", t0.elapsed().as_secs_f64(), wait.describe()));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// After a title wait: until the window has drawn itself (more than one colour), at most `FIRST_PAINT` and
    /// before `deadline`, so a screenshot taken next shows it. On a fast PC the title came before the first picture
    /// (2026-12-03: a screenshot taken at once was white where Edge was, one 3 s later right). A note for the reply
    /// when it has not drawn by then; nothing when it has, or when the guest could not say.
    async fn first_paint(&self, title: &str, deadline: Instant) -> String {
        // The guest's own wait ends a little before the deadline, so its answer comes back in time.
        let left = deadline.saturating_duration_since(Instant::now()).saturating_sub(Duration::from_millis(200)).min(FIRST_PAINT);
        if left < Duration::from_millis(100) {
            return String::new();
        }
        let action = Action::WaitPainted { window: title.to_string(), timeout_ms: left.as_millis() as u32 };
        // Its answer comes a picture or so after `left`: not waited for longer than that (a title found is a success).
        match self.ask_until(action, deadline.min(Instant::now() + left + Duration::from_secs(1))).await {
            Ok((r, _)) if r.data.get("painted").and_then(|p| p.as_bool()) == Some(false) => {
                let ms = r.data.get("waited_ms").and_then(|v| v.as_u64()).unwrap_or(0);
                format!("; it had still not drawn itself {:.1} s later (all one colour, or not answering): look again before acting on it", ms as f64 / 1000.0)
            }
            _ => String::new(),
        }
    }
}

/// How long a title wait goes on waiting for the window's first picture (`first_paint`).
const FIRST_PAINT: Duration = Duration::from_secs(3);

enum Wait {
    Title(String),
    TitleGone(String),
    Control(String),
}

impl Wait {
    fn describe(&self) -> String {
        match self {
            Wait::Title(t) => format!("a window titled {t:?}"),
            Wait::TitleGone(t) => format!("no window titled {t:?}"),
            Wait::Control(c) => format!("a control {c:?}"),
        }
    }
}

/// The first window title containing `needle`, case-insensitive.
fn title_match(windows: &serde_json::Value, needle: &str) -> Option<String> {
    let needle = needle.to_lowercase();
    windows.as_array()?.iter().filter_map(|w| w.get("title")?.as_str()).find(|t| t.to_lowercase().contains(&needle)).map(str::to_string)
}

fn titles(windows: &serde_json::Value) -> String {
    let all: Vec<String> = windows.as_array().into_iter().flatten().filter_map(|w| w.get("title")?.as_str()).map(|t| format!("{t:?}")).collect();
    if all.is_empty() { "no windows".into() } else { all.join(", ") }
}

const HIDDEN_LIMITS: &str = "hidden desktop (no Windows Sandbox): input goes in as window messages, so browsers, \
Electron and standard controls work and Godot 4 takes clicks, but apps that take the mouse button's state from the \
real mouse miss what they use it for (Tk: clicks and drags, use tab and type_text there; Godot 4: part of a drag), \
a game may not see where the pointer is, and some programs ignore keys too (Blender). Not a security boundary: \
programs run as the user. A program that is already open on the user's desktop \
(a browser with the same profile) may open its window there instead: launch gives browsers and Electron apps a \
profile folder of the session's own (see launch). The clipboard is the user's own, so clipboard_get, clipboard_set and the copy, cut \
and paste keys (ctrl+c/x/v...) are refused here unless the user allowed them; type text with type_text. An app's own \
copy and paste (menus, buttons) still reach the user's clipboard: avoid them unless the user asked.";

#[derive(Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum BackendChoice {
    /// The user's choice in DOPPEL_BACKEND if set; otherwise Sandbox when Windows Sandbox is available, else the
    /// hidden desktop.
    #[default]
    Auto,
    Sandbox,
    Hidden,
}

#[derive(Deserialize, JsonSchema, Default)]
pub struct SessionStartArgs {
    #[serde(default)]
    pub backend: BackendChoice,
    /// Sandbox only: give the agent desktop network access. Default true.
    pub network: Option<bool>,
    /// Sandbox only: memory in MB. Default 4096.
    pub memory_mb: Option<u32>,
}

#[derive(Deserialize, JsonSchema, Default)]
pub struct ScreenshotArgs {
    /// 0.1-1.0, default 1.0. Click coordinates stay in full-size pixels.
    pub scale: Option<f64>,
    /// JPEG quality 1-100, default 80.
    pub quality: Option<u8>,
    /// Only this part, [x, y, w, h] in the pixels click takes (relative to the window's top-left when window is
    /// given). Clamped to the screen (or window); the reply gives the rectangle returned.
    pub region: Option<[i32; 4]>,
    /// Only this window (part of its title). Refused when it is minimized or hidden.
    pub window: Option<String>,
}

#[derive(Deserialize, JsonSchema, Default, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    #[default]
    Left,
    Right,
    Middle,
}

impl From<MouseButton> for Button {
    fn from(b: MouseButton) -> Self {
        match b {
            MouseButton::Left => Button::Left,
            MouseButton::Right => Button::Right,
            MouseButton::Middle => Button::Middle,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct ClickArgs {
    /// A ref from ui_tree, such as "@4.12": the control is invoked, toggled, selected or expanded through UI
    /// Automation (no pointer needed), or clicked in its middle if it has no such action. Give ref or x and y.
    #[serde(rename = "ref")]
    pub target: Option<String>,
    /// Screen x in the agent desktop's pixels (as in a screenshot at scale 1).
    pub x: Option<i32>,
    pub y: Option<i32>,
    #[serde(default)]
    pub button: MouseButton,
    #[serde(default)]
    pub double: bool,
}

#[derive(Deserialize, JsonSchema)]
pub struct SetValueArgs {
    /// A ref from ui_tree, such as "@4.12", of a text field, combo box or other control that takes a value.
    #[serde(rename = "ref")]
    pub target: String,
    /// Replaces the whole value.
    pub value: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct TypeTextArgs {
    pub text: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct KeyArgs {
    /// Key chord such as "ctrl+s", "alt+f4", "enter".
    pub keys: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct ScrollArgs {
    pub x: i32,
    pub y: i32,
    /// Wheel notches; positive scrolls down.
    pub dy: i32,
}

#[derive(Deserialize, JsonSchema)]
pub struct DragArgs {
    pub from_x: i32,
    pub from_y: i32,
    pub to_x: i32,
    pub to_y: i32,
    #[serde(default)]
    pub button: MouseButton,
}

#[derive(Deserialize, JsonSchema)]
pub struct ClipboardSetArgs {
    pub text: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct HandOffArgs {
    /// What you need the person to do, in a sentence they can act on ("sign in to the mail account in Edge").
    /// Shown to them in doppel watch and the tray.
    pub reason: Option<String>,
    /// Take your request back.
    pub cancel: Option<bool>,
    /// Wait up to this many seconds (at most 50) for the hand-back before answering. Default 0: answer at once.
    pub wait_s: Option<u32>,
}

/// session_stop's answer. `left`: processes with a window on the hidden desktop, outside the session's job, that
/// could not be ended (no right to end them, or even to look at them).
fn stopped_text(left: &[u32]) -> String {
    if left.is_empty() {
        return "stopped".into();
    }
    let pids = left.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", ");
    let one = left.len() == 1;
    format!(
        "stopped, but {} with a window on the agent desktop could not be ended and may still run without a window (pid {pids}): tell the user",
        if one { "a program" } else { "programs" }
    )
}

/// Said after "stopped" when a Windows Sandbox still runs once this session's own is gone.
const SANDBOX_LEFT: &str = "; a Windows Sandbox that this session did not start (or could not confirm as its own) is still running and was \
                            left as it is";

/// Whether the session may be stopped now (session_stop, and a Sandbox when the client goes away). Not while it is
/// the person's turn. One request asks the guest whose it is and, when it is the agent's, has it give no viewer
/// control from then on: nobody can take control between the answer and the stop. Nothing but that answer stops a
/// living session (`stop_verdict`); the guest is this server's own helper, of the same version, so it knows the
/// request.
async fn may_stop(s: &mut Session) -> Result<(), String> {
    // This session's Sandbox closed by hand already: nobody is in it, and its folder may hold another server's
    // Sandbox by now, so nothing is asked there.
    if let Session::Sandbox(sb) = s
        && !sandbox::alive(&sb.owned)
    {
        return Ok(());
    }
    let mb = s.mailbox();
    let reply = mb.request(Action::HandOff { reason: None, cancel: false, stop: true }, Instant::now() + STOP_ASK).await.ok();
    let answer = reply.as_ref().and_then(|r| Some((r.data.get("state")?.as_str()?, r.data.get("closing").and_then(|c| c.as_bool()) == Some(true))));
    let beat_age = beat_age(crate::view::beat_modified(mb.dir()));
    stop_verdict(answer, beat_age)
}

/// Whether session_stop may stop now. `answer`: what the guest said to the one request that asks whose turn it is
/// and has it give no more control (the turn, and whether it took that lock); None when no good answer came (no
/// reply, an error sending, a reply that cannot be read). `beat_age`: how old the guest's last beat is (None: no
/// beat file). Stops only when the guest said it is the agent's turn and that it gives no more control, or when
/// the guest is dead (no answer and no beat for STOP_ASK). Everything else refuses: it never stops on a guess.
fn stop_verdict(answer: Option<(&str, bool)>, beat_age: Option<Duration>) -> Result<(), String> {
    match answer {
        Some(("agent", true)) => Ok(()),
        Some(("person", _)) => Err("not stopped: the person has control of the agent desktop, and stopping it would throw away what they are \
             doing. Wait for them to hand it back (hand_off with wait_s waits)"
            .into()),
        Some(("asked", _)) => Err("not stopped: you asked the person to come to this agent desktop and they have not answered. Take the \
             request back first (hand_off cancel=true), or wait for them (hand_off with wait_s)"
            .into()),
        None if beat_age.is_none_or(|d| d >= STOP_ASK) => Ok(()),
        _ => Err("not stopped: the agent desktop is alive but did not confirm that it is your turn and that nobody can take \
             control any more (it was busy, or the request did not get through). Try again; hand_off says whose turn it is"
            .into()),
    }
}

/// How old the guest's beat is, from reading the beat file's time. None (no beat) only when there is no such
/// file. Any other error (access denied, a sharing violation), or a time in the future, says nothing about the
/// guest being dead: it counts as a beat just now, so session_stop does not stop on it.
fn beat_age(modified: std::io::Result<std::time::SystemTime>) -> Option<Duration> {
    match modified {
        Ok(t) => Some(t.elapsed().unwrap_or_default()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => Some(Duration::ZERO),
    }
}

/// How long session_stop waits for the guest's answer, and how long without a beat makes a guest dead.
const STOP_ASK: Duration = Duration::from_secs(5);

/// How long one hand_off request to the guest may take; hand_off returns within wait_s plus this.
const HAND_OFF_ASK: Duration = Duration::from_secs(10);

/// What hand_off answers, from the guest's last word on whose turn it is.
fn hand_off_text(d: &serde_json::Map<String, serde_json::Value>, cancel: bool, waited_s: u64) -> String {
    let since = d.get("since_s").and_then(|s| s.as_u64()).unwrap_or(0);
    let reason = d.get("reason").and_then(|r| r.as_str());
    let still = if waited_s > 0 { format!(", still so after waiting {waited_s} s") } else { String::new() };
    match d.get("state").and_then(|s| s.as_str()).unwrap_or("agent") {
        "asked" => format!(
            "asked the person: {} (waiting for {since} s{still}). It shows in doppel watch and the tray. Until they hand \
             back, every other tool is refused and nothing can be read: tell the user what you need and end your turn, or \
             call hand_off with wait_s to wait",
            reason.unwrap_or_default()
        ),
        "person" => format!(
            "the person has control of the agent desktop (for {since} s{}{still}). Every other tool is refused until they \
             hand back: call hand_off with wait_s to wait, or end your turn",
            reason.map(|r| format!("; you asked: {r}")).unwrap_or_default()
        ),
        _ if cancel => "request taken back: it is your turn".to_string(),
        _ if d.contains_key("person") => "it is your turn again".to_string(),
        _ => "it is your turn: nobody has control of the agent desktop and nothing is asked of the person".to_string(),
    }
}

/// Set by the user in the MCP server's environment to pick what backend "auto" means: hidden, sandbox or auto.
const BACKEND_ENV: &str = "DOPPEL_BACKEND";

/// DOPPEL_BACKEND as Some(use the Sandbox), or None when unset, empty or "auto".
fn default_backend(value: Option<&str>) -> Result<Option<bool>, String> {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        None | Some("") | Some("auto") => Ok(None),
        Some("sandbox") => Ok(Some(true)),
        Some("hidden") => Ok(Some(false)),
        Some(other) => Err(format!("{BACKEND_ENV}={other:?} in the MCP server's environment: use hidden, sandbox or auto")),
    }
}

/// Set by the user in the MCP server's environment to let the hidden desktop's clipboard tools work.
const SHARED_CLIPBOARD_ENV: &str = "DOPPEL_SHARED_CLIPBOARD";

#[derive(Deserialize, JsonSchema)]
pub struct LaunchArgs {
    /// Program path or name on the agent desktop.
    pub command: String,
    /// Command-line arguments, e.g. Edge ["--no-first-run", url]. On the hidden desktop browsers and Electron apps get
    /// a profile folder of the session's own added unless one is given here (--user-data-dir=<folder>; VS Code also
    /// --extensions-dir=<folder>; Firefox -profile <folder>), and Edge --inprivate.
    #[serde(default)]
    pub args: Vec<String>,
}

#[derive(Deserialize, JsonSchema, Default)]
pub struct UiTreeArgs {
    /// Window title (substring). Default: the foreground window.
    pub window: Option<String>,
    /// Levels shown, default 6 (1-30). Empty layout containers are folded and do not count.
    pub depth: Option<u32>,
    /// Only the controls whose name or automation id contains this (case-insensitive), from the whole window,
    /// each with its named ancestors. Use it for deep or huge trees (web pages, editors).
    pub find: Option<String>,
    /// Tree mode leaves out controls that are offscreen (scrolled away, hidden) and says how many; true lists them
    /// too. find always searches them.
    pub offscreen: Option<bool>,
}

#[derive(Deserialize, JsonSchema, Default)]
pub struct WaitForArgs {
    /// Wait until some window's title contains this (case-insensitive).
    pub title: Option<String>,
    /// Wait until no window's title contains this any more (a dialog closed, a page left).
    pub title_gone: Option<String>,
    /// Wait until ui_tree find matches this name or automation id; the answer lists the matches with their rectangles.
    pub control: Option<String>,
    /// With control: the window to search (title substring). Default: the foreground window.
    pub window: Option<String>,
    /// Wait until the screen stops changing (a blinking caret aside): after a click or key whose effect you do not
    /// know by name, a page load, an app starting.
    pub idle: Option<bool>,
    /// With idle: how long the screen must stay still, default 500 ms.
    pub quiet_ms: Option<u64>,
    /// Give up after this long, default 10000, at most 60000.
    pub timeout_ms: Option<u64>,
}

#[derive(Deserialize, JsonSchema, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum WindowAction {
    /// Back from minimized or maximized to its normal size (a minimized window shows ui_tree only its title bar).
    Restore,
    Minimize,
    Maximize,
    /// Restore it if minimized and put it in front of the others.
    Front,
    /// Ask it to close, as its title bar X does (it may ask to save first).
    Close,
    /// Move and resize it to x, y, w, h (screen pixels).
    Move,
}

#[derive(Deserialize, JsonSchema)]
pub struct WindowArgs {
    /// Window title (substring, case-insensitive), as list_windows shows it.
    pub window: String,
    pub action: WindowAction,
    /// For move: left edge.
    pub x: Option<i32>,
    /// For move: top edge.
    pub y: Option<i32>,
    /// For move: width.
    pub w: Option<i32>,
    /// For move: height.
    pub h: Option<i32>,
}

/// One step of batch: the same arguments as the tool it names.
#[derive(Deserialize, JsonSchema)]
#[serde(tag = "tool", rename_all = "snake_case")]
pub enum Step {
    Click(ClickArgs),
    SetValue(SetValueArgs),
    TypeText(TypeTextArgs),
    Key(KeyArgs),
    Scroll(ScrollArgs),
    Drag(DragArgs),
    Launch(LaunchArgs),
    WaitFor(WaitForArgs),
    Window(WindowArgs),
}

#[derive(Deserialize, JsonSchema)]
pub struct BatchArgs {
    /// Run in order; the first failure stops the rest. At most 50.
    pub steps: Vec<Step>,
}

fn fail(msg: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(with_notes(msg.into()))])
}

fn done(msg: impl Into<String>) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(with_notes(msg.into()))])
}

/// A JSON result keeps its text block pure JSON (callers parse it); notes about earlier calls go in a block of their own.
fn done_json(json: String) -> CallToolResult {
    let notes = crate::mailbox::take_notes();
    let mut blocks = vec![ContentBlock::text(json)];
    if !notes.is_empty() {
        blocks.push(ContentBlock::text(format!("Note: {}.", notes.join("; "))));
    }
    CallToolResult::success(blocks)
}

/// What launch added to the program's arguments on the hidden desktop (a profile folder of the session's own,
/// Edge's --inprivate), as the guest reported it.
fn added(r: &doppel_proto::Response) -> String {
    let list = |key: &str| -> Vec<String> {
        let all = r.data.get(key).and_then(|v| v.as_array());
        all.map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
    };
    let (args, folders) = (list("added"), list("profile"));
    if args.is_empty() {
        return String::new();
    }
    let made = r.data.get("profile_made").and_then(|m| m.as_bool()) == Some(true);
    let folder = if folders.is_empty() {
        ""
    } else if made {
        " (a profile folder of this session's own: new and empty, so signed in nowhere, and removed when the session ends)"
    } else {
        " (the profile folder of this session's own that an earlier launch made: what was signed in to or kept there in this session is still there; removed when the session ends)"
    };
    format!(" with {} added in front of its args{folder}", args.join(" "))
}

/// The result text, then what became of earlier calls that timed out (see `Mailbox::collect_late`).
/// What an action changed (windows opened, closed, renamed, the front one), as the guest reported it.
fn changes(r: &doppel_proto::Response) -> String {
    // Clicks, keys and typing: a graded line per kind of effect, then a Next hint when nothing was seen.
    if let Some(lines) = r.data.get("effect").and_then(|c| c.as_array()) {
        return lines
            .iter()
            .filter_map(|l| l.as_str())
            .map(|l| if l.starts_with("Next:") { format!("\n{l}") } else { format!("\n→ {l}") })
            .collect();
    }
    match r.data.get("changes").and_then(|c| c.as_array()) {
        Some(c) if !c.is_empty() => format!("\n→ {}", c.iter().filter_map(|l| l.as_str()).collect::<Vec<_>>().join("; ")),
        _ => String::new(),
    }
}

/// For a scaled screenshot: the image's size and the screen pixels it shows, as the whole numbers really returned
/// (the image size is rounded down, so the ratio is not exactly the scale asked for, and a rounded factor would put
/// a point on a wide screen a pixel off). Empty at full size or from a helper that does not say.
/// The size of the picture a screenshot reply names, when it names one.
fn picture_size(d: &serde_json::Map<String, serde_json::Value>) -> Option<(u64, u64)> {
    let side = |k: &str| d.get(k).and_then(|v| v.as_u64()).filter(|n| *n > 0);
    side("width").zip(side("height"))
}

fn per_pixel(d: &serde_json::Map<String, serde_json::Value>, asked: bool) -> String {
    let size = |v: Option<&serde_json::Value>| v.and_then(|v| v.as_u64()).filter(|n| *n > 0);
    let src = d.get("source").and_then(|v| v.as_array());
    let (Some(sw), Some(sh), Some(w), Some(h)) =
        (size(src.and_then(|a| a.first())), size(src.and_then(|a| a.get(1))), size(d.get("width")), size(d.get("height")))
    else {
        return String::new();
    };
    // Asked for a smaller picture: always say what came back (a tiny region may not shrink at all).
    if (sw, sh) == (w, h) && !asked {
        return String::new();
    }
    format!("; scaled: these {w}x{h} image pixels show {sw}x{sh} screen pixels (screen offset = image x * {sw}/{w}, image y * {sh}/{h})")
}

fn with_notes(msg: String) -> String {
    let notes = crate::mailbox::take_notes();
    if notes.is_empty() { msg } else { format!("{msg}\n\nNote: {}.", notes.join("; ")) }
}

#[tool_router]
impl Doppel {
    #[tool(description = "Start the agent's own desktop. Nothing appears on the user's screen. Takes 10-60 s the first time.")]
    async fn session_start(
        &self,
        peer: Peer<RoleServer>,
        meta: RequestMetaObject,
        Parameters(a): Parameters<SessionStartArgs>,
    ) -> CallToolResult {
        // Which agent is driving, for doppel watch's colour and name tag: since MCP 2026-07-28 (no initialize) the
        // client names itself in each request's _meta; older clients did it once, in initialize.
        let agent = meta
            .client_info()
            .map(|i| i.name)
            .or_else(|| peer.peer_info().map(|i| i.client_info.name.clone()))
            .unwrap_or_default();
        let tell = |dir: &std::path::Path| {
            let _ = std::fs::write(dir.join(doppel_proto::AGENT_NAME), &agent);
        };
        let mut guard = self.session.lock().await;
        match guard.as_ref() {
            Some(Session::Sandbox(s)) => return done(format!("already running (sandbox, booted in {:.1} s)", s.boot.as_secs_f64())),
            Some(Session::Hidden(h)) => return done(format!("already running (hidden desktop, ready in {:.1} s)", h.boot.as_secs_f64())),
            None => {}
        }
        let use_sandbox = match a.backend {
            BackendChoice::Sandbox => true,
            BackendChoice::Hidden => false,
            BackendChoice::Auto => match default_backend(std::env::var(BACKEND_ENV).ok().as_deref()) {
                Ok(Some(sandbox)) => sandbox,
                Ok(None) => sandbox::available(),
                Err(e) => return fail(e),
            },
        };
        if !use_sandbox {
            return match Hidden::start().await {
                Ok(h) => {
                    tell(h.mailbox.dir());
                    let msg = format!("{HIDDEN_LIMITS}\nready in {:.1} s", h.boot.as_secs_f64());
                    *guard = Some(Session::Hidden(h));
                    self.generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    done(msg)
                }
                Err(e) => fail(e),
            };
        }
        let opts = sandbox::Options { network: a.network.unwrap_or(true), memory_mb: a.memory_mb.unwrap_or(4096) };
        match Sandbox::start(opts).await {
            Ok(sb) => {
                tell(sb.mailbox.dir());
                let msg = format!("sandbox ready in {:.1} s", sb.boot.as_secs_f64());
                *guard = Some(Session::Sandbox(sb));
                self.generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                done(msg)
            }
            Err(e) => fail(e),
        }
    }

    #[tool(description = "Stop the agent desktop and throw it away.")]
    async fn session_stop(&self) -> CallToolResult {
        let mut guard = self.session.lock().await;
        let Some(s) = guard.as_mut() else { return done("no session was running") };
        if let Err(why) = may_stop(s).await {
            return fail(why);
        }
        let sandbox = matches!(s, Session::Sandbox(_));
        // Keep the session while it is not really gone, so session_stop can be called again.
        match s.stop() {
            Ok(left) => {
                // A hidden session waits for its folder to be free when dropped (up to a second while the guest
                // still holds a file): not on the async runtime's thread.
                let gone = guard.take();
                let _ = tokio::task::spawn_blocking(move || drop(gone)).await;
                self.generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                // Its own Sandbox is gone; one still running is another (the user's, or one whose processes could not
                // be confirmed as this session's): left as it is, and said.
                let other = sandbox && sandbox::running().unwrap_or(false);
                done(stopped_text(&left) + if other { SANDBOX_LEFT } else { "" })
            }
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Capture the agent desktop as JPEG: all of it, one window (window=title), or a part (region=[x,y,w,h], \
screen pixels, or window-relative with window) at full resolution; the reply names the rectangle returned, so a point \
on the image is that rectangle's corner plus its offset (when scaled, the offset times the ratio the reply gives).",
        annotations(read_only_hint = true)
    )]
    async fn screenshot(&self, Parameters(a): Parameters<ScreenshotArgs>) -> CallToolResult {
        let a_scaled = a.scale.is_some_and(|s| s < 1.0);
        let action = Action::Screenshot { scale: a.scale, quality: a.quality, region: a.region, window: a.window };
        match self.ask(action, Duration::from_secs(30)).await {
            Ok((r, jpeg)) => {
                // What the agent desktop answered is not trusted to be whole (indexing a missing key would panic).
                let Some((w, h)) = picture_size(&r.data) else {
                    return fail("the agent desktop's reply to screenshot names no picture size; the picture is not shown");
                };
                let b64 = base64::engine::general_purpose::STANDARD.encode(&jpeg);
                let rect = |k: &str| {
                    r.data.get(k).and_then(|v| v.as_array()).map(|a| a.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(","))
                };
                let mut text = format!("{w}x{h}");
                if let Some(cut) = rect("region") {
                    text.push_str(&format!(" of the region {cut} (screen pixels)"));
                    if let Some(asked) = rect("asked") {
                        text.push_str(&format!(" (clamped from {asked})"));
                    }
                }
                text.push_str(&per_pixel(&r.data, a_scaled));
                CallToolResult::success(vec![ContentBlock::image(b64, "image/jpeg"), ContentBlock::text(with_notes(text))])
            }
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Click a control on the agent desktop: by ref from ui_tree (preferred: acts on the control itself, \
no pointer, works where pointer clicks are ignored) or at a point x, y."
    )]
    async fn click(&self, Parameters(a): Parameters<ClickArgs>) -> CallToolResult {
        match self.do_click(a).await {
            Ok(m) => done(m),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Set the whole value of a text field or other value control by ref from ui_tree, without typing \
or focus. Use type_text when keystrokes matter (autocomplete, key handlers, a terminal)."
    )]
    async fn set_value(&self, Parameters(a): Parameters<SetValueArgs>) -> CallToolResult {
        match self.do_set_value(a).await {
            Ok(m) => done(m),
            Err(e) => fail(e),
        }
    }

    #[tool(description = "Type text into the focused control on the agent desktop. Any language; a newline presses Enter.")]
    async fn type_text(&self, Parameters(a): Parameters<TypeTextArgs>) -> CallToolResult {
        match self.do_type_text(a).await {
            Ok(m) => done(m),
            Err(e) => fail(e),
        }
    }

    #[tool(description = "Press one key or key chord on the agent desktop, e.g. \"enter\", \"ctrl+s\", \"alt+f4\", \"win+r\".")]
    async fn key(&self, Parameters(a): Parameters<KeyArgs>) -> CallToolResult {
        match self.do_key(a).await {
            Ok(m) => done(m),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Drag with a mouse button held: press at from, move there in small steps, release at to. On the hidden desktop \
this works for drags inside a window (sliders, canvases, text selection, resizing panes) in browsers, Electron and standard \
controls, only partly or not at all in apps that take the button's state from the real mouse (Godot 4, Tk), and not for drag \
and drop between windows or apps."
    )]
    async fn drag(&self, Parameters(a): Parameters<DragArgs>) -> CallToolResult {
        match self.do_drag(a).await {
            Ok(m) => done(m),
            Err(e) => fail(e),
        }
    }

    #[tool(description = "Scroll the mouse wheel at a point on the agent desktop.")]
    async fn scroll(&self, Parameters(a): Parameters<ScrollArgs>) -> CallToolResult {
        match self.do_scroll(a).await {
            Ok(m) => done(m),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Read the text on the agent desktop's clipboard (for example after the agent copied something there). \
Off on the hidden desktop unless the user allowed it, because that clipboard is the user's own.",
        annotations(read_only_hint = true)
    )]
    async fn clipboard_get(&self) -> CallToolResult {
        match self.ask_all(vec![Action::ClipboardGet], Instant::now() + Duration::from_secs(10), true).await.map(|mut v| v.remove(0)) {
            Ok((r, _)) => match r.data.get("text").and_then(|t| t.as_str()) {
                Some(t) => {
                    let n = r.data.get("chars").and_then(|n| n.as_u64()).unwrap_or(0);
                    let cut = t.chars().count() as u64;
                    let note = if n > cut { format!("\n(first {cut} of {n} characters)") } else { String::new() };
                    done(format!("{t}{note}"))
                }
                None => done("(the clipboard holds no text)"),
            },
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Put text on the agent desktop's clipboard, replacing what is there, so an app can paste it (ctrl+v). \
Off on the hidden desktop unless the user allowed it, because that clipboard is the user's own."
    )]
    async fn clipboard_set(&self, Parameters(a): Parameters<ClipboardSetArgs>) -> CallToolResult {
        // The inbox holds 4096 bytes: long text goes in pieces, each after the first appended to the clipboard.
        let chars: Vec<char> = a.text.chars().collect();
        let pieces: Vec<String> = if chars.is_empty() { vec![String::new()] } else { chars.chunks(500).map(|c| c.iter().collect()).collect() };
        let deadline = Instant::now() + Duration::from_secs(10) * pieces.len() as u32;
        let actions = pieces.into_iter().enumerate().map(|(i, text)| Action::ClipboardSet { text, append: i > 0 }).collect();
        if let Err(e) = self.ask_all(actions, deadline, true).await {
            return fail(e);
        }
        done(format!("clipboard set ({} characters)", chars.len()))
    }

    #[tool(
        description = "Start a program on the agent desktop (path, or a name: one found in Windows' own folder or on the PATH, or a registered program such as msedge). Hidden desktop only: \
notepad is refused (Windows 11 Notepad reopens the user's own tabs, and typing would go into their documents); \
so are shells, script hosts and batch files (cmd, powershell, pwsh, powershell_ise, conhost, wt, WindowsTerminal, OpenConsole, wsl, bash, git-bash, sh, wscript, cscript, mshta, \
.bat, .cmd) unless the user set DOPPEL_ALLOW_SHELL=1: run commands and write files with your own tools, it is the same \
computer; a program that is already running on the user's desktop hands new windows to that instance, so they open on the user's \
screen. So browsers (Edge, Chrome, Firefox) and Electron apps (VS Code, Cursor, Slack...) get a profile folder of the \
session's own, new and empty (signed in nowhere) and removed when the session ends, which makes them a separate instance: \
--user-data-dir=<folder> (VS Code also --extensions-dir=<folder>; Firefox -profile <folder>) is added in front of the \
args unless they give one, written exactly so and once (another spelling is refused); Edge also gets --inprivate, or it \
would sign the fresh profile in with the user's Microsoft account and sync their data. The reply says what was added. \
Explorer and Office cannot be separated this way; use the Sandbox backend for them. Not needed in Windows Sandbox."
    )]
    async fn launch(&self, Parameters(a): Parameters<LaunchArgs>) -> CallToolResult {
        match self.do_launch(a).await {
            Ok(m) => done(m),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "List top-level windows on the agent desktop, front to back (title, process, pid, rectangle, minimized, foreground) as JSON.",
        annotations(read_only_hint = true)
    )]
    async fn list_windows(&self) -> CallToolResult {
        match self.windows().await {
            Ok(w) => done_json(w.to_string()),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Hand the agent desktop to the person at the computer for what is theirs to do (a sign-in, a robot check, a choice only they can make), or wait for a person who took control. With reason: asks and answers at once; the reason shows in doppel watch and the tray. While it is the person's turn every other tool is refused and nothing can be read (they may be typing a password): tell the user what you need and end your turn, or call hand_off again with wait_s (up to 50) to wait. When they hand back, the reply says what changed: look again before acting and leave what they did as it is. cancel=true takes the request back. Do not use it for what you can do yourself."
    )]
    async fn hand_off(&self, Parameters(a): Parameters<HandOffArgs>) -> CallToolResult {
        // Shown to a person in a terminal line, a window and a balloon: plain text only, and not too long.
        let reason = a.reason.map(|r| doppel_proto::plain(&r, doppel_proto::REASON_MAX)).filter(|r| !r.is_empty());
        let cancel = a.cancel.unwrap_or(false);
        if cancel && reason.is_some() {
            return fail("give a reason to ask, or cancel=true to take the request back, not both");
        }
        let wait = Duration::from_secs(a.wait_s.unwrap_or(0).min(50) as u64);
        let until = Instant::now() + wait;
        let mut action = Action::HandOff { reason, cancel, stop: false };
        loop {
            let r = match self.ask(action, HAND_OFF_ASK).await {
                Ok((r, _)) => r,
                Err(e) => return fail(e),
            };
            let mine = r.data.get("state").and_then(|s| s.as_str()).is_none_or(|s| s == "agent");
            // The last look starts no later than wait_s after the call: it answers within wait_s plus one request.
            let left = until.saturating_duration_since(Instant::now());
            if mine || left.is_zero() {
                return done(hand_off_text(&r.data, cancel, wait.as_secs()));
            }
            tokio::time::sleep(left.min(Duration::from_millis(400))).await;
            action = Action::HandOff { reason: None, cancel: false, stop: false };
        }
    }

    #[tool(
        description = "UI Automation tree of a window on the agent desktop, one control per indented line: @ref (for click and set_value; valid for the last 4 ui_tree calls), role, \"name\", id=, value=, disabled/offscreen, [x,y,w,h] in the pixels click takes. Empty layout containers are folded; offscreen controls (scrolled away) are left out and counted unless offscreen=true; links show no URL. With find=\"text\" it lists only matching controls from the whole window, offscreen ones too. Prefer it over guessing coordinates from a screenshot.",
        annotations(read_only_hint = true)
    )]
    async fn ui_tree(&self, Parameters(a): Parameters<UiTreeArgs>) -> CallToolResult {
        let find = a.find.clone();
        let offscreen = a.offscreen.unwrap_or(false);
        match self.ask(Action::UiTree { window: a.window, depth: a.depth, find: a.find, offscreen }, Duration::from_secs(60)).await {
            Ok((r, _)) => {
                let tree = r.data.get("tree").and_then(|t| t.as_str()).unwrap_or_default();
                let mut text = tree.to_string();
                let searching = find.is_some();
                if let Some(f) = find.filter(|_| tree.is_empty()) {
                    let n = r.data.get("nodes").cloned().unwrap_or_default();
                    text = format!("no control whose name or id contains {f:?} ({n} controls searched)\n");
                }
                if r.data.get("blind_menu").and_then(|t| t.as_bool()) == Some(true) {
                    text.push_str("(an open menu here lists no items to UI Automation: read it on a screenshot and choose with the arrow keys and enter)\n");
                }
                if r.data.get("minimized").and_then(|t| t.as_bool()) == Some(true) {
                    text.push_str("(the window is minimized, so UI Automation shows only its title bar: window action=restore first)\n");
                }
                if r.data.get("truncated").and_then(|t| t.as_bool()) == Some(true) {
                    text.push_str("(stopped at the node limit; ask for a smaller depth, a more specific window, or use find)\n");
                }
                if r.data.get("too_deep").and_then(|t| t.as_bool()) == Some(true) {
                    text.push_str(if searching {
                        "(controls nested more than 100 deep were not searched)\n"
                    } else {
                        "(controls nested more than 100 deep are not listed: a `...` line marks where)\n"
                    });
                }
                if let Some(n) = r.data.get("left_out").and_then(|n| n.as_u64()).filter(|n| *n > 0) {
                    text.push_str(&format!("({n} offscreen controls left out; offscreen: true lists them, find searches them)\n"));
                }
                done(text)
            }
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Restore, minimize, maximize, bring to front, close or move/resize a window on the agent desktop by its \
title. It acts like the window's own title bar buttons and reads the window back: it fails, saying where the window is, \
when nothing changed. Restore a minimized window before ui_tree or clicks: minimized, it shows only its title bar."
    )]
    async fn window(&self, Parameters(a): Parameters<WindowArgs>) -> CallToolResult {
        match self.do_window(a).await {
            Ok(m) => done(m),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Wait on the agent desktop until a window title appears (title), goes away (title_gone), or a control \
shows up in ui_tree find (control, which answers with its rectangle), or until the screen stops changing (idle: true). \
Use it after launch, a click that opens a page or dialog, or a key that saves, instead of looking again and again.",
        annotations(read_only_hint = true)
    )]
    async fn wait_for(&self, Parameters(a): Parameters<WaitForArgs>) -> CallToolResult {
        match self.pinned(self.do_wait_for(a)).await {
            Ok(m) => done(m),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Run several steps in one call, in order: click, set_value, type_text, key, scroll, drag, launch, wait_for, each \
written as {\"tool\": \"key\", \"keys\": \"ctrl+l\"} with that tool's arguments. Stops at the first failure. Use it for \
steps whose result you can predict (focus a field, type, press enter, wait for the page), then look once."
    )]
    async fn batch(&self, Parameters(a): Parameters<BatchArgs>) -> CallToolResult {
        let n = a.steps.len();
        if n == 0 || n > 50 {
            return fail(format!("batch takes 1 to 50 steps, got {n}"));
        }
        self.pinned(self.run_batch(a.steps)).await
    }
}

impl Doppel {
    async fn run_batch(&self, steps: Vec<Step>) -> CallToolResult {
        let n = steps.len();
        let mut lines = Vec::new();
        for (i, step) in steps.into_iter().enumerate() {
            let r = match step {
                Step::Click(x) => self.do_click(x).await,
                Step::SetValue(x) => self.do_set_value(x).await,
                Step::TypeText(x) => self.do_type_text(x).await,
                Step::Key(x) => self.do_key(x).await,
                Step::Scroll(x) => self.do_scroll(x).await,
                Step::Drag(x) => self.do_drag(x).await,
                Step::Launch(x) => self.do_launch(x).await,
                Step::WaitFor(x) => self.do_wait_for(x).await,
                Step::Window(x) => self.do_window(x).await,
            };
            match r {
                Ok(m) => lines.push(format!("{}. {m}", i + 1)),
                Err(e) => {
                    lines.push(format!("{}. FAILED: {e}", i + 1));
                    match n - (i + 1) {
                        0 => {}
                        1 => lines.push(format!("step {n} not run")),
                        _ => lines.push(format!("steps {}-{n} not run", i + 2)),
                    }
                    return fail(lines.join("\n"));
                }
            }
        }
        done(lines.join("\n"))
    }
}

#[tool_handler]
impl ServerHandler for Doppel {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("doppeldesk", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "Your own Windows desktop, separate from the user's: start it with session_start, look with screenshot, act with click/type_text/key/scroll/launch. For what only the person can do there (a sign-in, a robot check), ask with hand_off. When the task is done, end with session_stop, unless the user wants to keep looking at the result (in the Sandbox, first get out what the user needs: stopping throws it away). If the doppeldesk skill is installed, read it before the first session. When a tool fails, do it again only if the error says nothing was done or to try again; otherwise look (screenshot, list_windows) at what happened first.",
            )
    }
}

#[cfg(test)]
mod contract_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_stop_says_what_it_could_not_end() {
        assert_eq!(stopped_text(&[]), "stopped");
        assert_eq!(stopped_text(&[412]), "stopped, but a program with a window on the agent desktop could not be ended and may still run without a window (pid 412): tell the user");
        assert_eq!(stopped_text(&[412, 9]), "stopped, but programs with a window on the agent desktop could not be ended and may still run without a window (pid 412, 9): tell the user");
    }

    #[test]
    fn session_stop_stops_only_on_the_guests_word_or_a_dead_guest() {
        let (fresh, old) = (Some(Duration::from_secs(1)), Some(Duration::from_secs(60)));
        // The guest said: the agent's turn, and no more control is given.
        assert_eq!(stop_verdict(Some(("agent", true)), fresh), Ok(()));
        // The person's turn, either way.
        assert!(stop_verdict(Some(("person", false)), fresh).unwrap_err().contains("the person has control"));
        assert!(stop_verdict(Some(("asked", false)), fresh).unwrap_err().contains("hand_off cancel=true"));
        // The agent's turn without the lock taken, or a state nobody knows: not a confirmation.
        assert!(stop_verdict(Some(("agent", false)), fresh).unwrap_err().contains("did not confirm"));
        assert!(stop_verdict(Some(("", true)), fresh).is_err());
        // No good answer (no reply, the request could not be sent, an unreadable reply) from a guest that still
        // beats: refused whatever its beat last said, asked and person included.
        assert!(stop_verdict(None, fresh).unwrap_err().contains("did not confirm"));
        assert!(stop_verdict(None, Some(Duration::from_millis(4_999))).is_err());
        // A dead guest (no beat for 5 s, or none at all) can always be stopped.
        assert_eq!(stop_verdict(None, old), Ok(()));
        assert_eq!(stop_verdict(None, Some(STOP_ASK)), Ok(()));
        assert_eq!(stop_verdict(None, None), Ok(()));
        // Only a beat file that is not there counts as no beat; one that cannot be looked at does not.
        use std::io::{Error, ErrorKind};
        assert_eq!(beat_age(Err(Error::from(ErrorKind::NotFound))), None);
        for kind in [ErrorKind::PermissionDenied, ErrorKind::Other, ErrorKind::TimedOut] {
            assert_eq!(beat_age(Err(Error::from(kind))), Some(Duration::ZERO));
            assert!(stop_verdict(None, beat_age(Err(Error::from(kind)))).is_err(), "{kind:?}");
        }
        assert_eq!(beat_age(Ok(std::time::SystemTime::now() + Duration::from_secs(60))), Some(Duration::ZERO), "a time in the future");
        assert!(beat_age(Ok(std::time::SystemTime::now() - Duration::from_secs(60))).unwrap() >= Duration::from_secs(59));
        // A stale beat does not overrule the guest's own word.
        assert!(stop_verdict(Some(("person", false)), old).is_err());
    }

    #[test]
    fn hand_off_answers_by_state() {
        let d = |v: serde_json::Value| v.as_object().unwrap().clone();
        let asked = hand_off_text(&d(serde_json::json!({"state": "asked", "since_s": 0, "reason": "sign in to the mail account"})), false, 0);
        assert!(asked.starts_with("asked the person: sign in to the mail account (waiting for 0 s). It shows in doppel watch"), "{asked}");
        let waited = hand_off_text(&d(serde_json::json!({"state": "asked", "since_s": 31, "reason": "sign in"})), false, 30);
        assert!(waited.starts_with("asked the person: sign in (waiting for 31 s, still so after waiting 30 s)."), "{waited}");
        let person = hand_off_text(&d(serde_json::json!({"state": "person", "since_s": 4, "reason": "sign in"})), false, 0);
        assert!(person.starts_with("the person has control of the agent desktop (for 4 s; you asked: sign in)."), "{person}");
        assert_eq!(hand_off_text(&d(serde_json::json!({"state": "agent"})), true, 0), "request taken back: it is your turn");
        // Handed back: the story is the note the guest sent along (added to the reply as any note is).
        assert_eq!(hand_off_text(&d(serde_json::json!({"state": "agent", "person": "the person had control..."})), false, 20), "it is your turn again");
        assert!(hand_off_text(&d(serde_json::json!({"state": "agent"})), false, 0).starts_with("it is your turn: nobody has control"));
    }

    #[test]
    fn a_screenshot_reply_without_a_size_is_an_error_not_a_panic() {
        let d = |v: serde_json::Value| v.as_object().unwrap().clone();
        assert_eq!(picture_size(&d(serde_json::json!({"width": 960, "height": 600, "file": "shot-000001.jpg"}))), Some((960, 600)));
        for bad in [
            serde_json::json!({"file": "shot-000001.jpg"}),
            serde_json::json!({"width": 960}),
            serde_json::json!({"width": "960", "height": 600}),
            serde_json::json!({"width": 0, "height": 600}),
            serde_json::json!({"width": -1, "height": 600}),
        ] {
            assert_eq!(picture_size(&d(bad.clone())), None, "{bad}");
        }
    }

    #[test]
    fn per_pixel_uses_the_sizes_returned() {
        let d = |v: serde_json::Value| v.as_object().unwrap().clone();
        assert_eq!(
            per_pixel(&d(serde_json::json!({"width": 9, "height": 9, "source": [99, 99]})), true),
            "; scaled: these 9x9 image pixels show 99x99 screen pixels (screen offset = image x * 99/9, image y * 99/9)"
        );
        assert_eq!(per_pixel(&d(serde_json::json!({"width": 99, "height": 99, "source": [99, 99]})), false), "");
        assert_eq!(per_pixel(&d(serde_json::json!({"width": 9, "height": 9})), true), "");
        assert_eq!(
            per_pixel(&d(serde_json::json!({"width": 1, "height": 1, "source": [1, 1]})), true),
            "; scaled: these 1x1 image pixels show 1x1 screen pixels (screen offset = image x * 1/1, image y * 1/1)"
        );
    }

    #[test]
    fn reads_the_default_backend() {
        assert_eq!(default_backend(None), Ok(None));
        assert_eq!(default_backend(Some("auto")), Ok(None));
        assert_eq!(default_backend(Some(" Hidden ")), Ok(Some(false)));
        assert_eq!(default_backend(Some("sandbox")), Ok(Some(true)));
        assert!(default_backend(Some("vm")).is_err());
    }

    #[test]
    fn matches_titles_case_insensitively() {
        let ws = serde_json::json!([{"title": "Program Manager"}, {"title": "Wikipedia - Microsoft Edge"}]);
        assert_eq!(title_match(&ws, "wikipedia").as_deref(), Some("Wikipedia - Microsoft Edge"));
        assert_eq!(title_match(&ws, "Notepad"), None);
        assert_eq!(titles(&serde_json::json!([])), "no windows");
    }

    #[test]
    fn reads_batch_steps() {
        let a: BatchArgs = serde_json::from_value(serde_json::json!({"steps": [
            {"tool": "key", "keys": "ctrl+l"},
            {"tool": "type_text", "text": "https://example.com\n"},
            {"tool": "wait_for", "title": "Example"},
            {"tool": "click", "x": 1, "y": 2, "double": true},
            {"tool": "click", "ref": "@3.7"},
            {"tool": "set_value", "ref": "@3.8", "value": "hi"},
            {"tool": "window", "window": "Notes", "action": "restore"},
        ]}))
        .unwrap();
        assert!(matches!(&a.steps[4], Step::Click(c) if c.target.as_deref() == Some("@3.7") && c.x.is_none()));
        assert!(matches!(&a.steps[5], Step::SetValue(s) if s.target == "@3.8" && s.value == "hi"));
        assert!(matches!(&a.steps[6], Step::Window(w) if w.window == "Notes" && matches!(w.action, WindowAction::Restore)));
        assert!(matches!(&a.steps[0], Step::Key(k) if k.keys == "ctrl+l"));
        assert!(matches!(&a.steps[2], Step::WaitFor(w) if w.title.as_deref() == Some("Example")));
        assert!(matches!(&a.steps[3], Step::Click(c) if c.double && c.y == Some(2)));
        assert!(serde_json::from_value::<BatchArgs>(serde_json::json!({"steps": [{"tool": "screenshot"}]})).is_err());
    }
}
