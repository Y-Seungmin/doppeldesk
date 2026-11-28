# doppeldesk

A second Windows desktop for AI agents. The agent sees and drives its own desktop over MCP while yours stays untouched: no stolen mouse, no windows popping up.

Status: **early**. All ten v1 tools work end to end on both backends (`scripts/mcp_sandbox.py`, `scripts/mcp_tools.py [hidden]`). Tested on one Windows 11 Pro PC only.

## Backends

| Windows edition | Backend | What it is |
|---|---|---|
| Pro / Enterprise / Education | Windows Sandbox | Throwaway VM. A helper (`doppel-guest`) runs inside it and talks to the host through a mapped folder. |
| Home (or `backend: "hidden"`) | Hidden desktop | A second desktop object (`CreateDesktop`) in your session, ready in about 0.1 s. Screenshots are composed from `PrintWindow`; input is window messages, never the real mouse or keyboard. Clicks work for web/Electron and standard Win32 controls, not for apps that read the real cursor (Tk, games); a see-through part of a layered overlay window still takes clicks there. Primary monitor only. Not a security boundary: programs run as you. A program already open on your desktop (a browser with the same profile) may open its window there. Everything started on it is in a job object and dies with the session. |

## Watching the agent

```
doppel watch
```

opens a window that shows the agent's desktop like a remote desktop: the picture in full colour (up to about 10
frames a second), a pointer that glides to wherever the agent clicks, with a ring on each click, and a line at the
bottom saying what it just did ("clicked "Save"", "typed ..."). The pointer and the agent's name tag take the
agent's colour, picked from the name its MCP client reports (Claude Code orange, Codex purple, others by name);
corner brackets close in on what it is about to click. **Ctrl+]** takes control: your clicks, drags, the wheel and
your keys in the window go to the agent desktop (a frame round the picture shows it), until Ctrl+] again. A window
you drag by its title bar or border follows your pointer; a drag inside a window is made when you let go. Use it for
what the agent leaves to you, such as a sign-in or a "are you a robot" check.

The agent and you take turns. While you are in control the agent is stopped: every tool of its is refused and it
cannot look at the desktop either, so a password you type stays yours. Ctrl+] again hands the desktop back, and the
agent is told how long you had it and which windows changed. The agent can ask for you first (its `hand_off` tool):
the bottom line of the window then turns the agent's colour and shows what it needs, the tray shows a notice, and
the agent waits until you hand back, with Ctrl+] after taking control or with the "다 했음" (done) button if there
was nothing to do. If the window is closed while you are in control, the agent gets its turn back after 5 seconds
(a request of its stays open). One viewer has control at a time: a second window or terminal that tries is told so
and stays watching. What you type while in control is not kept: not in the files the viewers read, not in the
status line. The agent cannot stop the session (`session_stop`) while you are in control or while it waits
for you; closing the agent's own program still ends its desktop.

To watch inside a terminal instead (with the same Ctrl+] control):

```
doppel view
```

Run it in Windows Terminal 1.22 or newer (or any Sixel terminal) while an agent has a session open: the agent's
desktop appears in the terminal and follows along, a new picture only when something changed (at most four a
second). `q` quits. It starts watching only. **Ctrl+]** takes control: your clicks (left, right, middle), drags,
the wheel and your keys go to the agent desktop (a click or drag is sent when you let go of the button), until Ctrl+] again; the status line says which mode is on, and shows what the agent asks you for. The agent
is stopped while you are in control, as with `doppel watch`. Colours are reduced to 216, so
it is for following along, not for reading fine print; the agent's own screenshots are full-quality JPEG.

To keep an eye on the agents without a window open:

```
doppel tray
```

puts an icon in the notification area. Its colour says what is going on: the colour of the agent that acted last
while it works, lighter once it has gone quiet, and a grey outline when no agent has a session. A click opens the
`doppel watch` window (or brings it forward); the menu lists the sessions with their agent, backend and when each
last acted (or that it waits for you, or that you are in control), and has switches for a notice when a new session starts and for starting the tray when Windows starts
(a `doppeldesk` entry under the user's Run key). Sessions belong to the agents' MCP servers, so the tray only
watches; it never stops one. When an agent asks for you, the icon takes its colour and a notice says what it needs,
also with the new-session notice switched off. Windows 11 puts a new icon behind the "Show hidden icons" arrow at first: drag it onto
the taskbar, or turn it on under Settings > Personalization > Taskbar > Other system tray icons.

## Launching apps on the hidden desktop

The hidden desktop shares your session, so a program that is already running on your desktop takes over new
windows: start Edge while your own Edge is open and the window appears on your screen, not the agent's. Give
browsers and Electron apps their own empty profile folder, which makes them a separate instance:

| App | `launch` args |
|---|---|
| Edge | `--inprivate --user-data-dir=C:\Temp\dd-edge --no-first-run <url>` (without `--inprivate` a fresh Edge profile signs itself in with your Windows Microsoft account and syncs your data into it) |
| Chrome | `--user-data-dir=C:\Temp\dd-chrome --no-first-run <url>` |
| VS Code, Cursor | `--user-data-dir=C:\Temp\dd-code --extensions-dir=C:\Temp\dd-code-ext <file>` |
| Other Electron apps (Slack, Discord, Obsidian...) | `--user-data-dir=<folder>` (signed out: the new profile has none of your logins) |

Explorer and Office cannot be separated this way; use the Sandbox backend for them.

To make the hidden desktop the default where Windows Sandbox is available too (so the agent can use your installed
programs and files), set `DOPPEL_BACKEND=hidden` in the MCP server's environment (Claude Code:
`claude mcp add -s user doppeldesk -e DOPPEL_BACKEND=hidden -- doppel mcp`). `sandbox` and `auto` (the default) also work;
an explicit `backend` in `session_start` wins. The hidden desktop is not a security boundary: what the agent does there
happens to your real files.

The hidden desktop also shares your clipboard (it is in your window station): when the agent copies, what you had
copied is replaced, and when it pastes, your clipboard goes into its app. For the same reason `clipboard_get`,
`clipboard_set` and the copy, cut and paste keys (`ctrl+c/x/v`, `ctrl+insert`, `shift+insert`, `shift+delete`, sent
with `key`) refuse to work on the hidden desktop unless you set `DOPPEL_SHARED_CLIPBOARD=1` in the MCP server's
environment (for Claude Code: `claude mcp add doppeldesk -e DOPPEL_SHARED_CLIPBOARD=1 -- doppel mcp`). Windows
Sandbox has its own clipboard (doppeldesk turns clipboard sharing off), so there they always work. An app's own copy
and paste (its menus or buttons) cannot be stopped this way; use the Sandbox when that matters. Input you send
yourself from `doppel view` is not filtered: it is your clipboard. A fresh profile may go online
on first start (VS Code installs its chat extension). None of this applies to Windows Sandbox, which is a separate
machine. `scripts/mcp_apps.py` runs Edge and VS Code this way and checks nothing reaches your desktop.

## v1 tools

`session_start`, `session_stop`, `screenshot`, `click` (at a point, or by `ref` from `ui_tree`), `set_value`, `type_text`, `key`, `scroll`, `drag`, `launch`, `list_windows`, `window`, `ui_tree`, `wait_for`, `batch`, `clipboard_get`, `clipboard_set`, `hand_off`

## Layout

```
crates/doppel         MCP server (stdio) + CLI       -> doppel.exe
crates/doppel-guest   helper inside Windows Sandbox  -> doppel-guest.exe
crates/doppel-proto   mailbox protocol shared by both
scripts/smoke.py      end-to-end check of the built binaries (no sandbox needed)
scripts/mcp_*.py      end-to-end checks through MCP (mcp_tools.py [hidden], mcp_apps.py; Pillow needed)
scripts/view_frames.py   the viewer's frames, without a terminal
scripts/view_control.py  control from doppel view, run inside a pseudo console (ConPTY)
scripts/watch_control.py control from the doppel watch window
scripts/handoff.py       the agent and the person taking turns (hand_off, hold, hand-back), with a stand-in viewer
scripts/tray.py          the tray icon: its menu, a click opening the viewer, quitting
scripts/viewers_both.py  several viewers of both kinds on one session
scripts/mcp_dialog.py    a Save As dialog driven through MCP
scripts/soak.py          N mixed actions, watching for leaks
```

## Build

Needs Rust (stable, MSVC target) and Visual Studio Build Tools.

```
cargo build --release
cargo test
python scripts/smoke.py release
```

Use with an MCP client: command `doppel.exe`, argument `mcp`. For Claude Code, with the agent skill that teaches
the look-act-check loop and each backend's limits:

```
claude mcp add doppeldesk -- C:\path\to\doppel.exe mcp
doppel skill install
```

`doppel skill install --dir <folder>` puts the skill into another agent's skills folder; `doppel skill` prints it.

For Codex:

```
codex mcp add doppeldesk -- "C:\path\to\doppel.exe" mcp
```

Codex asks before an MCP tool call that is not marked read-only, and `codex exec` (nobody to ask) refuses those: "MCP tool call requires
approval, but approval policy is never". To let it use doppeldesk without asking, for one run add
`-c mcp_servers.doppeldesk.default_tools_approval_mode="approve"`, or set `default_tools_approval_mode = "approve"`
under `[mcp_servers.doppeldesk]` in `~/.codex/config.toml`. Run on 28 November 2026 with codex-cli 0.172.0 on the
hidden desktop: `codex exec` started a session, opened Character Map, took a screenshot, read the controls, clicked a
character and the Select button, read the field back and stopped the session; 9 tool calls, none failed, 36 s.

For Cursor (the editor and its CLI, `agent`, read the same file) and for GitHub Copilot CLI, the server is written
as JSON: in `.cursor/mcp.json` of a project or `~/.cursor/mcp.json` for Cursor, in `~/.copilot/mcp-config.json` for
Copilot:

```json
{ "mcpServers": { "doppeldesk": { "command": "C:/path/to/doppel.exe", "args": ["mcp"] } } }
```

Copilot's reference also asks for the tools a server may offer: add `"type": "local", "tools": ["*"]` to the entry
there.

Both ask before a server or a tool is used, and a run with nobody to ask has to be told beforehand:

- Cursor CLI: approve the server once with `agent mcp enable doppeldesk` (until then it is "not loaded (needs
  approval)"), and allow its tools in `.cursor/cli.json` of the project or `~/.cursor/cli-config.json`:
  `{ "permissions": { "allow": ["Mcp(doppeldesk:*)"], "deny": [] } }` (without it the first call ends with "Tool
  rejected: User rejected MCP: doppeldesk-session_start"). Then `agent -p "..." --trust` runs; `--trust` is for a
  folder Cursor has not been told to trust, and trusts all of it for that run, its project hooks included: use it
  on a folder whose `.cursor` files you know. `--approve-mcps --force` does it without either file, but reaches
  further: every MCP server of the workspace is approved, and shell commands and file writes are not asked about.
- Copilot CLI: `copilot -p "..." --allow-tool doppeldesk` allows every tool of the server.

The same task as for Codex, run on 28 November 2026 on the hidden desktop: Cursor CLI 2026.11.22 (model "Auto"),
9 tool calls, none failed, 43 s with the two flags and 50 s with the server enabled and its tools allowed; GitHub
Copilot CLI 1.0.117 (the server given with `--additional-mcp-config`), 11 tool calls, none failed, 51 s. One short
task each: it says the tools are reached and their pictures read, not how well each agent does longer work.
The same file is `skills/doppeldesk/SKILL.md` here and in the release zip.

Release zip (both programs, README, LICENSE, THIRD-PARTY-NOTICES.txt, plus a .sha256 file) in `dist/`:

```
python scripts/package.py
```

GitHub Actions (`.github/workflows/build.yml`) runs clippy, the unit tests and the same packaging on every push and
pull request and keeps the zip as an artifact. Pushing a tag `v<version>` that matches `Cargo.toml` publishes a GitHub
release with the zip and its `.sha256`.

## License

MIT, see [LICENSE](LICENSE).
