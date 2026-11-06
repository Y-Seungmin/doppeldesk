//! doppel: MCP server (stdio) that gives an agent its own Windows desktop.
//! Backends: Windows Sandbox on Pro/Enterprise/Education, a hidden desktop (CreateDesktop) on Home.
//!
//! Usage: doppel mcp | doppel view | doppel --version

mod hidden;
mod mailbox;
mod sandbox;
mod tools;
mod view;
mod view_input;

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
        Some("view") => {
            if let Err(e) = view::run() {
                eprintln!("doppel view: {e}");
                std::process::exit(1);
            }
        }
        Some("--version") | Some("-V") => println!("doppel {}", env!("CARGO_PKG_VERSION")),
        _ => {
            eprintln!("usage: doppel mcp      run the MCP server on stdio\n       doppel view     watch the agent desktop in this terminal (Sixel)\n       doppel --version");
            std::process::exit(2);
        }
    }
    Ok(())
}
