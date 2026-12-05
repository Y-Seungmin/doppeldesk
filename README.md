<div align="center">

English · [한국어](https://github.com/Y-Seungmin/doppeldesk/blob/main/README.ko.md)

<img src="crates/doppel/assets/readme-icon.png" width="96" height="96" alt="">

# doppeldesk

**A second Windows desktop for AI agents.**

<img src="https://img.shields.io/badge/license-MIT-20c9a7" alt="license: MIT"> <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-20c9a7" alt="Windows 10 and 11"> <img src="https://img.shields.io/badge/MCP-Claude%20Code%20%C2%B7%20Codex-20c9a7" alt="MCP">

<img src=".github/readme/hero.webp" width="100%" alt="An agent fills a sign-up form on its hidden desktop and stops at the password box to ask the person">

</div>

<table>
<tr>
<td width="33%" valign="top">
<img src=".github/readme/card2-own.jpg" width="100%" alt="">
<h3>Its own desktop</h3>
Agents open and drive real Windows apps on a hidden desktop. Nothing moves on yours: no stolen cursor. Browsers and Electron apps run with a profile of their own.
</td>
<td width="33%" valign="top">
<img src=".github/readme/card2-control.jpg" width="100%" alt="">
<h3>You take over anytime</h3>
Watch it live and press <kbd>Ctrl</kbd>+<kbd>]</kbd> to drive it yourself. The agent waits and cannot see the screen until you hand it back.
</td>
<td width="33%" valign="top">
<img src=".github/readme/card2-asks.jpg" width="100%" alt="">
<h3>Asks before secrets</h3>
At a password box the agent (told by doppeldesk's skill) stops and hands that step to you. A password box's value is never read back to it.
</td>
</tr>
</table>

<p align="center">
<sub><b>TESTED WITH</b></sub><br>
<a href="https://docs.anthropic.com/en/docs/claude-code"><kbd><img src="https://www.google.com/s2/favicons?domain=claude.ai&sz=64" width="16" valign="middle" alt=""> Claude Code</kbd></a>&nbsp;
<a href="https://github.com/openai/codex"><kbd><img src="https://www.google.com/s2/favicons?domain=openai.com&sz=64" width="16" valign="middle" alt=""> Codex</kbd></a>
</p>

<p align="center">
<sub><b>CONNECTS WITH</b></sub><br>
<a href="https://antigravity.google"><kbd><img src="https://www.google.com/s2/favicons?domain=antigravity.google&sz=64" width="16" valign="middle" alt=""> Antigravity</kbd></a>&nbsp;
<a href="https://cursor.com"><kbd><img src="https://www.google.com/s2/favicons?domain=cursor.com&sz=64" width="16" valign="middle" alt=""> Cursor</kbd></a>&nbsp;
<a href="https://opencode.ai"><kbd><img src="https://www.google.com/s2/favicons?domain=opencode.ai&sz=64" width="16" valign="middle" alt=""> OpenCode</kbd></a>&nbsp;
<a href="https://hermes-agent.nousresearch.com"><kbd><img src="https://www.google.com/s2/favicons?domain=nousresearch.com&sz=64" width="16" valign="middle" alt=""> Hermes Agent</kbd></a>&nbsp;
<kbd>+ any MCP client</kbd>
<br><sub><a href="#install">How to register doppeldesk with your agent →</a></sub>
</p>

<div align="center">

<picture>
  <source media="(prefers-color-scheme: light)" srcset=".github/readme/banner-mid-light.png">
  <img src=".github/readme/banner-mid-dark.png" width="100%" alt="Your agent gets its own desktop. You keep yours.">
</picture>

</div>

## Install

```powershell
irm https://raw.githubusercontent.com/Y-Seungmin/doppeldesk/main/install.ps1 | iex
```

One exe, no administrator rights, no telemetry. Works with Claude Code, Codex and other MCP clients. Then tell your agent:

> Use doppeldesk to open Edge and find tomorrow's weather

<details>
<summary><b>What the install does</b> — its switches (<code>-Claude</code>, <code>-Codex</code>, <code>-Skill</code>, <code>-Uninstall</code>...), running doppel.exe without installing, the folder it uses</summary>

The line above is run in PowerShell, as yourself (no administrator rights). It downloads the latest release's `doppel.exe` and its `.sha256` from GitHub, stops if the two do not agree, copies
it to `%LOCALAPPDATA%\Programs\doppeldesk` and adds that folder to your PATH. To also register it with Claude Code or
Codex and install the agent skill, run it with switches:

```
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/Y-Seungmin/doppeldesk/main/install.ps1))) -Claude -Codex -Skill
```

`-Version <version>` picks a release (one up to 0.2.1 is a zip: download it from its release page and unpack it),
`-Exe <file>` installs a `doppel.exe` already downloaded (its `.sha256` beside it), and
`-Uninstall` removes the folder and the PATH entry (an agent registration is removed with `claude mcp remove -s user
doppeldesk`, and `-s local` in a project's folder where it was registered for that project, or `codex mcp remove
doppeldesk`). `-Skill` puts the skill where Claude Code reads it
(`~/.claude/skills`); for another agent run `doppel skill install --dir <its skills folder>`. Installing over a doppel
that is running works: the running file is renamed aside and deleted by the first install after the program running from it has ended; agents use the new one
once restarted. doppeldesk's tray and window viewers that run from the folder are closed first, as by their own Quit
or close button (the tray is started again after an install); one that does not close within 5 seconds stops the run
before the folder is touched. `-Uninstall` closes nothing and removes nothing while an agent's MCP server runs from the
folder: close the agents that use doppeldesk first. Over 0.2.1, whose helper was a file of its own beside it (`doppel-guest.exe`, moved aside and then
removed, with its other files), an agent still running 0.2.1 starts no new session until it is restarted.

Or run the release's `doppel.exe` from wherever you keep it, with no install: double-click it for the tray and the
viewer. In PowerShell in its folder (not on PATH: with `.\`), `.\doppel.exe register` prints the commands that
register it with Claude Code where it is; run them. For Codex: `codex mcp add doppeldesk -- "<the full path of
doppel.exe>" mcp`. Keep doppel.exe in a folder whose path has no `&`, `%` or `^`: an agent's command installed with
npm (claude or codex) is a .cmd, which reads the path it is given again. In PowerShell, a `$` or a backtick in a path
in double quotes is read as a variable or an escape: put such a path in single quotes (as `register` prints it). An agent names the exe by its path: after
moving it, register it again. `.\doppel.exe
licenses` prints the licences of what is built into it (the release has THIRD-PARTY-NOTICES.txt beside it too).

The folder is used only when it is new, empty, or an install of doppeldesk holding nothing else: a folder with other
files in it, or a link (junction, symbolic link) in it, is not touched. The install leaves an empty file `.doppeldesk`
in the folder, its mark that the folder is doppeldesk's (the release does not have it); `-Uninstall` removes it
last, so an uninstall that stops part way, a doppel still running, is finished by running it again. A folder where
an earlier release's zip was unpacked by hand has no mark: put an empty `.doppeldesk` in it (`New-Item
<folder>\.doppeldesk`), or empty it, before running the script for it. A folder you keep a downloaded `doppel.exe` in
(with its `.sha256`) is not one to install into: install to another folder (the default one), or run that
`doppel.exe` from where it is, as above. These rules guard against mistakes such as a wrong
`-Dir`. It does not guard against another program running as you that changes the folder while the script runs.

For other MCP clients see [Other clients](#other-clients) (under **Tools**, **Build**, **Other clients** below).

</details>

<details>
<summary><b>Backends</b> — hidden desktop (any edition) or Windows Sandbox (Pro)</summary>

| Windows edition | Backend | What it is |
|---|---|---|
| Pro / Enterprise / Education | Windows Sandbox | Throwaway VM. A helper (the guest, built into `doppel.exe`) runs inside it and talks to the host through a mapped folder. |
| Home (or `backend: "hidden"`) | Hidden desktop | A second desktop object (`CreateDesktop`) in your session, ready in about 0.1 s. Screenshots are composed from `PrintWindow`; input is window messages, never the real mouse or keyboard. Clicks work for web/Electron, standard Win32 controls and Godot 4. Apps that take the mouse button's state from the real mouse miss what they use it for: Tk misses clicks and drags, Godot 4 part of a drag (a slider follows a left drag, but a text selection does not grow and a middle or right drag does nothing), and a game may not follow the pointer. Keys and the wheel reach Tk and Godot; some programs read the keyboard themselves and ignore keys too (Blender). A see-through part of a layered overlay window still takes clicks there. Primary monitor only. Not a security boundary: programs run as you. A program already open on your desktop (a browser with the same profile) may open its window there. Everything started on it is in a job object and dies with the session. |

Status: **early**. On the hidden desktop the 18 v1 tools are run end to end (`scripts/mcp_tools.py hidden`, `scripts/mcp_batch.py`, `scripts/handoff.py`), the two clipboard tools only as far as their refusal there (they would share your clipboard, see below); on Windows Sandbox the first ten were (`scripts/mcp_sandbox.py`, `scripts/mcp_tools.py`), and the rest have not all been run there. Tested on Windows 11 Pro. On Windows 10 Education 22H2 (19045), on the hidden desktop with Windows Sandbox off (the backend Windows Home gets), these were checked: Edge, screenshots, the UI tree, `doppel watch`, the tray's menu and Quit, Ctrl+], Microsoft's Korean IME with Hanja, handing back, 100 % and 125 % display scaling, and SmartScreen's warning. On Windows 11 Home 25H2 (26200) with an ARM64 processor, the x64 doppel.exe running under Windows's x64 emulation, on the hidden desktop (Home has no Windows Sandbox), these were checked: starting and stopping a session (nothing left behind), Edge, waiting for its window, screenshots, the window list, the UI tree, taking control with Ctrl+], Microsoft's Korean IME, handing back, and 125 % display scaling. It does not run in S mode.

### Launching apps on the hidden desktop

The hidden desktop shares your session, so a program that is already running on your desktop takes over new
windows: start Edge while your own Edge is open and the window appears on your screen, not the agent's. So `launch`
gives browsers and Electron apps a profile folder of the session's own, which makes them a separate instance. It is
new and empty (signed out: none of your logins) and is removed when the session ends; what `launch` adds in front of
the agent's args:

| App | Added unless the agent gives its own |
|---|---|
| Edge | `--user-data-dir=<folder> --inprivate` (without `--inprivate` a fresh Edge profile signs itself in with your Windows Microsoft account and syncs your data into it) |
| Chrome, Brave, Vivaldi, Opera, Chromium | `--user-data-dir=<folder>` |
| VS Code (and Insiders) | `--user-data-dir=<folder> --extensions-dir=<folder>` |
| Firefox | `-profile <folder>` |
| Cursor, Windsurf, Slack, Discord, Obsidian, Notion, Figma | `--user-data-dir=<folder>` |

The folders are under `%LOCALAPPDATA%\doppeldesk\hidden\<server's process id>\profiles`. An agent may give a folder of
its own (`--user-data-dir=<folder>`, for Firefox `-profile <folder>`; once and written exactly so) to keep a profile
beyond the session; another spelling of the switch is refused, as programs differ in which spelling they take.

Explorer and Office cannot be separated this way, nor can an Edge whose profile folder your organization sets by
policy (UserDataDir) or a portable VS Code (a `data` folder beside `Code.exe`): those use that folder whatever is
given. Use the Sandbox backend for them.

To make the hidden desktop the default where Windows Sandbox is available too (so the agent can use your installed
programs and files), set `DOPPEL_BACKEND=hidden` in the MCP server's environment (Claude Code:
`claude mcp add -s user doppeldesk -e DOPPEL_BACKEND=hidden -- "C:\path\to\doppel.exe" mcp`, with the full path of the
doppel.exe you use; registered already, as `install.ps1 -Claude` does, run `claude mcp remove -s user doppeldesk`
first; one registered for a single project, by `claude mcp add` without `-s user`, comes first in that project, so
remove it there too, with `-s local` in its folder). `sandbox` and `auto` (the default) also work;
an explicit `backend` in `session_start` wins. The hidden desktop is not a security boundary: what the agent does there
happens to your real files.

The hidden desktop also shares your clipboard (it is in your window station): when the agent copies, what you had
copied is replaced, and when it pastes, your clipboard goes into its app. For the same reason `clipboard_get`,
`clipboard_set` and the copy, cut and paste keys (`ctrl+c/x/v`, `ctrl+insert`, `shift+insert`, `shift+delete`, sent
with `key`) refuse to work on the hidden desktop unless you set `DOPPEL_SHARED_CLIPBOARD=1` in the MCP server's
environment (for Claude Code: `claude mcp add -s user doppeldesk -e DOPPEL_SHARED_CLIPBOARD=1 -- "C:\path\to\doppel.exe" mcp`, after
`claude mcp remove -s user doppeldesk` when it is registered already, and `-s local` as above; to set both, give each `-e`). Windows
Sandbox has its own clipboard (doppeldesk turns clipboard sharing off), so there they always work. An app's own copy
and paste (its menus or buttons) cannot be stopped this way; use the Sandbox when that matters. Input you send
yourself from `doppel view` is not filtered: it is your clipboard. A fresh profile may go online
on first start (VS Code installs its chat extension). None of this applies to Windows Sandbox, which is a separate
machine. `scripts/mcp_apps.py` runs Edge and VS Code this way and checks nothing reaches your desktop.

</details>

<details>
<summary><b>What it does and does not do</b> — no telemetry, no code injection, not a security boundary</summary>

- **No telemetry.** doppeldesk has no network code and no HTTP library, and reports nothing (no telemetry, no
  update check). It talks to its MCP client over stdin/stdout, and to its helper on the agent desktop through files
  under `%LOCALAPPDATA%\doppeldesk`. Files you give it are read where they are (a backdrop picture you pick on a network
  share is read from that share). The programs the agent starts use the network as they always do (a browser does);
  a Windows Sandbox session has network unless it is started with `network: false` or a Windows policy turns
  networking off in Windows Sandbox.
- **No code put into other programs.** No DLL injection, no hooks into other processes. On the hidden desktop the
  agent's clicks and keys reach its windows as window messages and screenshots come from `PrintWindow`; in Windows
  Sandbox all of it happens inside the sandbox. Your own mouse and keyboard are never moved or pressed.
- **No administrator rights.** It runs as you. Of its own it writes only `%LOCALAPPDATA%\doppeldesk` (the files
  of its sessions), `HKCU\Software\doppeldesk` (the settings of `doppel watch`) and, when you run
  `doppel skill install`, the skill file in your agent's skills folder. Windows Sandbox has to be turned on once as
  a Windows feature, which needs an administrator; the hidden desktop needs nothing.
- **Not a security boundary.** On the hidden desktop the agent's programs run as you, with your files and your
  network. Windows Sandbox is a separate machine that is thrown away. On the hidden desktop `launch` refuses
  programs that run the commands they are given (cmd, PowerShell, pwsh, PowerShell ISE, conhost, Windows Terminal, WSL, bash, sh,
  wscript, cscript, mshta, and .bat and .cmd files), which would run them as you without your agent's approval of
  shell commands, unless you set `DOPPEL_ALLOW_SHELL=1` in the MCP server's environment (as `DOPPEL_SHARED_CLIPBOARD`
  under Backends); with it set, allowing `launch` is allowing a shell. It goes by the program's name only: it keeps an
  agent from skipping your approval of shell commands by mistake, and does not stop one that works around it. A shell
  under another name (a renamed copy, a link, a short 8.3 name, a name with `::$DATA` after it) and other programs that
  run what they are given (Python, Node, Explorer opening a file) still start, so allowing `launch` lets the agent
  start any program as you; doppeldesk's skill tells the agent not to work around the refusal. At first approve its tools one at a time, or use Windows Sandbox, where shells
  always start. Stopping at a password box to hand it to you is
  what doppeldesk's skill tells the agent to do; no tool enforces it. A password box's value is hidden only when
  its program says it is one (UI Automation's IsPassword, or a Win32 edit box's ES_PASSWORD style; see v1 tools).
- **Not signed.** Windows SmartScreen may warn the first time `doppel.exe` runs ("Windows protected your PC": More
  info, Run anyway). To check what you downloaded, compare its hash with the first field of the release's
  `.sha256` file (it is in lower case; PowerShell's `-eq` does not mind). With the exe's path in `$z`,
  `(Get-FileHash -LiteralPath $z).Hash -eq (Get-Content -LiteralPath "$z.sha256").Split(' ')[0]` says `True` for
  the right file (`install.ps1` checks this itself). Releases from 0.3.0 on (made while this repository is public)
  also carry a GitHub build provenance attestation, which says doppel.exe was built by this repository's workflow:
  `gh attestation verify <doppel.exe> -R Y-Seungmin/doppeldesk`.
- **What does not work on the hidden desktop:** programs that read the real mouse ignore the agent's clicks or
  drags (Tk ignores both, though keys and the wheel reach it: move its focus with Tab; in Godot 4 clicks work and
  drags only partly), programs that read the keyboard themselves ignore its keys too (Blender), and a window drawn
  with OpenGL, or with Vulkan in some apps, comes out black or grey in screenshots (here `PrintWindow` gets a
  GPU-drawn window only when the app presents it through DXGI; on the one Intel GPU tried, Blender's Vulkan does,
  Godot's and Minecraft Java's do not): start such an app with an option that shows (Blender `--gpu-backend vulkan`,
  Godot `--rendering-driver d3d12`; none did for Minecraft Java there); dragging something from one window into
  another (OLE drag and drop);
  Korean text typed into a PowerShell console window (in cmd it arrives). It has been tried on Windows 11 Pro, and
  on Windows 10 Education 22H2 and Windows 11 Home 25H2 (ARM64) for what the Status paragraph under Backends lists.
  It does not run in S mode.

</details>

<details>
<summary><b>Watching the agent</b> — the viewer, the tray, taking control</summary>

```
doppel watch
```

opens a window that shows the agent's desktop like a remote desktop: the picture in full colour (up to about 10
frames a second), a pointer that glides to wherever the agent clicks, with a ring on each click, and a line at the
bottom saying what it just did ("Clicked "Save"", "Typed"). The pointer and the agent's name tag take the
agent's colour, picked from the name its MCP client reports (Claude Code, Codex, Gemini, Antigravity, OpenCode,
Hermes and Cursor have their own, Antigravity Gemini's; another agent one by its name; agents running together
get different ones while colours last, five besides the named agents' own);
corner brackets close in on what it is about to click. The header names the agent and its desktop; the line at the
bottom begins with one word for the state (Working, Idle, In control, Needs you, Disconnected). At the right of the picture is a
log of what the agent did since the window shows its session, the newest first, each with how long ago (a window
narrower than 760 has no room for it). The picture follows the agent like a camera: it goes in on the window the
agent works in (up to 2.4 times, closer on the place it types in), moves only when an action leaves the middle of
the view, and shows the whole desktop again after 4 s without an action; a small map at the bottom right shows
where on the desktop the picture is. The switch in the header chooses between following and the whole desktop;
while you watch, the wheel over the picture zooms round the pointer and a double click goes between the two.
**Ctrl+]** (or the button left of that switch) takes control (the camera then stays where it is): your clicks, drags, the wheel and your keys in the window go to the agent desktop (the
line round the picture takes the agent's colour), until Ctrl+] again. A window
you drag by its title bar or border follows your pointer; a drag inside a window is made when you let go. Use it for
what the agent leaves to you, such as a sign-in or a "are you a robot" check.

The agent and you take turns. While you are in control the agent is stopped: every tool of its is refused and it
cannot look at the desktop either, so a password you type stays yours. Ctrl+] again hands the desktop back, and the
agent is told how long you had it and which windows changed. The agent can ask for you first (its `hand_off` tool):
a bar over the picture then shows what it needs, the tray shows a notice, and
the agent waits until you hand back, with Ctrl+] after taking control or with the "Done" button if there
was nothing to do. If the window is closed while you are in control, the agent gets its turn back after 5 seconds
(a request of its stays open). One viewer has control at a time: a second window or terminal that tries is told so
and stays watching. What you type while in control is not kept: not in the files the viewers read, not in the
status line. Text you compose with an IME (Korean, Japanese, Chinese) shows on the picture where the agent's text box
has its caret, as high as the caret and underlined, and is typed on the agent desktop only when the IME commits it.
A program that does not tell where its caret is (WPF) gets it beside where you last clicked, or on the status line
while nothing was clicked yet. The IME's own candidate list (Hanja) opens under the composition drawn on the picture. The agent cannot stop the session (`session_stop`) while you are in control or while it waits
for you; closing the agent's own program still ends a hidden desktop, while a Windows Sandbox you are in control of
(or were asked to come to) is left open for you to close when you are done. doppeldesk only ever closes the Windows
Sandbox it started itself, never one you opened.

While no session is open, the window says what will appear there and whether Claude Code and Codex have doppeldesk
registered (it looks for a doppeldesk entry in `~/.claude.json` and `~/.codex/config.toml`, and keeps nothing else
of them). When a session's desktop stops answering, its last picture stays, dimmed, until it answers again or
the session is gone.

The hidden desktop has no wallpaper of its own, so the window draws one behind the agent's windows: doppeldesk's
own picture (Pel, its mascot), unless you choose another. The "..." button at the right of the header opens the
settings: whether the camera follows the agent by itself (turned off, the wheel still zooms), and the backdrop:
your Windows wallpaper ("Auto"), Pel, one of the pictures that come with Windows 11, a picture file you
pick, a plain colour, or nothing (the agent desktop as it is). The window's own parts take a soft tint of that backdrop. It is drawn in this window only: the agent's
screenshots never have it. Both choices are kept (HKCU\Software\doppeldesk, `WatchCamera` and `WatchBackdrop`).

What comes and goes in the window does so over a moment: a session's picture opens from a line, its log slides
in, a new row of the log is lit, the pointer glides to where the agent acts. With "Animation effects" turned off in
Windows' settings nothing of that moves.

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
while it works, light teal once it has gone quiet, and a grey outline when no agent has a session. A click opens the
`doppel watch` window (or brings it forward). The menu, dark like the window, lists the sessions first, each with
its agent, what it does, its backend and when it last acted (or that it waits for you, or that you are in control);
choosing one opens the window, which follows the sessions by itself. Under them: switches for a notice when a new session starts and for
starting the tray when Windows starts (a `doppeldesk` entry under the user's Run key), and "Install the Claude Code
skill (optional)" with whether it is installed and whether it is this version's (it installs only when chosen, and
only where no skill is there, into `~/.claude/skills`; one that is there, of another version too, it leaves as it is
and says to run `doppel skill install`). Sessions belong to the agents' MCP servers, so the tray only
watches; it never stops one. Its Quit closes the viewer windows too (one started with `doppel watch` as well, and
a control is handed back as with the window's own button); the agents' sessions go on. When an agent asks for you, the icon takes its colour and a notice says what it needs,
also with the new-session notice switched off. Windows 11 puts a new icon behind the "Show hidden icons" arrow at first: drag it onto
the taskbar, or turn it on under Settings > Personalization > Taskbar > Other system tray icons.

Opening `doppel.exe` from Explorer (a double click, no arguments) starts the tray and the window; a console window
shows for a moment. Typed in a terminal with no arguments it prints its usage, as before.

The window and the tray speak English or Korean: Korean when Windows shows its own words in Korean, English in any
other language, unless another is chosen under Language in the tray's menu (kept in HKCU\Software\doppeldesk, `Language`). A window already open
keeps its language until it is opened again.

</details>

<details>
<summary><b>Tools</b>, <b>Build</b>, <b>Other clients</b></summary>

### v1 tools

`session_start`, `session_stop`, `screenshot`, `click` (at a point, or by `ref` from `ui_tree`), `set_value`, `type_text`, `key`, `scroll`, `drag`, `launch`, `list_windows`, `window`, `ui_tree`, `wait_for`, `batch`, `clipboard_get`, `clipboard_set`, `hand_off`

A password box's value is never told: `ui_tree` shows such a box as `password` with no `value=` (not whether it is
empty, not how long it is), and no reply says what it reads after `type_text` or `set_value`. A `screenshot` shows
what the screen shows (the dots). A box whose program does not say it is a password box (UI Automation's
IsPassword, or a Win32 edit box's ES_PASSWORD style) is not known as one: what it gives, such as one dot per
character, shows as its value. What the agent types (`type_text`) or puts in a box (`set_value`), of any box, is not
in the files `doppel watch` reads: its status line says only that something was typed, or which box was set. What
is hidden is a password box's value itself and what is typed. An app that puts the value into anything else it tells
about itself (a control's name, automation id or help text, its window's title) is not covered: those are told as
they are (in replies, in `doppel watch`'s log and in the list of minimized windows).

### Layout

```
crates/doppel         MCP server (stdio) + CLI       -> doppel.exe
crates/doppel-guest   helper on the agent desktop    -> built into doppel.exe (`doppel guest`)
crates/doppel-proto   mailbox protocol shared by both
scripts/smoke.py      end-to-end check of the built binaries (no sandbox needed)
scripts/mcp_*.py      end-to-end checks through MCP (mcp_tools.py [hidden], mcp_apps.py; Pillow needed)
scripts/view_frames.py   the viewer's frames, without a terminal
scripts/view_control.py  control from doppel view, run inside a pseudo console (ConPTY)
scripts/watch_control.py control from the doppel watch window
scripts/handoff.py       the agent and the person taking turns (hand_off, hold, hand-back), with a stand-in viewer
scripts/caret.py         the caret told to a window viewer while a person has control (WinForms, Edge)
scripts/tray.py          the tray icon: its menu, a click opening the viewer, quitting
scripts/viewers_both.py  several viewers of both kinds on one session
scripts/mcp_dialog.py    a Save As dialog driven through MCP
scripts/soak.py          N mixed actions, watching for leaks
scripts/install_test.ps1 install.ps1: its PATH editing, and an install from a release's doppel.exe (nothing of yours touched)
```

### Build

Needs Rust (stable, MSVC target) and Visual Studio Build Tools.

```
cargo build --release
cargo test
python scripts/smoke.py release
```

Use with an MCP client: command `doppel.exe`, argument `mcp`. For Claude Code, with the agent skill that teaches
the look-act-check loop and each backend's limits:

```
claude mcp add -s user doppeldesk -- "C:\path\to\doppel.exe" mcp
doppel skill install
```

(`doppel.exe register` prints the first for the exe it is run from.)

`doppel skill install` puts this version's skill in place of one that is there (an earlier version, or one you changed),
keeping that one beside it as `SKILL.md.bak` (`SKILL.md.bak-<date>-<time>` when that name is taken). `doppel skill install --dir
<folder>` puts the skill into another agent's skills folder; `doppel skill` prints it.
The same file is `skills/doppeldesk/SKILL.md` here, built into doppel.exe.

### Other clients

Any MCP client that starts a local (stdio) server can use it. Where each of these keeps its servers, and its own page
on them:

| Client | The server is written | Their page |
|---|---|---|
| Codex | `codex mcp add doppeldesk -- "C:\path\to\doppel.exe" mcp` | [MCP](https://developers.openai.com/codex/mcp) |
| Cursor (editor and CLI) | `.cursor/mcp.json` of a project or `~/.cursor/mcp.json`, form A | [MCP](https://cursor.com/docs/cli/mcp), [permissions](https://cursor.com/docs/cli/reference/permissions), [parameters](https://cursor.com/docs/cli/reference/parameters) |
| GitHub Copilot CLI | `~/.copilot/mcp-config.json`, form A with `"type": "local", "tools": ["*"]` added | [MCP servers](https://docs.github.com/en/copilot/how-tos/copilot-cli/customize-copilot/add-mcp-servers) |
| Antigravity CLI | `agy mcp add doppeldesk "C:\path\to\doppel.exe" mcp` | [MCP](https://antigravity.google/docs/mcp) |
| Pi (0.99 or later) | `.pi/mcp.json` of a project Pi was told to trust, or `~/.pi/agent/mcp.json`, form A | [mcp.md](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/mcp.md) |
| OpenCode | `opencode.jsonc`, form B | [MCP servers](https://opencode.ai/docs/mcp-servers/) |
| Hermes Agent | `config.yaml` (on Windows in `%LOCALAPPDATA%\hermes`), form C | [MCP](https://hermes-agent.nousresearch.com/docs/user-guide/features/mcp) |
| Kiro CLI | `.kiro/settings/mcp.json` of a workspace, form A | [MCP](https://kiro.dev/docs/mcp/), [headless mode](https://kiro.dev/docs/cli/headless/) |

Form A (JSON):

```json
{ "mcpServers": { "doppeldesk": { "command": "C:/path/to/doppel.exe", "args": ["mcp"] } } }
```

Form B (OpenCode):

```json
{ "mcp": { "doppeldesk": { "type": "local", "command": ["C:/path/to/doppel.exe", "mcp"], "enabled": true } } }
```

Form C (Hermes, YAML):

```yaml
mcp_servers:
  doppeldesk:
    command: C:\path\to\doppel.exe
    args: [mcp]
```

Most of these ask before a tool of an MCP server is used, and when run with nobody to ask (`codex exec`, `agent -p`,
`copilot -p`, `agy -p`, `kiro-cli chat --no-interactive`) refuse what was not allowed beforehand. What to allow, and
what each way of allowing opens besides doppeldesk, is on their pages above.

What was run, on 28 November 2026 on the hidden desktop: one task each, in an empty folder made for it. Start a
session, open Character Map, list the windows, take a screenshot and say what is on it, read the controls, click a
character and the Select button, read the field back, stop the session.

| Client | Version | Model | Tool calls | Failed | Time | Run with (the task's text, which each takes as well, left out) |
|---|---|---|---|---|---|---|
| Codex | 0.172.0 | its default | 9 | 0 | 36 s | `codex exec -c mcp_servers.doppeldesk.default_tools_approval_mode="approve"` |
| Cursor CLI | 2026.11.22 | "Auto" | 9 | 0 | 50 s | the server approved with `agent mcp enable doppeldesk` (once), its tools allowed with `Mcp(doppeldesk:*)` in the folder's `.cursor/cli.json`, then `agent -p --trust` |
| GitHub Copilot CLI | 1.0.117 | its default | 11 | 0 | 51 s | `copilot -p --allow-tool doppeldesk --additional-mcp-config` and `@` with the path of a file of form A, the two as one argument in quotes: `'@path'` in PowerShell, `"@path"` in cmd |
| Antigravity CLI | 1.5.18 | its default | 9 | 0 | 124 s | `agy -p --settings file`, the file allowing `mcp(doppeldesk/*)` |
| Pi | 1.5.2 | claude-opus-4-8 | 11 | 1 | 65 s | `pi -p --approve` |
| OpenCode | 2.3.0 | claude-opus-4-8 | 11 | 2 | 50 s | `opencode run --standalone -m anthropic/claude-opus-4-8` |
| Hermes Agent | 0.23.5 | claude-opus-5-5 | 12 | 2 | 121 s | `hermes chat -Q -q` |
| Kiro CLI | 3.7.0 | its default | 9 | 0 | 56 s | `kiro-cli chat --no-interactive --trust-tools=` the 18 tools as `@doppeldesk/<tool>` |

The five failed calls were the agents' own and each was put right at the next call: four asked for the window by
its English name, "Character Map", on a Korean Windows where it is "문자표" (the answer says no window has
that title, and that of `wait_for` the titles of the windows it saw last), and one gave `launch` a `path` where it takes `command`. The field was read back right in every run. The
screenshot needs a model that takes pictures: OpenCode with the free model it started with ran the task by the
controls alone and said "Cannot read image (this model does not support image input)". In that folder
`opencode mcp list` said "No MCP servers configured" while the run used the server from its `opencode.jsonc`. One short task each: it says
the tools are reached and their pictures read, not how well each agent does longer work.

The release (doppel.exe with a .sha256 file, and THIRD-PARTY-NOTICES.txt) in `dist/`:

```
python scripts/package.py
```

GitHub Actions (`.github/workflows/build.yml`) runs clippy, the unit tests and the same packaging on every push and
pull request and keeps them as an artifact. Pushing a tag `v<version>` that matches `Cargo.toml` publishes a GitHub
release with doppel.exe, its `.sha256` and THIRD-PARTY-NOTICES.txt.

</details>

## License

MIT, see [LICENSE](LICENSE).
