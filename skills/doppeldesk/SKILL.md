---
name: doppeldesk
description: Operate a separate Windows desktop of your own through the doppeldesk MCP tools (session_start, screenshot, ui_tree, click, type_text, key, launch...), without touching the user's mouse, keyboard or screen. Use it whenever a task needs a real Windows GUI - testing a desktop or web app, filling a form in a browser, using a program that has no API, checking how something looks - or whenever the user wants computer use kept off their own desktop, even if they do not say "doppeldesk".
---

# doppeldesk

doppeldesk gives you a Windows desktop of your own. Everything you click and type happens there; the user keeps
working on theirs undisturbed. It has two backends, picked by `session_start` automatically (or by the user's
`DOPPEL_BACKEND` setting; an explicit `backend` argument wins over both):

| | Windows Sandbox (Pro, Enterprise, Education) | Hidden desktop (Home, or `backend: "hidden"`) |
|---|---|---|
| What it is | A throwaway virtual machine | A second desktop in the user's own session |
| Start | ~10 s | ~0.1 s |
| Input | Real mouse and keyboard inside the VM | Window messages; never the real mouse |
| Isolation | Separate machine, wiped at `session_stop` | None: programs run as the user, with their files |
| Clipboard | Its own | The user's own, so the clipboard tools are off |
| Desktop | Start menu, taskbar, Explorer, Edge | Only the windows you launch; no taskbar, no Start menu |

Tell the user which backend you got (the `session_start` reply says), because it changes what is safe to do.

## The loop: look, act, check

1. **Start once**: `session_start` (Sandbox: `network: false` when the task needs no internet). Calling it again
   just reports the running session.
2. **Find what to act on, by name first.** `ui_tree` lists a window's controls, each line starting with a ref such
   as `@4.12`, then its rectangle in the same pixels `click` takes. Use `ui_tree` with `find: "Save"` to search a
   whole window, which is the quickest way into deep or huge trees (web pages, editors). The tree leaves out what is
   scrolled away (offscreen) and says how many; `offscreen: true` lists them, `find` searches them anyway. Links show
   no URL in the tree (`find` shows it). Guessing a point from a
   screenshot is the fallback, for things UI Automation cannot see (canvases, games, custom drawing).
3. **Act**, by ref when you have one: `click` with `ref: "@4.12"` invokes, toggles, selects or expands the control
   itself (no pointer, so it also works where pointer clicks are ignored), and `set_value` with a `ref` replaces a
   field's whole value without typing. A ref lasts for the last 4 `ui_tree` calls and is refused once the control is
   gone; run `ui_tree` again then. Otherwise `click` at `x`, `y` (`button`, `double`), `type_text` (any language; a
   newline presses Enter; use it when keystrokes matter, such as autocomplete), `key` (one chord such as
   `"ctrl+s"`, `"alt+f4"`, `"enter"`), `scroll` (`dy` in notches, positive is down), `drag`, `launch`. `window`
   restores, minimizes, maximizes, raises, closes or moves a window by title and reads it back; a minimized window
   shows `ui_tree` only its title bar, so restore it first.
4. **Check that it worked** before the next step. `click`, `key` and `type_text` replies end with a graded effect
   (looked for up to 0.3 s): `→ confirmed: CheckBox "Dark mode" is now on (read back)` (the control's own state
   changed), `→ changed: opened "Save As"; focus moved to Edit "Search"` (windows, menus, focus), `→ changed (pixels
   only): ...` (only the picture near a coordinate click changed: weak), or `→ unverified: nothing visible changed`
   with a `Next:` hint. Unverified means not seen, not failed: the app may act later or show it only in pixels, so
   look (or `wait_for`) before acting again, and do not repeat a click blindly. Other actions end with what changed
   (`→ opened "Save As"`, `"Untitled" is now "notes.txt"`, `closed "..."`, `front: "..."`). When that is not
   enough: the title in `list_windows`, a control's `value=` in `ui_tree` (a box marked `password` never
   shows one, and nothing reads it back), or a `screenshot`. Apps take a
   moment to react: rather than looking again and again, `wait_for` a window `title` (or `title_gone`, or a
   `control`, which also answers with its rectangle), or `idle: true` when you know no name to wait for (it returns
   once the screen has stopped changing), with a `timeout_ms`.
5. **Stop when the task is done**: `session_stop`, as your last call, unless the user wants to keep looking at the
   result (see Finishing). Until then the desktop and its programs keep running, and the user's viewer keeps
   showing the session as yours.

**Fewer round trips.** Each tool call costs you a turn, and turns, not the desktop, make a task slow. When you can
predict the next few steps, send them as one `batch`: `steps: [{"tool": "key", "keys": "ctrl+l"}, {"tool":
"type_text", "text": "https://example.com\n"}, {"tool": "wait_for", "title": "Example Domain"}]`. It stops at the
first failure and says which step failed. End a batch with a `wait_for` so it returns once the result is there, then
look once. Keep steps that depend on what you will see (where to click on a new page) for after that look.

Keyboard shortcuts beat hunting for small targets: `ctrl+l` then a URL in a browser, `ctrl+s` to save, `tab` to
move between fields, `alt+f4` to close.

**Screenshot pixels**: `screenshot` with `scale: 0.5` returns a half-size image, but `click` and every rectangle
stay in full-size pixels, so double what you read off a half-size image. To look closely at one spot or window cheaply, ask for
`region: [x, y, w, h]` (screen pixels) or `window: "title"` (both: region relative to the window): it comes at full
resolution, and the reply names the screen rectangle returned (clamped to the screen when the region ran over), so a
point on the image is that rectangle's corner plus its offset. A smaller `scale` saves tokens when you
only need to see the layout.

`screenshot` answers with a JPEG image, inline. Only in Claude Code's code mode (tool calls written as code)
does the client hand you the picture as the path of a JPEG file it saved instead: open that file to look, and do
not try to decode the reply as base64 there.

## Starting programs

Use `launch` (a path, or a name: on the PATH, or a registered program such as `msedge`) rather than the Start menu, which the hidden desktop does not have.
Windows 11 Sandbox images have no Notepad; Edge is there
(`C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe`).

Console programs (Sandbox): `launch` gives `cmd` and `powershell` a console window of their own, and `type_text`
works in both once the prompt is showing (PowerShell takes several seconds; keys sent before that are lost). In a
PowerShell window only characters on the keyboard layout arrive, not Korean or other non-layout text; put such
text in a `cmd` window, or give PowerShell its job as arguments: `command: "powershell.exe", args: ["-NoProfile",
"-Command", "Set-Content -Encoding UTF8 -Path ... -Value @('line 1','line 2')"]`. With no text editor, write a text file this way, then open it in Edge (`launch` msedge
with the file path) and read it back with `ui_tree` before saying it is saved. Console text is not in `ui_tree`;
read it from a `screenshot`.

**No shells on the hidden desktop unless the user allowed them**: there `launch` refuses programs that run the
commands they are given (cmd, PowerShell, pwsh, PowerShell ISE, conhost, Windows Terminal, WSL, bash, sh, wscript, cscript, mshta,
and `.bat` and `.cmd` files), because they would run commands as the user without the approval your client asks for
shell commands. The hidden desktop is on the user's own computer: run commands and write files with your own tools.
The user can allow them with `DOPPEL_ALLOW_SHELL=1` in the MCP server's environment; do not get around the refusal
another way (a copy or link under another name, a short 8.3 name, another program that runs commands).

Console programs (hidden desktop, when allowed): `launch` starts `cmd`, `powershell` and `pwsh` inside `conhost.exe`, which
gives them a console window on the agent desktop (started plainly they get none, or one in the user's own
terminal); the reply names the shell's own process. Typing and keys work as above. Their replies say `unverified: nothing visible changed` every time,
because a console's text is not a value that can be read back: that is expected there, so check with a
`screenshot`.

**No Notepad on the hidden desktop**: `launch` refuses it. Windows 11 Notepad reopens the user's own saved tabs,
so what you type would go into their documents, and its process stays behind after `session_stop`. Do not reach
it another way (a shell's `start`, a file association). Write text files with your own tools; to edit one,
use an editor such as VS Code (it gets a profile folder of its own, below) or the Sandbox backend.

On the **hidden desktop**, a program that is already open on the user's desktop takes over new windows, so they
would appear on the user's screen. So `launch` gives browsers and Electron apps (Edge, Chrome, Firefox, VS Code,
Cursor, Slack...) a profile folder of the session's own, new and empty, and removes it when the session ends:
`--user-data-dir=<folder>` (VS Code also `--extensions-dir`, Firefox `-profile <folder>`) is added in front of your
args, and Edge also gets `--inprivate` (a fresh Edge profile otherwise signs itself in with the user's Windows
Microsoft account and syncs their favourites, history and passwords into it). The reply says what was added. Just
launch them: `command: "msedge", args: ["--no-first-run", "<url>"]`. Launching the same program again in the session
uses the same folder (its open instance takes the new window). Give `--user-data-dir=<folder>` (Firefox:
`"-profile", "<folder>"`, two arguments) yourself only to keep a profile beyond the session, once and written exactly
so; another spelling of it is refused.

A fresh profile (or InPrivate window) is signed out of everything. Explorer and Office cannot be separated this way; on the hidden
desktop, do not open them, and ask for the Sandbox backend if the task needs them.

## Hidden-desktop limits

- Clicks reach browsers, Electron apps, standard Windows controls and Godot 4. Apps that take the mouse button's
  state from the real mouse miss what they use it for: Tk misses clicks and drags (use the keyboard there: `tab`
  moves the focus, then `type_text`), Godot 4 part of a drag (a slider follows a left drag, but a text selection does
  not grow and a middle or right drag does nothing), and a game may not follow the pointer. Where that blocks the
  task, say it needs the Sandbox. A few programs read the keyboard themselves and ignore keys too (Blender). A window
  drawn with OpenGL, or with Vulkan in some apps, comes out black or grey in a screenshot (on the one Intel GPU
  tried, Blender's Vulkan shows, Godot's Vulkan and Minecraft Java's do not): launch such an app with an option that
  shows (Blender `--gpu-backend vulkan`, Godot `--rendering-driver d3d12`); if none shows it (Minecraft Java there)
  or you cannot, say so rather than guess what it shows.
- `drag` works inside a window (sliders, selections, resizing) in browsers, Electron apps and standard controls;
  dragging between windows or apps does not.
- Where a click lands is worked out from window rectangles, not the real hit test: a see-through part of a layered
  overlay window (a click-through effect, a shaped window) still takes the click there, while on a real screen it
  would reach the window below. If a click on such a spot does nothing, use the control's ref or the keyboard.
  The Sandbox has the same rule before it clicks: a spot inside a disabled window's rectangle is refused as blocked
  even where that window is see-through.
- Only the primary monitor is shown and clicked; windows on another monitor are out of reach.
- A reply describes the app as last read. An app that changes itself between two of the tool's steps (disables a box
  right after it is selected, rewrites its text) can make the reply describe the moment before; look again when it
  matters.
- The clipboard is the user's own: `ctrl+c` would replace what they copied, `ctrl+v` paste it into your app. So
  `key` refuses the copy, cut and paste chords (`ctrl+c/x/v`, `ctrl+insert`, `shift+insert`, `shift+delete`) and
  `clipboard_get`/`clipboard_set` refuse to work unless the user turned them on (`DOPPEL_SHARED_CLIPBOARD=1`); type
  text with `type_text` and do not ask them to turn it on just to save typing. An app's own Copy/Paste menu items
  still reach the clipboard: avoid them unless the user asked.
- It is not a sandbox. Anything a program does there (delete files, send mail, install software) really happens.

## Stop and ask the user

- A sign-in, password, two-factor code, robot check or payment. Never type the user's credentials and never try
  to get past a robot check: hand the desktop over with `hand_off` (below) and let them do it.
- A permission or administrator prompt, an installer, or anything that changes the system.
- Sending, posting, buying, deleting: anything that cannot be undone or that others will see, unless the user asked
  for exactly that.
- `session_start` says a Windows Sandbox is already running (only one can run per PC): ask the user to close it,
  or offer the hidden desktop if its limits are fine for the task.

## Letting the user watch or take over

The user can watch your desktop live in Windows Terminal (1.22 or newer):

```
doppel view
```

or in a window of its own with `doppel watch`. `Ctrl+]` there hands their clicks and keys to your desktop, and
`Ctrl+]` again hands it back to you. Mention it when a task is long or when they want to see what you did.

### Taking turns: `hand_off`

You and the user never act at the same time. While it is their turn, every tool except `hand_off` is refused and
you cannot look either (they may be typing a password).

- When something on your desktop is theirs to do, call `hand_off` with `reason`: one sentence they can act on
  ("sign in to the mail account in the Edge window"). It answers at once; the reason shows in their viewer and as
  a tray notice. Then tell the user in your reply what you need and that they finish with Ctrl+] (or the done
  button), and either end your turn or wait with `hand_off` and `wait_s` (up to 50 s per call; call it again to
  keep waiting).
- When they hand back, the reply carries a note: how long they had control, which windows changed, and that refs
  from before are void. Look again (`ui_tree` or `screenshot`) before you act, and leave what they did as it is:
  do not retype a field they filled or reopen what they closed.
- The user can also take control unasked. You then get "the person has control of the agent desktop": wait with
  `hand_off` and `wait_s`, do not retry the refused call in a loop.
- `hand_off` with `cancel: true` takes your request back when you no longer need them.
- `session_stop` is refused while it is their turn (it would throw away what they are doing): wait for the
  hand-back, or take your request back first.
- Do not hand off what you can do yourself, and do not hand off because a dialog appeared: read it first.

## Never

- Never fall back to tools that act on the user's real desktop (computer use, screen capture of their screen,
  their browser extension) because doppeldesk is slow or a step failed. Report the problem instead.
- Never move the user's secrets or files into the agent desktop unless they asked.

## When things go wrong

| Reply | Meaning |
|---|---|
| `no session: call session_start first` | Start a session. |
| `no window title contains "..."` | `list_windows` shows the real titles. |
| `nothing was clicked: "..." is blocked by the window "..."` | A modal dialog holds the input: answer or close that dialog first. |
| `the window is minimized` (ui_tree) | `window` with `action: "restore"`, then `ui_tree` again. |
| `an open menu here lists no items` (ui_tree) | Some old menus hide their items from UI Automation: read the menu on a `screenshot`, then `key` `down` / `up` and `enter`. Open menus, drop-downs and context menus are otherwise listed first in `ui_tree`. |
| `ui_tree` shows only a frame for a browser or Electron window | It is still building its tree; call `ui_tree` again or use `find`. |
| `stopped at the node limit` | Use `find`, a smaller `depth` or a more specific `window`. |
| `the person has control of the agent desktop` / `waiting for the person` | It is the user's turn: `hand_off` with `wait_s` waits for the hand-back; nothing else works meanwhile. |
| `stale ref ...: it is from before the person had control` | The user used the desktop since: `ui_tree` again. |
| `not stopped: the person has control` / `not stopped: you asked the person` | `session_stop` waits for the user's turn to end: `hand_off` with `wait_s`, or `hand_off` with `cancel: true` if you asked. |
| `no reply from the agent desktop` | The session is gone or hung: `session_stop`, then `session_start`. |
| `an earlier Windows Sandbox is still shutting down or stuck` | Wait a minute and retry once; if it stays, tell the user (a restart clears it) and offer `backend: "hidden"`. |

## Finishing

Call `session_stop` when the task is done, unless the user wants to keep looking at the result. In the Sandbox
this throws everything away, so get anything the user needs (text, a summary of what you saw) first.

When the result is a file, where it lives matters to the user:

- **Sandbox**: the file disappears at `session_stop`, and doppeldesk cannot copy files out. Say so plainly, give the
  path inside the Sandbox and the file's full content (read back from the agent desktop, e.g. `clipboard_get` after
  copying it there), and offer to redo it on the hidden desktop (`backend: "hidden"`) if they need to keep the file.
- **Hidden desktop**: programs run as the user, so the file is really on their disk. Give the full path.
