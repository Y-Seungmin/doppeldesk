"""Real apps on the hidden desktop: Microsoft Edge (Chromium) and VS Code (Electron), each with its own throwaway
profile so it starts a new instance instead of handing the window to one already open on the user's desktop: Edge with
the one launch adds (a folder of the session's own, gone after session_stop), VS Code with one given in its args.
  Edge:    scripts/apps/page.html reports every action in its title (clicks, double click, right click, typed text,
           ctrl+k, scroll), read back through list_windows; element rectangles come from ui_tree.
  VS Code: type into a new file, ctrl+s, compare the file on disk.
Both: screenshots saved to %LOCALAPPDATA%/doppeldesk-test/apps-*.jpg, no test window on the user's desktop, no process
of the throwaway profiles left after session_stop. Run after `cargo build --release`: python scripts/mcp_apps.py"""
import json, os, re, shutil, subprocess, sys, time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_sandbox import OUT, Client  # noqa: E402
from mcp_tools import titles_on_my_desktop, wait  # noqa: E402

EDGE = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"
CODE = os.path.join(os.environ["LOCALAPPDATA"], "Programs", "Microsoft VS Code", "Code.exe")
PAGE = "file:///" + os.path.join(os.path.dirname(os.path.abspath(__file__)), "apps", "page.html").replace("\\", "/")
WORK = os.path.join(OUT, "apps")
results = []

import ctypes  # noqa: E402
ctypes.windll.shcore.SetProcessDpiAwareness(2)
SCALE = ctypes.windll.user32.GetDpiForSystem() / 96


def frame_button(w, nth):
    """The middle of a standard title bar's nth button from the right (0 close, 1 maximize, 2 minimize) of the
    window w, as Windows 11 draws them: each 46 wide at 100%, the frame's invisible border (7 at 100%) outside."""
    return w["x"] + w["w"] - round(7 * SCALE) - round((46 * nth + 23) * SCALE), w["y"] + round(7 * SCALE) + round(8 * SCALE)


# A form whose close button is greyed out and which does not come back from minimized; and one a modal dialog blocks.
STUCK = r"""Add-Type -ReferencedAssemblies System.Windows.Forms -TypeDefinition @'
using System; using System.Runtime.InteropServices; using System.Windows.Forms;
public class Stuck : Form {
  [DllImport("user32.dll")] static extern IntPtr GetSystemMenu(IntPtr h, bool revert);
  [DllImport("user32.dll")] static extern bool EnableMenuItem(IntPtr menu, uint item, uint flags);
  protected override void OnShown(EventArgs e) { base.OnShown(e); EnableMenuItem(GetSystemMenu(Handle, false), 0xF060, 1); }
  protected override void WndProc(ref Message m) {
    if (m.Msg == 0x112 && ((int)m.WParam & 0xFFF0) == 0xF120) return;  // SC_RESTORE: stays minimized
    base.WndProc(ref m);
  }
}
'@
$f = New-Object Stuck; $f.Text = 'dd stuck'; $f.Width = 500; $f.Height = 300
$f.StartPosition = 'Manual'; $f.Location = New-Object Drawing.Point(200, 150)
[void]$f.ShowDialog()"""
OWNER = r"""Add-Type -AssemblyName System.Windows.Forms
$f = New-Object Windows.Forms.Form; $f.Text = 'dd owner'; $f.Width = 500; $f.Height = 300
$f.StartPosition = 'Manual'; $f.Location = New-Object Drawing.Point(800, 150)
$m = New-Object Windows.Forms.Form; $m.Text = 'dd modal'; $m.Width = 260; $m.Height = 160
$m.StartPosition = 'Manual'; $m.Location = New-Object Drawing.Point(900, 600)
$f.Add_Shown({ [void]$m.ShowDialog($f) })
[void]$f.ShowDialog()"""


# A form that stops taking messages for 15 s, 4 s after it showed (its title says when).
HUNG = r"""Add-Type -AssemblyName System.Windows.Forms
$f = New-Object Windows.Forms.Form; $f.Text = 'dd soon'; $f.Width = 400; $f.Height = 200
$f.StartPosition = 'Manual'; $f.Location = New-Object Drawing.Point(200, 700)
$b = New-Object Windows.Forms.Button; $b.Text = 'Still here'; $b.Dock = 'Fill'; $f.Controls.Add($b)
$t = New-Object Windows.Forms.Timer; $t.Interval = 4000
$t.Add_Tick({ $t.Stop(); $f.Text = 'dd hung'; [Threading.Thread]::Sleep(15000); $f.Text = 'dd awake' })
$f.Add_Shown({ $t.Start() })
[void]$f.ShowDialog()"""


def frames(c):
    text = lambda r: " ".join(x["text"] for x in r["content"])
    at = lambda w: (w["x"], w["y"], w["w"], w["h"])
    for script in (STUCK, OWNER, HUNG):
        c.call("launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command", script])
    if not check("frames: the test windows open", wait(lambda: find_window(c, "dd stuck") and find_window(c, "dd owner") and find_window(c, "dd modal"), 40)):
        return
    # A window whose program hangs is said to not answer, at once, not after UI Automation's time limit; the
    # other windows are read meanwhile, and it is read again when it is back.
    if check("frames: (a window hangs)", wait(lambda: find_window(c, "dd hung"), 40, 0.2)):
        t0 = time.time()
        r, _ = c.call("ui_tree", window="dd hung")
        took = time.time() - t0
        check("frames: ui_tree of a window that hangs says so soon", r.get("isError") and "does not answer" in text(r) and took < 2.5, "%.1f s: %s" % (took, text(r)[:100]))
        t0 = time.time()
        r, _ = c.call("ui_tree", window="dd owner")
        check("frames: ... and another window is read meanwhile", not r.get("isError") and time.time() - t0 < 4, "%.1f s" % (time.time() - t0))
        # A picture does not wait for it either (it did, for as long as the window hung): it is a grey box in it.
        t0 = time.time()
        r, img = c.call("screenshot")
        took = time.time() - t0
        if img:
            open(os.path.join(OUT, "apps-frames-hung.jpg"), "wb").write(img[0])
        t1 = time.time()
        r2, img2 = c.call("screenshot", window="dd owner")
        check("frames: a screenshot does not wait for the window that hangs",
              not r.get("isError") and img and took < 1.5 and not r2.get("isError") and img2 and time.time() - t1 < 1.5 and find_window(c, "dd hung"),
              "%.2f s, then another window alone %.2f s" % (took, time.time() - t1))
        # wait_for a control in it does not give up on "does not answer": it finds it when the window is back.
        t0 = time.time()
        r, _ = c.call("wait_for", window="dd", control="Still here", timeout_ms=25000)
        check("frames: wait_for a control of the window that hangs waits until it answers", not r.get("isError") and "Still here" in text(r) and time.time() - t0 > 3,
              "%.1f s: %s" % (time.time() - t0, text(r)[:80]))
    time.sleep(1)
    # A close button that is greyed out closes nothing, pressed on the title bar either.
    w = find_window(c, "dd stuck")
    x, y = frame_button(w, 0)
    r, _ = c.call("click", x=x, y=y)
    time.sleep(1)
    check("frames: a click on a greyed-out close button closes nothing and says so", r.get("isError") and "not closed" in text(r) and find_window(c, "dd stuck"), text(r)[:120])
    # A window blocked by its modal dialog is not moved by its title bar, nor closed by its button.
    o = find_window(c, "dd owner")
    grip = (o["x"] + o["w"] // 3, o["y"] + round(15 * SCALE))
    r, _ = c.call("drag", from_x=grip[0], from_y=grip[1], to_x=grip[0] + 80, to_y=grip[1] + 60)
    time.sleep(1)
    check("frames: a drag on the title bar of a window its dialog blocks moves nothing and says so",
          r.get("isError") and "dd modal" in text(r) and at(find_window(c, "dd owner")) == at(o), text(r)[:120])
    x, y = frame_button(o, 0)
    r, _ = c.call("click", x=x, y=y)
    time.sleep(1)
    check("frames: ... and a click on its close button closes nothing", r.get("isError") and find_window(c, "dd owner") and find_window(c, "dd modal"), text(r)[:120])
    # A window that stays minimized is not said to be in front.
    c.call("window", window="dd stuck", action="minimize")
    r, _ = c.call("window", window="dd stuck", action="front")
    check("frames: window front of a window that stays minimized is an error, not \"in front\"",
          r.get("isError") and "in front" not in text(r) and find_window(c, "dd stuck")["minimized"], text(r)[:120])
    if check("frames: (the window that hung is back)", wait(lambda: find_window(c, "dd awake"), 30)):
        r, _ = c.call("ui_tree", window="dd awake")
        check("frames: ui_tree reads it again", not r.get("isError") and "Still here" in text(r), text(r)[:100])


def check(name, ok, detail=""):
    results.append((name, bool(ok), detail))
    print("%-4s %s %s" % ("ok" if ok else "FAIL", name, detail), flush=True)
    return ok


def windows(c):
    r, _ = c.call("list_windows")
    return json.loads(r["content"][0]["text"]) if not r.get("isError") else []


def find_window(c, part):
    return next((w for w in windows(c) if part in w["title"]), None)


def page_state(c):
    w = find_window(c, "dd-test {")
    if not w:
        return None
    t = w["title"]
    return json.loads(t[t.index("{"): t.rindex("}") + 1])


def rect(tree, pattern):
    m = re.search(pattern + r'.*\[(-?\d+),(-?\d+),(\d+),(\d+)\]', tree, re.M)
    if not m:
        return None
    x, y, w, h = map(int, m.groups())
    return x + w // 2, y + h // 2


def shot(c, name):
    _, img = c.call("screenshot")
    if img:
        open(os.path.join(OUT, "apps-%s.jpg" % name), "wb").write(img[0])


def session_dir(c):
    """The session's folder of the server `c` talks to (its profiles are in it)."""
    return os.path.join(os.environ["LOCALAPPDATA"], "doppeldesk", "hidden", str(c.p.pid))


def holding(text):
    """A PowerShell -like pattern for "has `text` in it", `text` taken as it is (a [ ] or * in a path is no wildcard)."""
    return "('*' + [WildcardPattern]::Escape('%s') + '*')" % text.replace("'", "''")


def leftovers(c):
    """Processes still running from either throwaway profile: VS Code's, or one in the session's folder."""
    ps = ("Get-CimInstance Win32_Process | Where-Object { $_.ProcessId -ne $PID -and ($_.CommandLine -like %s -or "
          "$_.CommandLine -like %s) } | Select-Object -ExpandProperty ProcessId" % (holding(WORK), holding(session_dir(c))))
    out = subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True, encoding="mbcs", errors="replace").stdout
    return [l for l in out.split() if l.isdigit()]


def command_lines(needle):
    """The command lines of the processes whose command line has `needle` in it (Edge's own, not its helpers')."""
    ps = ("Get-CimInstance Win32_Process | Where-Object { $_.ProcessId -ne $PID -and $_.CommandLine -like %s -and "
          "$_.CommandLine -notlike '*--type=*' } | Select-Object -ExpandProperty CommandLine" % holding(needle))
    out = subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True, encoding="mbcs", errors="replace").stdout
    return [l for l in out.splitlines() if l.strip()]


def edge(c):
    # No profile given: launch adds a folder of the session's own, and --inprivate (a fresh Edge profile otherwise
    # signs itself in with the user's Microsoft account and syncs into it).
    args = ["--no-first-run", "--no-default-browser-check", "--disable-sync", "--window-position=80,60", "--window-size=1300,950", "--new-window", PAGE]
    # By its registered name (App Paths): Edge is in no folder of PATH.
    r, _ = c.call("launch", command="msedge", args=args)
    said = " ".join(x["text"] for x in r["content"])
    if not check("edge: launch by its registered name (msedge)", not r.get("isError"), said[:120]):
        return
    # The session's first profiles folder (1), Edge's in it.
    folder = os.path.join(session_dir(c), "profiles", "1", "msedge")
    check("edge: started with a profile folder of the session's own, and --inprivate", " --inprivate added" in said
          and "--user-data-dir=" + folder in said and "new and empty" in said and os.path.isdir(folder), said[:300])
    # What Edge was started with, not what the reply says.
    lines = wait(lambda: command_lines("--user-data-dir=" + folder), 10)
    check("edge: its process runs with that folder and --inprivate", bool(lines) and all("--inprivate" in l for l in lines), str(lines)[:300])
    check("edge: window on the hidden desktop", wait(lambda: page_state(c) is not None, 30))
    time.sleep(2)
    shot(c, "edge-1-start")
    # One call, default depth: ui_tree waits for Chromium to build its accessibility tree, and the page's ~10
    # layers of empty panes are folded away.
    r, _ = c.call("ui_tree", window="dd-test")
    tree = r["content"][0]["text"]
    open(os.path.join(OUT, "apps-edge-tree.txt"), "w", encoding="utf-8").write(tree)
    press, twice, menu = rect(tree, r'Button "Press me"'), rect(tree, r'Button "Double me"'), rect(tree, r'Button "Right-click me"')
    if not check("edge: ui_tree at the default depth reaches the page's buttons", press and twice and menu,
                 "%d lines" % tree.count("\n")):
        return
    r, _ = c.call("ui_tree", window="dd-test", find="field")
    found = r["content"][0]["text"]
    field = rect(found, r'Edit "Field"')
    check("edge: ui_tree find returns just the field, with its ancestors", field and found.count("\n") == 1 and " in Document " in found,
          found.strip()[:120])
    # A password box: the tree says it is one and nothing of what it holds (not its length either), before and
    # after a value is set in it; no reply quotes what it reads.
    secret = re.search(r'(@\d+\.\d+) (Edit "Secret"[^\n]*)', tree)
    said = c.call("set_value", ref=secret.group(1), value="fake-pw-22")[0]["content"][0]["text"] if secret else "no ref"
    after = c.call("ui_tree", window="dd-test")[0]["content"][0]["text"]
    lines = [secret.group(2) if secret else "", (re.search(r'Edit "Secret"[^\n]*', after) or [""])[0]]
    took = wait(lambda: (page_state(c) or {}).get("pw") == 1, 5)
    check("edge: a password box's value is told nowhere",
          took and all(re.match(r'Edit "Secret" id="secret" password \[', l) for l in lines) and "cannot be read back" in said
          and not re.search(r"fake-pw|\u2022", tree + after + said) and "reads" not in said, "took %s, %s | %s" % (bool(took), lines, said[:120]))
    r, _ = c.call("ui_tree", window="dd-test", find="zzz-nothing")
    check("edge: ui_tree find with no match says so", r["content"][0]["text"].startswith("no control"), r["content"][0]["text"].strip())
    if not field:
        return
    c.call("click", x=press[0], y=press[1])
    c.call("click", x=press[0], y=press[1])
    check("edge: click x2", wait(lambda: (page_state(c) or {}).get("clicks") == 2, 5), str(page_state(c)))
    c.call("click", x=twice[0], y=twice[1], double=True)
    check("edge: double click", wait(lambda: (page_state(c) or {}).get("dbl", 0) >= 1, 5))
    c.call("click", x=menu[0], y=menu[1], button="right")
    check("edge: right click", wait(lambda: (page_state(c) or {}).get("ctx", 0) >= 1, 5))
    c.call("click", x=field[0], y=field[1])
    c.call("type_text", text="héllo 한글 😀")
    check("edge: type_text into the field", wait(lambda: (page_state(c) or {}).get("text") == "héllo 한글 😀", 5),
          repr((page_state(c) or {}).get("text")))
    c.call("key", keys="ctrl+a")
    c.call("type_text", text="x")
    check("edge: ctrl+a then type replaces the text", wait(lambda: (page_state(c) or {}).get("text") == "x", 5),
          repr((page_state(c) or {}).get("text")))
    c.call("key", keys="ctrl+k")
    check("edge: ctrl+k reaches the page", wait(lambda: (page_state(c) or {}).get("chord") == "ctrl+k", 5))
    r, _ = c.call("ui_tree", window="dd-test", find="drag pad")
    pad = re.search(r'\[(-?\d+),(-?\d+),(\d+),(\d+)\]', r["content"][0]["text"])
    if check("edge: drag pad in ui_tree", pad, r["content"][0]["text"].strip()[:100]):
        px, py, pw, ph = map(int, pad.groups())
        c.call("drag", from_x=px + 50, from_y=py + ph // 2, to_x=px + 350, to_y=py + ph // 2)
        check("edge: drag moved 300 px", wait(lambda: (page_state(c) or {}).get("drag") == 300, 5), "drag=%s" % (page_state(c) or {}).get("drag"))
    # Refs: a click by ref invokes the page's button, set_value fills the field, both without the pointer.
    found = c.call("ui_tree", window="dd-test", find="press me")[0]["content"][0]["text"]
    ref = re.search(r'(@\d+\.\d+) Button "Press me"', found)
    before = (page_state(c) or {}).get("clicks", 0)
    t0 = time.time()
    r, _ = c.call("click", ref=ref.group(1)) if ref else ({"content": [{"text": "no ref"}]}, None)
    check("edge: click by ref", ref and wait(lambda: (page_state(c) or {}).get("clicks") == before + 1, 5),
          "%s, %.0f ms" % (r["content"][0]["text"], (time.time() - t0) * 1000))
    found = c.call("ui_tree", window="dd-test", find="field")[0]["content"][0]["text"]
    ref = re.search(r'(@\d+\.\d+) Edit "Field"', found)
    t0 = time.time()
    r, _ = c.call("set_value", ref=ref.group(1), value="값 by ref") if ref else ({"content": [{"text": "no ref"}]}, None)
    check("edge: set_value reaches the page (input event)", ref and wait(lambda: (page_state(c) or {}).get("text") == "값 by ref", 5),
          "%s, %.0f ms, page text=%r" % (r["content"][0]["text"], (time.time() - t0) * 1000, (page_state(c) or {}).get("text")))
    c.call("scroll", x=press[0], y=press[1] + 300, dy=10)
    check("edge: scroll", wait(lambda: (page_state(c) or {}).get("y", 0) > 0, 5), "y=%s" % (page_state(c) or {}).get("y"))
    shot(c, "edge-2-after")
    # A browser behind another window comes to the front, by `window front` and by a click on what shows of it
    # (Windows does not move it to the top on a desktop without input: the others are put behind it).
    first = lambda: windows(c)[0]["title"]
    c.call("launch", command="cmd.exe", args=["/k", "title dd in front"])
    check("edge: (a console opens in front of it)", wait(lambda: first() == "dd in front", 10), first())
    r, _ = c.call("window", window="dd-test", action="front")
    check("edge: window front brings it in front of the console", not r.get("isError") and "dd-test" in first(), r["content"][0]["text"][:90])
    c.call("window", window="dd in front", action="front")
    e, con = find_window(c, "dd-test"), find_window(c, "dd in front")
    # Just below the console, on the page: Edge's window reaches past the bottom of the screen, and a point 40
    # above its lower edge was off the screen (y 1223 of 1200).
    below = (e["x"] + e["w"] // 2, con["y"] + con["h"] + 60)
    check("edge: (the console is in front again, and Edge shows below it)", first() == "dd in front" and below[1] < e["y"] + e["h"], "%s %s" % (first(), below))
    r, _ = c.call("click", x=below[0], y=below[1])
    came = wait(lambda: "dd-test" in first(), 5)
    shot(c, "edge-3-clicked-to-front")
    check("edge: a click on it brings it to the front", came, "%s | %s" % (first()[:30], " ".join(r["content"][0]["text"][:200].split())))
    # A standard title bar takes no mouse message on the hidden desktop: the guest moves, maximizes and minimizes.
    # Edge is over the console now: a press where the console's title bar is would be Edge's.
    e, con = find_window(c, "dd-test"), find_window(c, "dd in front")
    c.call("window", window="dd in front", action="front")
    check("console: (in front again, having been under Edge)", wait(lambda: first() == "dd in front", 5),
          "edge %s console %s" % ((e["x"], e["y"], e["w"], e["h"]), (con["x"], con["y"], con["w"], con["h"])))
    grip = (con["x"] + con["w"] // 2, con["y"] + 18)
    c.call("drag", from_x=grip[0], from_y=grip[1], to_x=grip[0] + 70, to_y=grip[1] + 50)
    moved = wait(lambda: (lambda w: w and (w["x"], w["y"], w["w"], w["h"]) == (con["x"] + 70, con["y"] + 50, con["w"], con["h"]))(find_window(c, "dd in front")), 5)
    check("console: a drag on its title bar moves the window", moved, str(find_window(c, "dd in front")))
    con = find_window(c, "dd in front")
    c.call("click", x=con["x"] + con["w"] // 2, y=con["y"] + 18, double=True)
    check("console: a double click on its title bar maximizes it", wait(lambda: find_window(c, "dd in front")["w"] > con["w"] + 100, 5), str(find_window(c, "dd in front")))
    big = find_window(c, "dd in front")
    c.call("click", x=big["x"] + big["w"] // 2, y=big["y"] + 18, double=True)
    check("console: ... and another one puts it back", wait(lambda: find_window(c, "dd in front")["w"] == con["w"], 5), str(find_window(c, "dd in front")))
    con = find_window(c, "dd in front")
    x, y = frame_button(con, 2)
    c.call("click", x=x, y=y)
    check("console: a click on its minimize button minimizes it", wait(lambda: find_window(c, "dd in front")["minimized"], 5), str(find_window(c, "dd in front")))
    c.call("window", window="dd in front", action="restore")
    c.call("window", window="dd in front", action="close")
    wait(lambda: find_window(c, "dd in front") is None, 5)
    # Edge again in the same session: the same folder, so the running instance opens the window, here.
    r, _ = c.call("launch", command="msedge", args=["--new-window", "data:text/html,<title>dd-test second</title>second"])
    said = " ".join(x["text"] for x in r["content"])
    again = wait(lambda: find_window(c, "dd-test second"), 15)
    check("edge: launched again, the same folder, and its window on the hidden desktop", not r.get("isError") and again
          and "--user-data-dir=" + folder in said and "an earlier launch made" in said, said[:300])


def vscode(c):
    target = os.path.join(WORK, "dd-code.txt")
    open(target, "w").close()
    args = ["--user-data-dir=" + os.path.join(WORK, "code"), "--extensions-dir=" + os.path.join(WORK, "code-ext"),
            "--disable-workspace-trust", "--skip-welcome", "--new-window", target]
    r, _ = c.call("launch", command=CODE, args=args)
    if not check("vscode: launch", not r.get("isError")):
        return
    w = wait(lambda: find_window(c, "dd-code.txt"), 40)
    if not check("vscode: window on the hidden desktop", w, w and w["title"]):
        return
    time.sleep(4)  # let the editor finish loading
    shot(c, "code-1-start")
    c.call("click", x=w["x"] + w["w"] // 2, y=w["y"] + w["h"] // 2)
    text = "hello 한글 😀\nsecond line"
    c.call("type_text", text=text)
    c.call("key", keys="ctrl+s")
    got = wait(lambda: open(target, encoding="utf-8").read(), 5)
    check("vscode: type_text + ctrl+s saved the text", (got or "").replace("\r\n", "\n") == text, repr(got))
    # Its UI tree is far past the tree mode's node limit; find reaches the palette's list all the same.
    c.call("key", keys="ctrl+shift+p")
    time.sleep(1)
    shot(c, "code-2-palette")
    t0 = time.time()
    # A built-in editor command near the top of the alphabetical list (VS Code dropped "Accounts: Manage Accounts" there).
    r, _ = c.call("ui_tree", window="Visual Studio Code", find="Add Cursor Below")
    found = r["content"][0]["text"]
    check("vscode: ui_tree find reaches a command palette item", rect(found, r'"Add Cursor Below'),
          "%.1f s: %s" % (time.time() - t0, found.strip()[:160]))
    c.call("type_text", text="File: New Untitled Text File")
    time.sleep(0.5)
    c.call("key", keys="enter")
    w = wait(lambda: find_window(c, "Untitled-1"), 5)
    check("vscode: ctrl+shift+p, then a command run from the palette", w, w and w["title"])


def main():
    shutil.rmtree(WORK, ignore_errors=True); os.makedirs(WORK)
    for name, fn in (("edge", edge), ("frames", frames), ("vscode", vscode)):
        c = Client()
        r, _ = c.call("session_start", backend="hidden")
        try:
            fn(c)
        finally:
            # A failed listing is a failed check, not an exception: what follows (the session, the profiles) still goes.
            try:
                leaked = [t for t in titles_on_my_desktop() if "dd-test" in t or "dd-code" in t]
            except OSError as e:
                leaked = ["(the windows on your desktop could not be listed: %s)" % e]
            check("%s: nothing on the user's desktop" % name, not leaked, str(leaked))
            c.call("session_stop")
            # The session's folder, with the profile launch made in it, goes when the session ends.
            gone = wait(lambda: not os.path.exists(session_dir(c)), 3, 0.1)
            check("%s: the session's folder is gone after session_stop" % name, gone, session_dir(c))
            c.p.stdin.close(); c.p.wait(10)
            time.sleep(2)
            left = leftovers(c)
            check("%s: no process left after session_stop" % name, not left, str(left))
    failed = [n for n, ok, _ in results if not ok]
    # The throwaway profiles can hold data the browser synced from the user's account; do not leave them behind.
    shutil.rmtree(WORK, ignore_errors=True)
    print("\n%d/%d checks passed" % (len(results) - len(failed), len(results)))
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
