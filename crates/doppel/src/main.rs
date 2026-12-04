//! doppel: MCP server (stdio) that gives an agent its own Windows desktop.
//! Backends: Windows Sandbox on Pro/Enterprise/Education, a hidden desktop (CreateDesktop) on Home.
//!
//! Usage: doppel (from Explorer: the tray and the viewer) | doppel mcp | doppel watch | doppel view | doppel tray | doppel skill [install [--dir DIR]] | doppel --version

mod hidden;
mod mailbox;
mod sandbox;
mod register;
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

/// Writes a long text (the licences, the skill) to standard output. A reader that stops early (`| more` and q,
/// `| Select-Object -First 5`) closes the pipe: not an error of ours, and print! panicked on it, with a line in the
/// crash log.
fn print_all(text: &str) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(text.as_bytes()).and_then(|_| out.flush());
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

/// The guest's own arguments when this run is the guest: this exe under the name doppel-guest.exe (`exe`, the copy
/// the Sandbox's logon command starts, with no arguments given), or `doppel guest ...`. None otherwise.
fn guest_args<'a>(exe: Option<&std::path::Path>, args: &'a [String]) -> Option<&'a [String]> {
    if exe.and_then(|e| e.file_stem()).is_some_and(|s| s.eq_ignore_ascii_case("doppel-guest")) {
        return Some(args.get(1..).unwrap_or_default());
    }
    (args.get(1).map(String::as_str) == Some("guest")).then(|| &args[2..])
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // The helper on the agent desktop is this same exe: it runs first, without tokio's runtime and the crash log of
    // the commands, as the doppel-guest.exe it was before.
    let args: Vec<String> = std::env::args().collect();
    if let Some(rest) = guest_args(std::env::current_exe().ok().as_deref(), &args) {
        doppel_guest::run(rest);
        return Ok(());
    }
    tokio::runtime::Builder::new_multi_thread().enable_all().build()?.block_on(commands())
}

async fn commands() -> Result<(), Box<dyn std::error::Error>> {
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
            if let Err(e) = watch::run() {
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
        Some("register") => {
            let rest: Vec<String> = std::env::args().skip(2).collect();
            if let Err(e) = register::run(&rest) {
                eprintln!("doppel register: {e}");
                std::process::exit(1);
            }
        }
        // The licences of what is built in: as the release ships them beside it, also in the exe itself.
        Some("licenses") => print_all(&format!("{}\n{}", include_str!("../../../LICENSE"), include_str!("../../../THIRD-PARTY-NOTICES.txt"))),
        Some("--version") | Some("-V") => println!("doppel {}", env!("CARGO_PKG_VERSION")),
        // Opened by itself (a double click in Explorer: the console is this process's alone): the tray and the
        // viewer, with no console. Typed in a terminal (the console is the shell's too): the usage, as before.
        None if console_alone() => {
            // Started before the console is let go: after it, the standard handles a child would get are gone, and
            // starting it fails (found on the real screen, 2026-11-30: neither came).
            tray::start();
            tray::open_watch();
            let _ = unsafe { windows::Win32::System::Console::FreeConsole() };
        }
        _ => {
            eprintln!("usage: doppel          (opened from Explorer, with no arguments) the tray and the viewer\n       doppel mcp      run the MCP server on stdio\n       doppel watch    watch the agent desktop in a window, with its pointer\n       doppel view     watch the agent desktop in this terminal (Sixel)\n       doppel tray     an icon in the notification area: sessions, the viewer, a notice when one starts\n       doppel skill    print the agent skill; `doppel skill install [--dir DIR]` installs it (default ~/.claude/skills)\n       doppel register the commands that register this exe, where it is now, with Claude Code (again after moving it)\n       doppel licenses the licences of doppeldesk and of what is built into it\n       doppel --version");
            std::process::exit(2);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_guest_runs_under_its_name_or_its_command() {
        use std::path::Path;
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let (guest, doppel) = (Some(Path::new(r"C:\agent\tools\doppel-guest.exe")), Some(Path::new(r"C:\x\doppel.exe")));
        // The Sandbox's copy, with no arguments, and with some.
        assert_eq!(super::guest_args(guest, &args(&[r"C:\agent\tools\doppel-guest.exe"])), Some(&[][..]));
        assert_eq!(super::guest_args(Some(Path::new(r"C:\t\DOPPEL-GUEST.EXE")), &args(&["x", r"C:\m", "--hidden"])), Some(&args(&[r"C:\m", "--hidden"])[..]));
        // `doppel guest`, as the hidden desktop starts it.
        assert_eq!(super::guest_args(doppel, &args(&["doppel", "guest", r"C:\m", "--hidden"])), Some(&args(&[r"C:\m", "--hidden"])[..]));
        assert_eq!(super::guest_args(doppel, &args(&["doppel", "guest"])), Some(&[][..]));
        // Anything else is not the guest.
        for other in [&["doppel"][..], &["doppel", "mcp"], &["doppel", "watch", "guest"]] {
            assert_eq!(super::guest_args(doppel, &args(other)), None, "{other:?}");
        }
        assert_eq!(super::guest_args(None, &args(&["doppel", "mcp"])), None);
    }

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
