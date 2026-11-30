//! doppel: MCP server (stdio) that gives an agent its own Windows desktop.
//! Backends: Windows Sandbox on Pro/Enterprise/Education, a hidden desktop (CreateDesktop) on Home.
//!
//! Usage: doppel (from Explorer: the tray and the viewer) | doppel mcp | doppel watch [--session DIR] | doppel view | doppel tray | doppel skill [install [--dir DIR]] | doppel --version

mod hidden;
mod mailbox;
mod sandbox;
mod skill;
mod text;
mod tools;
mod tray;
mod tray_menu;
mod view;
mod view_input;
mod watch;
mod watch_back;
mod watch_set;
mod watch_draw;
mod watch_cam;
mod watch_look;
mod watch_move;
mod watch_input;
mod watch_agent;
mod watch_frame;

use rmcp::{ServiceExt, transport::stdio};

/// Add a line to `crash.log` in `dir`. Nothing depends on it: a line that cannot be written is left out.
fn crash_line(dir: &std::path::Path, what: &str) {
    use std::io::Write;
    let _ = std::fs::create_dir_all(dir); // a first run that panics before any session made it
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("crash.log")) {
        let _ = writeln!(f, "{} doppel {} {}: {what}", doppel_proto::now_ms(), env!("CARGO_PKG_VERSION"), std::env::args().nth(1).unwrap_or_default());
    }
}

/// A panic in any of the commands (a watch window that was suddenly gone, 2026-11-27) is written to
/// `%LOCALAPPDATA%\doppeldesk\crash.log` with where it happened, besides stderr, which a window started from
/// the tray or a closed console never shows. Nothing is written while nothing panics.
fn record_panics() {
    let Some(local) = std::env::var_os("LOCALAPPDATA") else { return };
    let dir = std::path::PathBuf::from(local).join("doppeldesk");
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        crash_line(&dir, &info.to_string());
        before(info);
    }));
}

/// Whether this process is alone on its console: Windows made the console for it (started from Explorer), no shell
/// shares it.
fn console_alone() -> bool {
    let mut ids = [0u32; 4];
    alone(unsafe { windows::Win32::System::Console::GetConsoleProcessList(&mut ids) })
}

/// From how many processes share the console (`GetConsoleProcessList`; 0: it failed, or there is no console).
fn alone(count: u32) -> bool {
    count == 1
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    record_panics();
    match std::env::args().nth(1).as_deref() {
        Some("mcp") => {
            let doppel = tools::Doppel::default();
            let service = doppel.clone().serve(stdio()).await?;
            let ended = service.waiting().await;
            doppel.shutdown().await; // the client went away: do not leave a sandbox running
            ended?;
        }
        Some("skill") => {
            let rest: Vec<String> = std::env::args().skip(2).collect();
            if let Err(e) = skill::run(&rest) {
                eprintln!("doppel skill: {e}");
                std::process::exit(1);
            }
        }
        Some("watch") => {
            // `--session DIR`: the session to show first (the tray's menu passes it).
            let args: Vec<std::ffi::OsString> = std::env::args_os().skip(2).collect();
            let session = match args.as_slice() {
                [] => None,
                // Made whole as the sessions found are (from the current folder), else a relative one is never one of them.
                [flag, dir] if flag == "--session" => Some(std::path::absolute(dir).unwrap_or_else(|_| dir.into())),
                _ => {
                    eprintln!("usage: doppel watch [--session DIR]");
                    std::process::exit(2);
                }
            };
            if let Err(e) = watch::run(session) {
                eprintln!("doppel watch: {e}");
                std::process::exit(1);
            }
        }
        Some("tray") => {
            if let Err(e) = tray::run() {
                eprintln!("doppel tray: {e}");
                std::process::exit(1);
            }
        }
        Some("view") => {
            if let Err(e) = view::run() {
                eprintln!("doppel view: {e}");
                std::process::exit(1);
            }
        }
        Some("--version") | Some("-V") => println!("doppel {}", env!("CARGO_PKG_VERSION")),
        // Opened by itself (a double click in Explorer: the console is this process's alone): the tray and the
        // viewer, with no console. Typed in a terminal (the console is the shell's too): the usage, as before.
        None if console_alone() => {
            let _ = unsafe { windows::Win32::System::Console::FreeConsole() };
            tray::start();
            tray::open_watch_at(None);
        }
        _ => {
            eprintln!("usage: doppel          (opened from Explorer, with no arguments) the tray and the viewer\n       doppel mcp      run the MCP server on stdio\n       doppel watch    watch the agent desktop in a window, with its pointer; --session DIR shows that session first\n       doppel view     watch the agent desktop in this terminal (Sixel)\n       doppel tray     an icon in the notification area: sessions, the viewer, a notice when one starts\n       doppel skill    print the agent skill; `doppel skill install [--dir DIR]` installs it (default ~/.claude/skills)\n       doppel --version");
            std::process::exit(2);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn opened_by_itself_only_when_alone_on_its_console() {
        assert!(super::alone(1), "a double click: Windows made the console for this process");
        assert!(!super::alone(2) && !super::alone(3), "a shell shares it: the usage, as before");
        assert!(!super::alone(0), "no console, or the call failed: not taken for a double click");
    }

    #[test]
    fn a_crash_is_added_to_the_log_with_what_ran() {
        let dir = std::env::temp_dir().join(format!("doppel-crash-test-{}", std::process::id()));
        // The folder is not there yet: the first panic of a first run is recorded too.
        super::crash_line(&dir, "panicked at src/watch.rs:1:2:\nboom");
        super::crash_line(&dir, "second");
        let text = std::fs::read_to_string(dir.join("crash.log")).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(text.contains(concat!(" doppel ", env!("CARGO_PKG_VERSION"), " ")) && text.contains("src/watch.rs:1:2") && text.contains("boom"), "{text}");
        assert!(text.trim_end().ends_with(": second"), "added, not written over: {text}");
    }
}
