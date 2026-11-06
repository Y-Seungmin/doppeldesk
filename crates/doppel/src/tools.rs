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

use crate::sandbox::{self, Sandbox};

/// One agent desktop per server. The lock also keeps one mailbox request in flight at a time.
#[derive(Clone, Default)]
pub struct Doppel {
    session: Arc<Mutex<Option<Sandbox>>>,
}

impl Doppel {
    /// Called when the MCP client goes away, so no sandbox is left running.
    pub async fn shutdown(&self) {
        if self.session.lock().await.take().is_some() {
            sandbox::stop();
        }
    }

    async fn ask(&self, action: Action, timeout: Duration) -> Result<(doppel_proto::Response, Vec<u8>), String> {
        let mut guard = self.session.lock().await;
        let sb = guard.as_mut().ok_or("no session: call session_start first")?;
        let r = sb.request(action, timeout).await?;
        let file = match r.data.get("file").and_then(|f| f.as_str()) {
            Some(name) => sb.take_file(name)?,
            None => Vec::new(),
        };
        Ok((r, file))
    }
}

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
pub struct LaunchArgs {
    /// Program path or name on the agent desktop.
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
}

#[derive(Deserialize, JsonSchema, Default)]
pub struct UiTreeArgs {
    /// Window title (substring). Default: the foreground window.
    pub window: Option<String>,
    /// Default 6.
    pub depth: Option<u32>,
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
        if let Some(sb) = guard.as_ref() {
            return done(format!("already running (sandbox, booted in {:.1} s)", sb.boot.as_secs_f64()));
        }
        let use_sandbox = match a.backend {
            BackendChoice::Sandbox => true,
            BackendChoice::Hidden => false,
            BackendChoice::Auto => sandbox::available(),
        };
        if !use_sandbox {
            return fail("the hidden-desktop backend (Windows Home) is not implemented yet; Windows Sandbox is needed for now");
        }
        let opts = sandbox::Options { network: a.network.unwrap_or(true), memory_mb: a.memory_mb.unwrap_or(4096) };
        match Sandbox::start(opts).await {
            Ok(sb) => {
                let msg = format!("sandbox ready in {:.1} s", sb.boot.as_secs_f64());
                *guard = Some(sb);
                done(msg)
            }
            Err(e) => fail(e),
        }
    }

    #[tool(description = "Stop the agent desktop and throw it away.")]
    async fn session_stop(&self) -> CallToolResult {
        if self.session.lock().await.take().is_none() {
            return done("no session was running");
        }
        sandbox::stop();
        done("stopped")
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

    #[tool(description = "Scroll the mouse wheel at a point on the agent desktop.")]
    async fn scroll(&self, Parameters(a): Parameters<ScrollArgs>) -> CallToolResult {
        match self.ask(Action::Scroll { x: a.x, y: a.y, dy: a.dy }, Duration::from_secs(10)).await {
            Ok(_) => done(format!("scrolled {} at {},{}", a.dy, a.x, a.y)),
            Err(e) => fail(e),
        }
    }

    #[tool(description = "Start a program on the agent desktop (path, or a name found on its PATH such as notepad).")]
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
        description = "UI Automation tree of a window on the agent desktop, one control per indented line: role, \"name\", id=, value=, disabled/offscreen, [x,y,w,h] in the pixels click takes. Prefer it over guessing coordinates from a screenshot."
    )]
    async fn ui_tree(&self, Parameters(a): Parameters<UiTreeArgs>) -> CallToolResult {
        match self.ask(Action::UiTree { window: a.window, depth: a.depth }, Duration::from_secs(60)).await {
            Ok((r, _)) => {
                let tree = r.data.get("tree").and_then(|t| t.as_str()).unwrap_or_default();
                let mut text = tree.to_string();
                if r.data.get("truncated").and_then(|t| t.as_bool()) == Some(true) {
                    text.push_str("(stopped at the node limit; ask for a smaller depth or a more specific window)\n");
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
