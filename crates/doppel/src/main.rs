//! doppel: MCP server (stdio) that gives an agent its own Windows desktop.
//! Backends: Windows Sandbox on Pro/Enterprise/Education, a hidden desktop (CreateDesktop) on Home.
//!
//! Usage: doppel mcp | doppel watch | doppel view | doppel tray | doppel skill [install [--dir DIR]] | doppel --version

mod hidden;
mod mailbox;
mod sandbox;
mod skill;
mod tools;
mod tray;
mod view;
mod view_input;
mod watch;
mod watch_input;

use rmcp::{ServiceExt, transport::stdio};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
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
        Some("--version") | Some("-V") => println!("doppel {}", env!("CARGO_PKG_VERSION")),
        _ => {
            eprintln!("usage: doppel mcp      run the MCP server on stdio\n       doppel watch    watch the agent desktop in a window, with its pointer\n       doppel view     watch the agent desktop in this terminal (Sixel)\n       doppel tray     an icon in the notification area: sessions, the viewer, a notice when one starts\n       doppel skill    print the agent skill; `doppel skill install [--dir DIR]` installs it (default ~/.claude/skills)\n       doppel --version");
            std::process::exit(2);
        }
    }
    Ok(())
}
