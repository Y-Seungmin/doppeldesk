//! Runs inside Windows Sandbox (started by the .wsb logon command), or on the hidden desktop the host creates on
//! Windows Home (`--hidden`). Reads `inbox.json` in place, writes `res-<seq>.json` through a temp file + rename.
//! See `doppel-proto` for why.
//!
//! Usage: doppel-guest [mailbox dir] [--hidden]   (default C:\agent\mailbox)
//! `--hidden` never uses SendInput or SetCursorPos, which would act on the user's own desktop.

// No console window: it would sit on the agent's desktop and cover the apps it works with.
#![windows_subsystem = "windows"]

mod capture;
mod clipboard;
mod hidden_input;
mod input;
mod launch;
mod refs;
mod live;
mod sixel;
mod ui_tree;
mod windows_list;

use std::fs::{self, OpenOptions};
use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use doppel_proto::{
    Action, CTL_ACK_NAME, CTL_NAME, ControlAck, INBOX_NAME, Inbox, READY_NAME, Response, decode_control, decode_inbox,
    response_name,
};

const FILE_SHARE_READ_WRITE_DELETE: u32 = 0x1 | 0x2 | 0x4;

fn main() {
    // Physical pixels for capture and clicks, and COM for WIC.
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    let hidden = std::env::args().skip(1).any(|a| a == "--hidden");
    let dir = std::env::args().skip(1).find(|a| !a.starts_with("--")).map(PathBuf::from);
    let dir = dir.unwrap_or_else(|| PathBuf::from(r"C:\agent\mailbox"));
    let ready = serde_json::json!({ "version": env!("CARGO_PKG_VERSION"), "user": std::env::var("USERNAME").ok(), "hidden": hidden });
    put(&dir, READY_NAME, &ready);
    let inbox = dir.join(INBOX_NAME);
    let mut done = 0u64;
    let mut viewer = live::Viewer::default();
    let ctl = dir.join(CTL_NAME);
    let mut ctl_done = 0u64;
    loop {
        if let Some(raw) = read_shared(&inbox) {
            let reply = match decode_inbox(&raw, done) {
                Inbox::Idle => None,
                Inbox::New(req) => Some(handle(&dir, req.seq, req.action, hidden)),
                Inbox::Bad { seq, error } => Some(Response { seq, ok: false, error: Some(error), ..Default::default() }),
            };
            if let Some(res) = reply {
                done = res.seq;
                put(&dir, &response_name(res.seq), &serde_json::to_value(&res).unwrap_or_default());
            }
        }
        // Input from the person at the viewer. Only plain input is run; replies would have nowhere to go.
        if let Some(c) = read_shared(&ctl).and_then(|raw| decode_control(&raw, ctl_done)) {
            for a in c.actions {
                if matches!(a, Action::Click { .. } | Action::Drag { .. } | Action::TypeText { .. } | Action::Key { .. } | Action::Scroll { .. }) {
                    let _ = handle(&dir, 0, a, hidden);
                }
            }
            ctl_done = c.seq;
            put(&dir, CTL_ACK_NAME, &serde_json::to_value(ControlAck { seq: c.seq }).unwrap_or_default());
        }
        viewer.tick(&dir, hidden);
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn handle(dir: &Path, seq: u64, action: Action, hidden: bool) -> Response {
    let mut res = Response { seq, ok: true, ..Default::default() };
    match &action {
        Action::Click { x, y, button, double } => {
            let kind = match (button, double) {
                (doppel_proto::Button::Right, _) => "right_click",
                (_, true) => "double_click",
                _ => "click",
            };
            live::note(kind, Some((*x, *y)), "");
        }
        Action::TypeText { text } => live::note("type", None, text),
        Action::Key { keys } => live::note("key", None, keys),
        Action::Scroll { x, y, dy } => live::note("scroll", Some((*x, *y)), if *dy > 0 { "down" } else { "up" }),
        Action::Drag { to_x, to_y, .. } => live::note("drag", Some((*to_x, *to_y)), ""),
        Action::Launch { command, .. } => live::note("launch", None, command),
        _ => {} // ClickRef and SetValue note themselves, with the control's place and name
    }
    let outcome: Result<(), String> = match action {
        Action::Ping => Ok(()),
        Action::Screenshot { scale, quality } => {
            let name = format!("shot-{seq:06}.jpg");
            let tmp = dir.join(format!(".tmp-{name}"));
            capture::screenshot_jpeg(&tmp, scale.unwrap_or(1.0).clamp(0.1, 1.0), quality.unwrap_or(80), hidden)
                .map_err(|e| e.to_string())
                .and_then(|shot| {
                    fs::rename(&tmp, dir.join(&name)).map_err(|e| e.to_string())?;
                    let d = &mut res.data;
                    d.insert("file".into(), name.into());
                    d.insert("width".into(), shot.width.into());
                    d.insert("height".into(), shot.height.into());
                    d.insert("bytes".into(), shot.bytes.into());
                    d.insert("t_capture_ms".into(), (shot.t_capture_ms as u64).into());
                    d.insert("t_encode_ms".into(), (shot.t_encode_ms as u64).into());
                    Ok(())
                })
        }
        Action::Click { x, y, button, double } if hidden => hidden_input::click(x, y, button, double),
        Action::TypeText { text } if hidden => hidden_input::type_text(&text),
        Action::Key { keys } if hidden => hidden_input::key(&keys),
        Action::Scroll { x, y, dy } if hidden => hidden_input::scroll(x, y, dy),
        Action::Drag { from_x, from_y, to_x, to_y, button } if hidden => hidden_input::drag((from_x, from_y), (to_x, to_y), button),
        Action::Click { x, y, button, double } => input::click(x, y, button, double).map_err(|e| e.to_string()),
        Action::TypeText { text } => input::type_text(&text),
        Action::Key { keys } => input::key(&keys),
        Action::Scroll { x, y, dy } => input::scroll(x, y, dy).map_err(|e| e.to_string()),
        Action::Drag { from_x, from_y, to_x, to_y, button } => {
            input::drag((from_x, from_y), (to_x, to_y), button).map_err(|e| e.to_string())
        }
        Action::Launch { command, args } => launch::launch(&command, &args, !hidden).map(|pid| {
            res.data.insert("pid".into(), pid.into());
        }),
        Action::ClipboardGet => clipboard::get().map(|t| {
            let text = t.map(|t| {
                let n = t.chars().count();
                res.data.insert("chars".into(), n.into());
                t.chars().take(clipboard::MAX_GET_CHARS).collect::<String>()
            });
            res.data.insert("text".into(), text.into());
        }),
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
        Action::UiTree { window, depth, find } => ui_tree::tree(window.as_deref(), depth.unwrap_or(6).clamp(1, 30), find.as_deref()).map(|t| {
            res.data.insert("tree".into(), t.text.into());
            res.data.insert("nodes".into(), t.nodes.into());
            res.data.insert("truncated".into(), t.truncated.into());
        }),
    };
    if let Err(e) = outcome {
        res.ok = false;
        res.error = Some(e);
    }
    res
}

/// The host keeps the file open for writing, so open with full sharing.
fn read_shared(path: &Path) -> Option<Vec<u8>> {
    let mut f = OpenOptions::new().read(true).share_mode(FILE_SHARE_READ_WRITE_DELETE).open(path).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    Some(buf)
}

fn put(dir: &Path, name: &str, value: &serde_json::Value) {
    let tmp = dir.join(format!(".tmp-{name}"));
    if fs::write(&tmp, value.to_string()).is_ok() {
        let _ = fs::rename(&tmp, dir.join(name));
    }
}
