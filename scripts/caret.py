"""Where the caret of the window in front is, told to a window viewer while a person has control (`Live::caret`;
doppel watch draws what the person's IME composes there). End to end over MCP on the hidden desktop: a WinForms text
box (a Win32 edit: the system caret, in a program that does not know DPI) and an Edge input (Chromium: the caret it
tells MSAA). Then a window in front that does not answer (its thread asleep, the caret asked of MSAA): the frames
go on, no caret is told, and the session still ends at once. The viewer is a stand-in that writes view-jpeg.json and
ctl.json as doppel watch does, so nothing appears on your screen and no real key or click is made.
Run after `cargo build --release`: python scripts/caret.py"""
import atexit, ctypes, io, json, os, re, shutil, subprocess, sys, tempfile, time

from PIL import Image

# A folder of its own for the session (as scripts/watch_control.py): a doppel watch of yours does not show it.
os.environ["LOCALAPPDATA"] = tempfile.mkdtemp(prefix="doppel-caret-")
atexit.register(shutil.rmtree, os.environ["LOCALAPPDATA"], True)
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_sandbox import Client  # noqa: E402
from mcp_tools import FORM, form, titles_on_my_desktop, wait  # noqa: E402

EDGE = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"
results = []


def check(name, ok, detail=""):
    results.append(bool(ok))
    print("%-4s %s %s" % ("ok" if ok else "FAIL", name, detail), flush=True)
    return ok


def read_json(path):
    for _ in range(50):
        try:
            return json.load(open(path, encoding="utf-8"))
        except (OSError, ValueError):
            time.sleep(0.02)  # being replaced
    return {}


class Viewer:
    """A viewer's batches in ctl.json, one at a time, each acked (as in scripts/handoff.py)."""

    def __init__(self, mb, viewer, seq):
        self.mb, self.viewer, self.seq, self.token = mb, viewer, seq, 0

    def send(self, actions=(), hold=False, release=False):
        self.seq += 1
        seq = self.seq
        session = read_json(os.path.join(self.mb, "guest-alive.json"))["session"]
        body = json.dumps({"seq": seq, "session": session, "actions": list(actions), "viewer": self.viewer, "hold": hold,
                           "release": release, "token": self.token}).encode()
        with open(os.path.join(self.mb, "ctl.json"), "r+b") as f:
            f.write(body + b" " * (4096 - len(body)))
        mine = lambda a: a if a.get("seq") == seq and a.get("viewer") == self.viewer else None
        ack = wait(lambda: mine(read_json(os.path.join(self.mb, "ctl-ack.json"))), 5, 0.05) or {"error": "no ack"}
        self.token = ack.get("token", 0) if ack.get("holder") == self.viewer else 0
        return ack


def beat(mb, n):
    """The window viewer's heartbeat: it watches, so the guest sends it JPEG frames and their meta."""
    raw = json.dumps({"beat": n, "viewer": 0xCA2E7, "width": 1280, "height": 800, "jpeg": True}).encode().ljust(256, b" ")
    with open(os.path.join(mb, "view-jpeg.json"), "wb") as f:
        f.write(raw)


def caret(mb):
    return read_json(os.path.join(mb, "live-jpeg.json")).get("caret")


def box(tree, pattern):
    m = re.search(pattern + r'.*\[(-?\d+),(-?\d+),(\d+),(\d+)\]', tree, re.M)
    return tuple(map(int, m.groups())) if m else None


def inside(c, b, slack=4):
    """The caret lies in the box (x, y, w, h), its top-left corner and its height."""
    return c and b and b[0] - slack <= c[0] <= b[0] + b[2] and b[1] - slack <= c[1] and c[3] <= b[1] + b[3] + slack and 8 <= c[3] - c[1] <= 80


def control(c, mb, v, n):
    """Take control at the stand-in viewer; the caret is told only then."""
    beat(mb, n)
    # One frame that was read, and what it tells.
    told_before = wait(lambda: (lambda f: f if f.get("frame") else None)(read_json(os.path.join(mb, "live-jpeg.json"))), 10, 0.1)
    no_caret = bool(told_before) and told_before.get("caret") is None
    ack = v.send(hold=True)
    return no_caret, ack


def run(c, mb, v, title, pattern, n0, what):
    tree = c.call("ui_tree", window=title)[0]["content"][0]["text"]
    b = box(tree, pattern)
    m = re.search(r'(@\d+\.\d+) ' + pattern, tree)
    if not check("%s: the box is found" % what, b and m, str(b)):
        return
    c.call("click", ref=m.group(1))
    c.call("type_text", text="abc")
    time.sleep(0.5)
    quiet, ack = control(c, mb, v, n0)
    check("%s: no caret is told while nobody has control" % what, quiet)
    check("%s: control taken" % what, not ack.get("error") and ack.get("holder") == v.viewer, str(ack))
    n = [n0]

    def keep():
        n[0] += 1
        beat(mb, n[0])
        v.send(hold=True)
        return caret(mb)
    first = wait(keep, 5, 0.3)
    check("%s: the caret is told, in the box" % what, inside(first, b), "caret %s box %s" % (first, b))
    # The person types (committed text, as an IME commits it): the caret goes right, by about as much as it typed.
    v.send([{"action": "type_text", "text": "wxyz"}], hold=True)
    moved = wait(lambda: (lambda c2: c2 if c2 and first and c2[0] > first[0] + 10 else None)(keep()), 5, 0.3)
    check("%s: typing moves it right, and it stays in the box" % what, inside(moved, b), "before %s after %s" % (first, moved))
    v.send(hold=False, release=True)
    time.sleep(0.6)
    beat(mb, n[0] + 1)
    # A frame read after it (one that could not be read is no answer): none told.
    frame = lambda: read_json(os.path.join(mb, "live-jpeg.json"))
    gone = wait(lambda: (lambda f: f if f.get("frame") and f.get("caret") is None else None)(frame()), 5, 0.2)
    check("%s: handed back, no caret is told" % what, gone, str(frame()))
    if not moved:
        return
    # Where it was told is where the text ends on the screen, to a few pixels: the rightmost dark column of the
    # caret's line near it (the last letter, or the caret itself). A program that does not know DPI and is taken
    # in the wrong units is off by a fifth of the way from the screen's corner (125 %), far more.
    top, high = moved[1] + 2, max(moved[3] - moved[1] - 4, 1)
    _, img = c.call("screenshot", region=[moved[0] - 100, top, 140, high], scale=1)
    dark = []
    if img:
        pic = Image.open(io.BytesIO(img[0])).convert("L")
        dark = [x for x in range(pic.width) if any(pic.getpixel((x, y)) < 110 for y in range(pic.height))]
    end = moved[0] - 100 + dark[-1] if dark else None
    check("%s: the caret told is where the text ends on the screen" % what, end is not None and -6 <= end - moved[0] <= 4, "text ends at %s, caret told at %s" % (end, moved[0]))


# A window that does not answer: its thread sleeps 30 s a second after it shows, the focus on a button (no system
# caret, so the caret is asked of MSAA, which waits on that thread). Beside it, in a process of its own, a clock that
# changes ten times a second, so there is a new frame to take whenever the viewers' loop is free to.
HUNG = r"""
Add-Type -AssemblyName System.Windows.Forms
$f = New-Object Windows.Forms.Form; $f.Text = 'caret hung'; $f.StartPosition = 'Manual'; $f.Location = '300,200'; $f.Size = '500,300'
$b = New-Object Windows.Forms.Button; $b.Text = 'no caret here'; $b.Dock = 'Fill'; $f.Controls.Add($b)
$s = New-Object Windows.Forms.Timer; $s.Interval = 1000
$s.Add_Tick({ $s.Stop(); $f.Text = 'caret hung asleep'; [System.Threading.Thread]::Sleep(30000) })
$f.Add_Shown({ $b.Focus(); $s.Start() })
[void]$f.ShowDialog()
"""
TICKER = r"""
Add-Type -AssemblyName System.Windows.Forms
$f = New-Object Windows.Forms.Form; $f.Text = 'caret ticker'; $f.StartPosition = 'Manual'; $f.Size = '420,160'
# In the corner of the screen it is on, whatever its size (beside the window that sleeps, at 300,200 to 800,500).
$a = [Windows.Forms.Screen]::PrimaryScreen.WorkingArea; $f.Location = New-Object Drawing.Point([Math]::Max(0, $a.Right - 440), [Math]::Max(0, $a.Bottom - 180))
$l = New-Object Windows.Forms.Label; $l.Dock = 'Fill'; $l.Font = New-Object Drawing.Font('Consolas', 28); $f.Controls.Add($l)
$k = New-Object Windows.Forms.Timer; $k.Interval = 100; $k.Add_Tick({ $l.Text = [DateTime]::Now.ToString('HH:mm:ss.f') }); $k.Start()
[void]$f.ShowDialog()
"""


# A window whose thread keeps no focus (as some programs' on the hidden desktop: nothing there is ever activated): each
# time a box gets the focus it is taken away again (SetFocus(NULL)), and the system caret is put in box a. Typing then
# goes to the box clicked last (hidden_input: the focus, else the last click), here box b.
TWO = r"""
Add-Type -AssemblyName System.Windows.Forms
Add-Type -Name W -Namespace Caret -MemberDefinition '[DllImport("user32.dll")] public static extern IntPtr SetFocus(IntPtr h);
[DllImport("user32.dll")] public static extern bool CreateCaret(IntPtr h, IntPtr b, int w, int hh);
[DllImport("user32.dll")] public static extern bool SetCaretPos(int x, int y);
[DllImport("user32.dll")] public static extern bool ShowCaret(IntPtr h);
[DllImport("user32.dll")] public static extern IntPtr GetFocus();'
$f = New-Object Windows.Forms.Form; $f.Text = 'caret two boxes'; $f.StartPosition = 'Manual'; $f.Location = '200,150'; $f.Size = '600,320'
$a = New-Object Windows.Forms.TextBox; $a.AccessibleName = 'box a'; $a.Location = '20,20'; $a.Width = 520; $a.Font = New-Object Drawing.Font('Consolas', 16); $f.Controls.Add($a)
$b = New-Object Windows.Forms.TextBox; $b.AccessibleName = 'box b'; $b.Location = '20,160'; $b.Width = 520; $b.Font = New-Object Drawing.Font('Consolas', 16); $f.Controls.Add($b)
# The title says whether it worked: the thread has no focus, and the caret was made and shown in box a.
$none = { [void][Caret.W]::SetFocus([IntPtr]::Zero)
  $made = [Caret.W]::CreateCaret($a.Handle, [IntPtr]::Zero, 2, 22) -and [Caret.W]::SetCaretPos(6, 3) -and [Caret.W]::ShowCaret($a.Handle)
  $f.Text = if ($made -and [Caret.W]::GetFocus() -eq [IntPtr]::Zero) { 'caret two boxes: no focus, caret in a' } else { 'caret two boxes: not so' } }
$a.Add_GotFocus({ [void]$f.BeginInvoke([Action]$none) }); $b.Add_GotFocus({ [void]$f.BeginInvoke([Action]$none) })
$f.Add_Shown({ [void]$f.BeginInvoke([Action]$none) })
[void]$f.ShowDialog()
"""


def two(c, mb, v, n0):
    """The window of TWO: no caret is told while typing goes to box b and the caret is in box a."""
    tree = c.call("ui_tree", window="caret two boxes")[0]["content"][0]["text"]
    a, b = box(tree, r'Edit "box a"'), box(tree, r'Edit "box b"')
    m = re.search(r'(@\d+\.\d+) Edit "box b"', tree)
    if not check("no focus: both boxes are found", a and b and m, tree[:300]):
        return
    c.call("click", ref=m.group(1))
    c.call("type_text", text="xyz")
    time.sleep(0.5)
    after = c.call("ui_tree", window="caret two boxes")[0]["content"][0]["text"]
    check("no focus: typing goes to the box clicked last", re.search(r'Edit "box b".*value="xyz"', after) and not re.search(r'Edit "box a".*value="x', after), after[:300])
    # What the test is about: the window's thread has no focus and its caret is in box a (the window says so in its title).
    said = titles(c)
    check("no focus: the thread has no focus, its caret is in box a", "no focus, caret in a" in said, said[:300])
    quiet, ack = control(c, mb, v, n0)
    check("no focus: control taken", not ack.get("error") and ack.get("holder") == v.viewer, str(ack))
    live = os.path.join(mb, "live-jpeg.json")
    first, metas = read_json(live), []
    for n in range(n0 + 1, n0 + 9):  # 2 s: the caret is looked for every 100 ms while a person has control
        beat(mb, n)
        v.send(hold=True)
        time.sleep(0.25)
        metas.append(read_json(live))
    # Every read read and the frames went on (a frame not read tells no caret: it proves nothing).
    read = all("frame" in m for m in [first] + metas) and metas[-1]["frame"] > first["frame"]
    told = [m.get("caret") for m in metas if m.get("caret")]
    check("no focus: no caret is told (typing goes to box b, the caret is in box a)", read and not told,
          "read %s, frames %s to %s, told %s, box a %s, box b %s" % (read, first.get("frame"), metas[-1].get("frame"), told[:3], a, b))
    v.send(hold=False, release=True)
    time.sleep(0.6)


def titles(c):
    return c.call("list_windows")[0]["content"][0]["text"]


def guest_of(pid):
    # The guest is the server's exe, run as `doppel guest` by it.
    out = subprocess.run(["powershell", "-NoProfile", "-Command", "(Get-CimInstance Win32_Process -Filter \"Name='doppel.exe' AND ParentProcessId=%d\").ProcessId" % pid],
                         capture_output=True, text=True).stdout.split()
    return int(out[0]) if out else None


def ended_within(pid, secs):
    k = ctypes.WinDLL("kernel32", use_last_error=True)
    h = k.OpenProcess(0x00100000, False, pid)  # SYNCHRONIZE
    if not h:
        # Gone already (no such process: ERROR_INVALID_PARAMETER); any other refusal (access denied) is of one
        # that may still run.
        return ctypes.get_last_error() == 87
    try:
        return k.WaitForSingleObject(h, int(secs * 1000)) == 0
    finally:
        k.CloseHandle(h)


def hung(c, mb, v, n0):
    """Returns True when the session was stopped here."""
    c.call("launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command", TICKER])
    wait(lambda: "caret ticker" in titles(c) or None, 30)
    c.call("launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command", HUNG])
    asleep = wait(lambda: "caret hung asleep" in titles(c) or None, 30)
    if not check("hung: the window in front does not answer (its thread asleep)", asleep):
        return False
    quiet, ack = control(c, mb, v, n0)
    check("hung: control taken", not ack.get("error") and ack.get("holder") == v.viewer, str(ack))
    live = os.path.join(mb, "live-jpeg.json")
    first = read_json(live)
    metas, n, until = [], n0, time.time() + 3
    while time.time() < until:
        n += 1
        beat(mb, n)
        metas.append(read_json(live))
        time.sleep(0.2)
    last = read_json(live)
    metas.append(last)
    # Every read read (one that could not be read is no frame and no caret: it proves nothing).
    read = all("frame" in m for m in [first] + metas)
    went = read and last["frame"] - first["frame"] >= 10
    check("hung: while it does not answer, the frames go on", went, "read %s, frames %s to %s in 3 s" % (read, first.get("frame"), last.get("frame")))
    told = [m.get("caret") for m in metas if m.get("caret")]
    check("hung: and no caret is told", read and not told, "read %s, %s" % (read, told[:3]))
    # Handed back (a session is not stopped while a person has control), the window still asleep.
    v.send(hold=False, release=True)
    guest = guest_of(c.p.pid)
    t0 = time.time()
    said = c.call("session_stop")[0]["content"][0]["text"]
    # Ten seconds from asking, the wait for the answer among them.
    left = 10 - (time.time() - t0)
    gone = guest is not None and said.startswith("stopped") and left > 0 and ended_within(guest, left)
    check("hung: the session ends, its guest with it, while that window still sleeps", gone, "guest %s, %.1f s: %s" % (guest, time.time() - t0, said[:80]))
    return True


c = Client("caret")
stopped = False
try:
    c.call("session_start", backend="hidden")
    mb = os.path.join(os.environ["LOCALAPPDATA"], "doppeldesk", "hidden", str(c.p.pid), "mailbox")
    v = Viewer(mb, 0xCA2E7, int(time.time() * 1000))
    c.call("launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command", FORM])
    wait(lambda: form(c), 30)
    run(c, mb, v, "doppel typing test", r'Edit ', 100, "winforms")
    c.call("window", action="close", window="doppel typing test")
    c.call("launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command", TWO])
    wait(lambda: "caret two boxes" in titles(c) or None, 30)
    two(c, mb, v, 150)
    c.call("window", action="close", window="caret two boxes")
    work = os.path.join(os.environ["LOCALAPPDATA"], "edge-work")
    os.makedirs(work)
    page = os.path.join(work, "caret.html")
    open(page, "w", encoding="utf-8").write('<!doctype html><title>caret page</title><input aria-label="the box" size="40" style="font-size:20px">')
    c.call("launch", command=EDGE, args=["--inprivate", "--user-data-dir=" + os.path.join(work, "edge"), "--no-first-run",
                                         "--no-default-browser-check", "--window-position=200,120", "--window-size=900,500", "file:///" + page.replace("\\", "/")])
    wait(lambda: "caret page" in c.call("list_windows")[0]["content"][0]["text"] or None, 30)
    time.sleep(2)
    run(c, mb, v, "caret page", r'Edit "the box"', 200, "edge")
    check("no window of the test is on your desktop", not [t for t in titles_on_my_desktop() if "caret page" in t or "doppel typing test" in t])
    stopped = hung(c, mb, v, 300)
finally:
    if not stopped:
        c.call("session_stop")
    c.p.stdin.close(); c.p.wait(10)

print("%d/%d ok" % (sum(results), len(results)))
sys.exit(0 if all(results) else 1)
