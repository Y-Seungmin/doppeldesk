# doppeldesk

A second Windows desktop for AI agents. The agent sees and drives its own desktop over MCP while yours stays untouched: no stolen mouse, no windows popping up.

Status: **early**. All ten v1 tools work end to end on both backends (`scripts/mcp_sandbox.py`, `scripts/mcp_tools.py [hidden]`). Tested on one Windows 11 Pro PC only.

## Backends

| Windows edition | Backend | What it is |
|---|---|---|
| Pro / Enterprise / Education | Windows Sandbox | Throwaway VM. A helper (`doppel-guest`) runs inside it and talks to the host through a mapped folder. |
| Home (or `backend: "hidden"`) | Hidden desktop | A second desktop object (`CreateDesktop`) in your session, ready in about 0.1 s. Screenshots are composed from `PrintWindow`; input is window messages, never the real mouse or keyboard. Clicks work for web/Electron and standard Win32 controls, not for apps that read the real cursor (Tk, games). Not a security boundary: programs run as you. A program already open on your desktop (a browser with the same profile) may open its window there. Everything started on it is in a job object and dies with the session. |

## v1 tools

`session_start`, `session_stop`, `screenshot`, `click`, `type_text`, `key`, `scroll`, `launch`, `list_windows`, `ui_tree`

## Layout

```
crates/doppel         MCP server (stdio) + CLI       -> doppel.exe
crates/doppel-guest   helper inside Windows Sandbox  -> doppel-guest.exe
crates/doppel-proto   mailbox protocol shared by both
scripts/smoke.py      end-to-end check of the built binaries (no sandbox needed)
scripts/mcp_*.py      end-to-end checks through MCP in a real Windows Sandbox (mcp_tools.py needs Pillow)
```

## Build

Needs Rust (stable, MSVC target) and Visual Studio Build Tools.

```
cargo build --release
cargo test
python scripts/smoke.py release
```

Use with an MCP client: command `doppel.exe`, argument `mcp`.
