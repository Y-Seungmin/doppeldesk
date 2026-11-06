//! The v1 MCP tools. Every tool is declared with its final arguments so clients can see the shape now;
//! the bodies are filled in backend by backend.

use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use doppel_proto::{Action, Button};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig};
use rmcp::{ServerHandler, tool, tool_handler, tool_router};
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

    /// Dropping a Hidden session kills its job; a Sandbox has to be closed by hand.
    fn stop(self) {
        if let Session::Sandbox(_) = self {
            sandbox::stop();
        }
    }
}

/// One agent desktop per server. The lock also keeps one mailbox request in flight at a time.
#[derive(Clone, Default)]
pub struct Doppel {
    session: Arc<Mutex<Option<Session>>>,
}

impl Doppel {
    /// Called when the MCP client goes away, so no agent desktop is left running.
    pub async fn shutdown(&self) {
        if let Some(s) = self.session.lock().await.take() {
            s.stop();
        }
    }

    /// The hidden desktop's clipboard is the user's own: reading it could hand the agent whatever the user copied
    /// (a password), writing it replaces that. Only the user can allow it, in the server's environment.
    async fn clipboard_allowed(&self) -> Result<(), String> {
        if let Some(Session::Hidden(_)) = self.session.lock().await.as_ref()
            && std::env::var(SHARED_CLIPBOARD_ENV).as_deref() != Ok("1")
        {
            return Err(format!(
                "the hidden desktop shares the user's own clipboard, so clipboard_get and clipboard_set are off there; \
                 type text with type_text instead. The user can allow them by setting {SHARED_CLIPBOARD_ENV}=1 in this \
                 MCP server's environment. In Windows Sandbox the clipboard is separate and always available."
            ));
        }
        Ok(())
    }

    async fn ask(&self, action: Action, timeout: Duration) -> Result<(doppel_proto::Response, Vec<u8>), String> {
        let mut guard = self.session.lock().await;
        let mb = guard.as_mut().ok_or("no session: call session_start first")?.mailbox();
        let r = mb.request(action, timeout).await?;
        let file = match r.data.get("file").and_then(|f| f.as_str()) {
            Some(name) => mb.take_file(name)?,
            None => Vec::new(),
        };
        Ok((r, file))
    }
}

const HIDDEN_LIMITS: &str = "hidden desktop (no Windows Sandbox): input goes in as window messages, so browsers, \
Electron and standard controls work, but apps that read the real cursor (games, some custom-drawn UIs) may ignore \
clicks. Not a security boundary: programs run as the user. A program that is already open on the user's desktop \
(a browser with the same profile) may open its window there instead: launch browsers and Electron apps with their \
own --user-data-dir (see launch). The clipboard is the user's own: copying (ctrl+c, ctrl+x) replaces what the user \
had copied, and pasting inserts it, so avoid both unless the user asked for it; clipboard_get and clipboard_set are \
off here unless the user allowed them.";

#[derive(Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum BackendChoice {
    /// Sandbox when Windows Sandbox is available, otherwise the hidden desktop.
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
}

#[derive(Deserialize, JsonSchema, Default, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    #[default]
    Left,
    Right,
    Middle,
}

#[derive(Deserialize, JsonSchema)]
pub struct ClickArgs {
    /// Screen x in the agent desktop's pixels (as in a screenshot at scale 1).
    pub x: i32,
    pub y: i32,
    #[serde(default)]
    pub button: MouseButton,
    #[serde(default)]
    pub double: bool,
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

/// Set by the user in the MCP server's environment to let the hidden desktop's clipboard tools work.
const SHARED_CLIPBOARD_ENV: &str = "DOPPEL_SHARED_CLIPBOARD";

#[derive(Deserialize, JsonSchema)]
pub struct LaunchArgs {
    /// Program path or name on the agent desktop.
    pub command: String,
    /// Command-line arguments. On the hidden desktop give browsers and Electron apps their own profile here,
    /// e.g. Edge/Chrome ["--user-data-dir=C:\\Temp\\dd-edge", "--no-first-run", url],
    /// VS Code ["--user-data-dir=C:\\Temp\\dd-code", "--extensions-dir=C:\\Temp\\dd-code-ext", file].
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
}

fn fail(msg: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(msg)])
}

fn done(msg: impl Into<String>) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(msg)])
}

#[tool_router]
impl Doppel {
    #[tool(description = "Start the agent's own desktop. Nothing appears on the user's screen. Takes 10-60 s the first time.")]
    async fn session_start(&self, Parameters(a): Parameters<SessionStartArgs>) -> CallToolResult {
        let mut guard = self.session.lock().await;
        match guard.as_ref() {
            Some(Session::Sandbox(s)) => return done(format!("already running (sandbox, booted in {:.1} s)", s.boot.as_secs_f64())),
            Some(Session::Hidden(h)) => return done(format!("already running (hidden desktop, ready in {:.1} s)", h.boot.as_secs_f64())),
            None => {}
        }
        let use_sandbox = match a.backend {
            BackendChoice::Sandbox => true,
            BackendChoice::Hidden => false,
            BackendChoice::Auto => sandbox::available(),
        };
        if !use_sandbox {
            return match Hidden::start().await {
                Ok(h) => {
                    let msg = format!("{HIDDEN_LIMITS}\nready in {:.1} s", h.boot.as_secs_f64());
                    *guard = Some(Session::Hidden(h));
                    done(msg)
                }
                Err(e) => fail(e),
            };
        }
        let opts = sandbox::Options { network: a.network.unwrap_or(true), memory_mb: a.memory_mb.unwrap_or(4096) };
        match Sandbox::start(opts).await {
            Ok(sb) => {
                let msg = format!("sandbox ready in {:.1} s", sb.boot.as_secs_f64());
                *guard = Some(Session::Sandbox(sb));
                done(msg)
            }
            Err(e) => fail(e),
        }
    }

    #[tool(description = "Stop the agent desktop and throw it away.")]
    async fn session_stop(&self) -> CallToolResult {
        match self.session.lock().await.take() {
            Some(s) => {
                s.stop();
                done("stopped")
            }
            None => done("no session was running"),
        }
    }

    #[tool(description = "Capture the agent desktop as JPEG.")]
    async fn screenshot(&self, Parameters(a): Parameters<ScreenshotArgs>) -> CallToolResult {
        match self.ask(Action::Screenshot { scale: a.scale, quality: a.quality }, Duration::from_secs(30)).await {
            Ok((r, jpeg)) => {
                let (w, h) = (&r.data["width"], &r.data["height"]);
                let b64 = base64::engine::general_purpose::STANDARD.encode(&jpeg);
                CallToolResult::success(vec![ContentBlock::image(b64, "image/jpeg"), ContentBlock::text(format!("{w}x{h}"))])
            }
            Err(e) => fail(e),
        }
    }

    #[tool(description = "Click at a point on the agent desktop.")]
    async fn click(&self, Parameters(a): Parameters<ClickArgs>) -> CallToolResult {
        let button = match a.button {
            MouseButton::Left => Button::Left,
            MouseButton::Right => Button::Right,
            MouseButton::Middle => Button::Middle,
        };
        match self.ask(Action::Click { x: a.x, y: a.y, button, double: a.double }, Duration::from_secs(10)).await {
            Ok(_) => done(format!("clicked {},{}", a.x, a.y)),
            Err(e) => fail(e),
        }
    }

    #[tool(description = "Type text into the focused control on the agent desktop. Any language; a newline presses Enter.")]
    async fn type_text(&self, Parameters(a): Parameters<TypeTextArgs>) -> CallToolResult {
        // The inbox holds 4096 bytes; 500 chars stay under it even when every char is escaped.
        let chars: Vec<char> = a.text.chars().collect();
        for chunk in chars.chunks(500) {
            let text: String = chunk.iter().collect();
            if let Err(e) = self.ask(Action::TypeText { text }, Duration::from_secs(30)).await {
                return fail(e);
            }
        }
        done(format!("typed {} chars", chars.len()))
    }

    #[tool(description = "Press one key or key chord on the agent desktop, e.g. \"enter\", \"ctrl+s\", \"alt+f4\", \"win+r\".")]
    async fn key(&self, Parameters(a): Parameters<KeyArgs>) -> CallToolResult {
        if let Err(e) = doppel_proto::parse_chord(&a.keys) {
            return fail(e);
        }
        match self.ask(Action::Key { keys: a.keys.clone() }, Duration::from_secs(10)).await {
            Ok(_) => done(format!("pressed {}", a.keys)),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Drag with a mouse button held: press at from, move there in small steps, release at to. On the hidden desktop \
this works for drags inside a window (sliders, canvases, text selection, resizing panes) but not for drag and drop between windows or apps."
    )]
    async fn drag(&self, Parameters(a): Parameters<DragArgs>) -> CallToolResult {
        let button = match a.button {
            MouseButton::Left => Button::Left,
            MouseButton::Right => Button::Right,
            MouseButton::Middle => Button::Middle,
        };
        let action = Action::Drag { from_x: a.from_x, from_y: a.from_y, to_x: a.to_x, to_y: a.to_y, button };
        match self.ask(action, Duration::from_secs(10)).await {
            Ok(_) => done(format!("dragged {},{} -> {},{}", a.from_x, a.from_y, a.to_x, a.to_y)),
            Err(e) => fail(e),
        }
    }

    #[tool(description = "Scroll the mouse wheel at a point on the agent desktop.")]
    async fn scroll(&self, Parameters(a): Parameters<ScrollArgs>) -> CallToolResult {
        match self.ask(Action::Scroll { x: a.x, y: a.y, dy: a.dy }, Duration::from_secs(10)).await {
            Ok(_) => done(format!("scrolled {} at {},{}", a.dy, a.x, a.y)),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Read the text on the agent desktop's clipboard (for example after the agent copied something there). \
Off on the hidden desktop unless the user allowed it, because that clipboard is the user's own."
    )]
    async fn clipboard_get(&self) -> CallToolResult {
        if let Err(e) = self.clipboard_allowed().await {
            return fail(e);
        }
        match self.ask(Action::ClipboardGet, Duration::from_secs(10)).await {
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
        if let Err(e) = self.clipboard_allowed().await {
            return fail(e);
        }
        // The inbox holds 4096 bytes: long text goes in pieces, each after the first appended to the clipboard.
        let chars: Vec<char> = a.text.chars().collect();
        let pieces: Vec<String> = if chars.is_empty() { vec![String::new()] } else { chars.chunks(500).map(|c| c.iter().collect()).collect() };
        for (i, text) in pieces.into_iter().enumerate() {
            if let Err(e) = self.ask(Action::ClipboardSet { text, append: i > 0 }, Duration::from_secs(10)).await {
                return fail(e);
            }
        }
        done(format!("clipboard set ({} characters)", chars.len()))
    }

    #[tool(
        description = "Start a program on the agent desktop (path, or a name found on its PATH such as notepad). Hidden desktop only: \
a program that is already running on the user's desktop hands new windows to that instance, so they open on the user's \
screen. Start browsers (Edge, Chrome) and Electron apps (VS Code, Cursor, Slack...) with their own empty profile folder, \
--user-data-dir=<folder> (VS Code also --extensions-dir=<folder>), which makes them a separate instance. Explorer and \
Office cannot be separated this way; use the Sandbox backend for them. Not needed in Windows Sandbox."
    )]
    async fn launch(&self, Parameters(a): Parameters<LaunchArgs>) -> CallToolResult {
        let action = Action::Launch { command: a.command.clone(), args: a.args };
        match self.ask(action, Duration::from_secs(30)).await {
            Ok((r, _)) => done(format!("launched {} (pid {})", a.command, r.data.get("pid").cloned().unwrap_or_default())),
            Err(e) => fail(e),
        }
    }

    #[tool(description = "List top-level windows on the agent desktop, front to back (title, process, pid, rectangle, minimized, foreground) as JSON.")]
    async fn list_windows(&self) -> CallToolResult {
        match self.ask(Action::ListWindows, Duration::from_secs(10)).await {
            Ok((r, _)) => done(r.data.get("windows").cloned().unwrap_or_default().to_string()),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "UI Automation tree of a window on the agent desktop, one control per indented line: role, \"name\", id=, value=, disabled/offscreen, [x,y,w,h] in the pixels click takes. Empty layout containers are folded. With find=\"text\" it lists only matching controls from the whole window. Prefer it over guessing coordinates from a screenshot."
    )]
    async fn ui_tree(&self, Parameters(a): Parameters<UiTreeArgs>) -> CallToolResult {
        let find = a.find.clone();
        match self.ask(Action::UiTree { window: a.window, depth: a.depth, find: a.find }, Duration::from_secs(60)).await {
            Ok((r, _)) => {
                let tree = r.data.get("tree").and_then(|t| t.as_str()).unwrap_or_default();
                let mut text = tree.to_string();
                if let Some(f) = find.filter(|_| tree.is_empty()) {
                    let n = r.data.get("nodes").cloned().unwrap_or_default();
                    text = format!("no control whose name or id contains {f:?} ({n} controls searched)\n");
                }
                if r.data.get("truncated").and_then(|t| t.as_bool()) == Some(true) {
                    text.push_str("(stopped at the node limit; ask for a smaller depth, a more specific window, or use find)\n");
                }
                done(text)
            }
            Err(e) => fail(e),
        }
    }
}

#[tool_handler]
impl ServerHandler for Doppel {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("doppeldesk", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "Your own Windows desktop, separate from the user's: start it with session_start, look with screenshot, act with click/type_text/key/scroll/launch.",
            )
    }
}
