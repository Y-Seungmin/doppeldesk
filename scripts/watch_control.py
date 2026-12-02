"""Control from the doppel watch window, end to end without touching the real keyboard or mouse: the test posts the
window messages a person's input would produce (with ctrl held in that window's thread keyboard state only), then
reads the test form back through MCP. Hidden desktop; the doppel watch window is kept beside the screens (nothing
of it shows, and it never takes the focus). What an IME commits is taken from its message, which a test cannot make:
a debug build reads it from DOPPEL_TEST_COMMITTED instead, so that check needs one (DOPPEL_EXE=target/debug/doppel.exe).
Run after `cargo build --release`: python scripts/watch_control.py"""
import atexit, ctypes, json, os, re, shutil, subprocess, sys, tempfile, time, winreg
from ctypes import wintypes as w

# The test's own session only. The doppel mcp it starts and the doppel watch it opens find sessions under
# %LOCALAPPDATA%\doppeldesk; with another session there (an agent of yours at work, measured 2026-11-29) the watch
# window showed that one, which changed more, and the test's ctrl+] and keys took control of it. Both get a folder
# of their own instead, gone when the test ends.
os.environ["LOCALAPPDATA"] = tempfile.mkdtemp(prefix="doppel-wc-")
atexit.register(shutil.rmtree, os.environ["LOCALAPPDATA"], True)

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_sandbox import DOPPEL, Client  # noqa: E402
from mcp_tools import FORM, form, wait  # noqa: E402

u = ctypes.windll.user32
k32 = ctypes.windll.kernel32
ctypes.windll.shcore.SetProcessDpiAwareness(2)
WM_KEYDOWN, WM_KEYUP, WM_CHAR, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_IME_CHAR, WM_IME_COMPOSITION = 0x100, 0x101, 0x102, 0x201, 0x202, 0x286, 0x10F
WM_IME_STARTCOMPOSITION, WM_IME_ENDCOMPOSITION = 0x10D, 0x10E
# What the IME commits, one piece per WM_IME_COMPOSITION that says it carries a result (a debug build's hook).
os.environ["DOPPEL_TEST_COMMITTED"] = "한|글자"
with open(DOPPEL, "rb") as f:
    COMMITS = b"DOPPEL_TEST_COMMITTED" in f.read()
results = []


def check(name, ok, detail=""):
    results.append(bool(ok))
    print("%-4s %s %s" % ("ok" if ok else "FAIL", name, detail), flush=True)


def find_watch(pid):
    out = []
    def cb(h, _):
        p = w.DWORD(); u.GetWindowThreadProcessId(h, ctypes.byref(p))
        name = ctypes.create_unicode_buffer(64); u.GetClassNameW(h, name, 64)
        if p.value == pid and name.value == "DoppeldeskWatch":
            out.append(h)
        return True
    u.EnumWindows(ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)(cb), 0)
    return out[0] if out else None


def start_watch(flags=0):
    """Start doppel watch with nothing of it on the person's screen: its window begins hidden (what its first
    ShowWindow does), is moved beside the screens, and is shown only there, without taking the focus. Its
    buttons are pressed with posted messages all the same. Returns the process and the window."""
    si = subprocess.STARTUPINFO()
    si.dwFlags, si.wShowWindow = subprocess.STARTF_USESHOWWINDOW, 0  # SW_HIDE
    p = subprocess.Popen([DOPPEL, "watch"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, startupinfo=si, creationflags=flags)
    h = wait(lambda: find_watch(p.pid), 10)
    u.SetWindowPos(h, None, -6000, 200, 0, 0, 0x0001 | 0x0004 | 0x0010)  # not sized, not raised, not activated
    for _ in range(12):  # its own first ShowWindow may come after this one, and hide it again
        if not u.IsWindowVisible(h):
            u.ShowWindow(h, 4)  # SW_SHOWNOACTIVATE
        time.sleep(0.05)
    return p, h


def setting(name):
    """A value of doppel watch's settings in the registry (None: not there)."""
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Software\doppeldesk") as key:
            return winreg.QueryValueEx(key, name)
    except OSError:
        return None


def put_back(saved):
    """The person's own settings as they were before the test changed them."""
    with winreg.CreateKey(winreg.HKEY_CURRENT_USER, r"Software\doppeldesk") as key:
        for name, was in saved.items():
            if was is not None:
                winreg.SetValueEx(key, name, 0, was[1], was[0])
            else:
                try:
                    winreg.DeleteValue(key, name)
                except OSError:
                    pass


def with_ctrl(h, fn):
    """Run fn with ctrl down in the watch window thread's keyboard state only (no real input)."""
    tid = u.GetWindowThreadProcessId(h, None)
    me = k32.GetCurrentThreadId()
    u.AttachThreadInput(me, tid, True)
    try:
        state = (ctypes.c_ubyte * 256)(); u.GetKeyboardState(state)
        saved = bytes(state)
        state[0x11] |= 0x80; state[0xA2] |= 0x80
        u.SetKeyboardState(state)
        fn()
        time.sleep(0.3)  # let the window read the state while handling the messages
        u.SetKeyboardState((ctypes.c_ubyte * 256)(*saved))
    finally:
        u.AttachThreadInput(me, tid, False)


def key(h, vk):
    u.PostMessageW(h, WM_KEYDOWN, vk, 1); u.PostMessageW(h, WM_KEYUP, vk, 0xC0000001)


def held(h, vk):
    """A key held down: pressed, repeated once by the keyboard (lParam bit 30: it was down already), released. Once:
    a viewer that took every repeat as a press would end with control handed back."""
    u.PostMessageW(h, WM_KEYDOWN, vk, 1); u.PostMessageW(h, WM_KEYDOWN, vk, 0x40000001)
    u.PostMessageW(h, WM_KEYUP, vk, 0xC0000001)


def dip(h, v):
    """A length of a 96 DPI screen in the watch window's pixels, as the window rounds it."""
    return int(v * u.GetDpiForWindow(h) / 96 + 0.5)


def body(h):
    """The picture's part of the watch window (left, top, right, bottom): its client area under the header, over
    the status line, and left of the log (290 wide, in a window 760 wide or more), as `watch_look::layout`."""
    r = w.RECT(); u.GetClientRect(h, ctypes.byref(r))
    return 0, dip(h, 44), r.right - (dip(h, 290) if r.right >= dip(h, 760) else 0), r.bottom - dip(h, 34)


def switch(h, follow):
    """The middle of a side of the camera's switch in the header (`watch_look::header`): "follow", or "all"; and
    how wide the switch is (while the camera is not held still)."""
    r = w.RECT(); u.GetClientRect(h, ctypes.byref(r))
    edge = max(int(u.GetDpiForWindow(h) / 96), 1) + dip(h, 2)
    right = r.right - dip(h, 12) - dip(h, 32) - dip(h, 6) - edge  # left of the button of the settings
    x = right - dip(h, 59) - dip(h, 2) - dip(h, 82) // 2 if follow else right - dip(h, 59) // 2
    return (x, dip(h, 22)), 2 * edge + dip(h, 82) + dip(h, 2) + dip(h, 59)


def press(h, x, y):
    u.PostMessageW(h, WM_LBUTTONDOWN, 1, lparam(x, y)); u.PostMessageW(h, WM_LBUTTONUP, 0, lparam(x, y))


def done_point(h):
    """The middle of the "done" button in the bar that shows while the agent asks (`watch_look::ask_rects`)."""
    left, top, right, _ = body(h)
    bar = min(dip(h, 560), max(right - left - 2 * dip(h, 12), 0))
    inset = (dip(h, 38) - dip(h, 26)) // 2
    return (left + right - bar) // 2 + bar - inset - min(dip(h, 76), bar) // 2, top + dip(h, 24) + inset + dip(h, 26) // 2


def window_point(h, mb, ax, ay, part=None):
    """Agent desktop pixel -> watch window client pixel, as the window lays out the picture: in the middle of
    its room, the body less the margin round the picture. `part`: the part of the desktop (x, y, w, h) the
    camera shows there, when not all of it."""
    for _ in range(50):  # the guest replaces the file with each picture: it may be gone or half there for a moment
        try:
            live = json.load(open(os.path.join(mb, "live-jpeg.json")))
            break
        except (OSError, ValueError):
            time.sleep(0.01)
    left, top, right, bottom = body(h)
    pad = dip(h, 15)
    aw, ah = right - left - 2 * pad, bottom - top - 2 * pad
    k = min(aw / live["screen_width"], ah / live["screen_height"])  # the picture's place has the desktop's shape
    pw, ph = int(live["screen_width"] * k), int(live["screen_height"] * k)
    x0, y0 = left + pad + (aw - pw) // 2, top + pad + (ah - ph) // 2
    if part:
        return x0 + int((ax - part[0]) * pw / part[2]), y0 + int((ay - part[1]) * ph / part[3])
    return x0 + int(ax * pw / live["screen_width"]), y0 + int(ay * ph / live["screen_height"])


def lparam(x, y):
    return (y << 16) | (x & 0xFFFF)


EDGE = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"
PW_FORM = r"""Add-Type -AssemblyName System.Windows.Forms
$f = New-Object Windows.Forms.Form; $f.Text = 'pw form'; $f.Width = 400; $f.Height = 220
$f.StartPosition = 'Manual'; $f.Location = New-Object Drawing.Point(1000, 500)
$y = 10
foreach ($kind in 'plain', 'password', 'readonly') {
  $t = New-Object Windows.Forms.TextBox; $t.Left = 10; $t.Top = $y; $t.Width = 300; $y += 40
  if ($kind -eq 'password') { $t.UseSystemPasswordChar = $true }
  if ($kind -eq 'readonly') { $t.ReadOnly = $true }
  $f.Controls.Add($t) }
[void]$f.ShowDialog()"""
# A window that writes down where it is each time it is moved or sized, and each press and release in it.
PULL_FORM = r"""Add-Type -AssemblyName System.Windows.Forms
$f = New-Object Windows.Forms.Form; $f.Text = 'dd pull'; $f.StartPosition = 'Manual'
$f.Location = New-Object Drawing.Point(60, 60); $f.Size = New-Object Drawing.Size(600, 400)
$f.MinimumSize = New-Object Drawing.Size(320, 240)
$log = '%s'
$say = { param($what, $a, $b, $c, $d) [IO.File]::AppendAllText($log, "$what $a $b $c $d`n") }
$at = { & $say at $f.Left $f.Top $f.Width $f.Height }
$f.Add_Move($at); $f.Add_Resize($at); $f.Add_Shown($at)
$f.Add_MouseDown({ & $say down $_.X $_.Y 0 0 }); $f.Add_MouseUp({ & $say up $_.X $_.Y 0 0 })
[void]$f.ShowDialog()"""

c = Client("watch-control")
watch = None
SETTINGS = {name: setting(name) for name in ("WatchCamera", "WatchBackdrop")}
try:
    # The camera's switch stands in the header only while the camera is turned on: on for this test, whatever
    # the person has (their own value is put back at the end).
    with winreg.CreateKey(winreg.HKEY_CURRENT_USER, r"Software\doppeldesk") as reg:
        winreg.SetValueEx(reg, "WatchCamera", 0, winreg.REG_DWORD, 1)
    c.call("session_start", backend="hidden")
    c.call("launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command", FORM])
    fw = wait(lambda: form(c), 30)[0]
    mb = os.path.join(os.environ["LOCALAPPDATA"], "doppeldesk", "hidden", str(c.p.pid), "mailbox")
    for i in range(3):  # slots grown past one heartbeat (the guest could do that) must not be used
        open(os.path.join(mb, "view-jpeg-slot%d.json" % i), "ab").write(b"x")
    watch, h = start_watch()
    wait(lambda: os.path.exists(os.path.join(mb, "live-jpeg.json")) and json.load(open(os.path.join(mb, "live-jpeg.json"))).get("jpeg") or None, 10)
    time.sleep(1)
    # The camera would go in on what the agent does: the places below are those of a picture of the whole desktop.
    press(h, *switch(h, False)[0])
    time.sleep(0.8)

    # The window beats in a slot made before boot (a sandbox guest sees a file the host creates ~20 s late), not in a
    # file of its own. Exactly one slot beats (no other doppel watch sees this test's session: see LOCALAPPDATA above).
    slot = lambda i: json.loads(open(os.path.join(mb, "view-jpeg-slot%d.json" % i), "rb").read(256).decode().strip() or "{}")
    b0 = [slot(i) for i in range(4)]; time.sleep(1.5); b1 = [slot(i) for i in range(4)]
    beating = [i for i in range(4) if b1[i].get("viewer") and b1[i].get("beat", 0) > b0[i].get("beat", 0)]
    own = [n for n in os.listdir(mb) if re.fullmatch(r"view-jpeg-[0-9a-f]{16}\.json", n)]
    check("the window beats in the one usable slot made before boot, no file of its own", beating == [3] and not own, "slots %s, own %s" % (beating, own))

    # Without control, a click on the picture does nothing on the agent desktop.
    tree = c.call("ui_tree", window="doppel")[0]["content"][0]["text"]
    import re
    bx, by, bw, bh = map(int, re.search(r'Button "Done".*\[(-?\d+),(-?\d+),(\d+),(\d+)\]', tree).groups())
    px, py = window_point(h, mb, bx + bw // 2, by + bh // 2)
    u.PostMessageW(h, WM_LBUTTONDOWN, 1, lparam(px, py)); u.PostMessageW(h, WM_LBUTTONUP, 0, lparam(px, py))
    time.sleep(1)
    check("watching only: a click does not reach the agent desktop", form(c) and "doppel typing test" in form(c)[0]["title"])

    # The camera: following, it goes in on the window the agent clicks in, and asks the guest for that part only;
    # showing all, it asks for the whole desktop again.
    ex, ey, ew, eh = map(int, re.search(r'Edit .*\[(-?\d+),(-?\d+),(\d+),(\d+)\]', tree).groups())
    press(h, *switch(h, True)[0])
    time.sleep(0.3)
    clicked = time.time()
    c.call("click", x=ex + ew // 2, y=ey + eh // 2)
    part = wait(lambda: slot(3).get("crop"), 3)
    press(h, *switch(h, False)[0])
    # By the press: soon after it, and before the camera would have gone back out by itself (4 s after the click).
    whole = wait(lambda: "crop" not in slot(3) or None, 1.5)
    took = time.time() - clicked
    check("following, the window asks for the part the agent works in; showing all, for the whole desktop", part and whole and took < 3.5, "part %s, whole %s, %.1f s after the click" % (part, bool(whole), took))
    time.sleep(0.8)

    # The settings sheet under the header's "..." button (`watch_look::sheet_rects`): the backdrop that is pressed
    # is chosen and kept, and so is whether the camera follows. (Never the tile that asks for a file, nor the
    # plain colour twice: those open a dialog of Windows on the person's screen.)
    cr = w.RECT(); u.GetClientRect(h, ctypes.byref(cr))
    more = cr.right - dip(h, 12) - dip(h, 16), dip(h, 22)
    sheet = cr.right - dip(h, 12) - dip(h, 340), dip(h, 43)
    tile = lambda i: (sheet[0] + dip(h, 17 + 78 * (i % 4) + 36), sheet[1] + dip(h, 181.5 + 51 * (i // 4) + 22))
    camera = sheet[0] + dip(h, 170), sheet[1] + dip(h, 70)
    kept = lambda name: (setting(name) or [None])[0]
    press(h, *more)
    time.sleep(0.4)
    press(h, *tile(7)); none = wait(lambda: kept("WatchBackdrop") == "none" or None, 3)
    press(h, *tile(6)); plain = wait(lambda: str(kept("WatchBackdrop")).startswith("color:#") or None, 3)
    press(h, *tile(0)); auto = wait(lambda: kept("WatchBackdrop") == "auto" or None, 3)
    check("the settings sheet: the backdrop that is pressed is chosen and kept", none and plain and auto, "none %s, colour %s, auto %s" % (bool(none), bool(plain), bool(auto)))
    press(h, *camera); off = wait(lambda: kept("WatchCamera") == 0 or None, 3)
    c.call("click", x=ex + ew // 2, y=ey + eh // 2)
    time.sleep(1.5)
    still = "crop" not in slot(3)
    press(h, *camera); on = wait(lambda: kept("WatchCamera") == 1 or None, 3)
    check("the settings sheet: a camera that is turned off goes in on nothing", off and still and on, "off %s, whole desktop asked %s, on %s" % (bool(off), still, bool(on)))
    # A press outside the sheet closes it and is nothing else; Esc closes it too. After either, a press where
    # a tile was chooses nothing.
    left, _, _, bottom = body(h)
    press(h, left + dip(h, 40), bottom - dip(h, 40))
    time.sleep(0.3)
    press(h, *tile(7))
    time.sleep(0.5)
    outside = kept("WatchBackdrop") == "auto"
    press(h, *more)
    time.sleep(0.3)
    key(h, 0x1B)
    time.sleep(0.3)
    press(h, *tile(7))
    time.sleep(0.5)
    check("the settings sheet is closed by a press outside it and by Esc", outside and kept("WatchBackdrop") == "auto", "after a press outside %s, after Esc %s" % (outside, kept("WatchBackdrop")))
    press(h, *switch(h, False)[0])  # the camera, turned on again, follows: all of the desktop for what comes
    time.sleep(0.8)

    def titles():
        r = c.call("list_windows")[0]
        return [] if r.get("isError") else [x["title"] for x in json.loads(r["content"][0]["text"])]

    # In control the agent is stopped (it cannot even look): what the person did is checked after the hand-back.
    # ctrl+], held down: its repeat does not hand control back at once (if it did, the click below would not reach
    # the agent desktop, and the next ctrl+] would take control again instead of handing it back)
    with_ctrl(h, lambda: held(h, 0xDD))
    u.PostMessageW(h, WM_LBUTTONDOWN, 1, lparam(px, py)); u.PostMessageW(h, WM_LBUTTONUP, 0, lparam(px, py))
    time.sleep(1.5)
    r = c.call("list_windows")[0]
    check("in control the agent is refused", r.get("isError") and "the person has control" in r["content"][0]["text"])
    with_ctrl(h, lambda: key(h, 0xDD))  # hand back
    clicked = wait(lambda: any("done clicked" in t for t in titles()) or None, 5)
    check("ctrl+] (held down: one press) then a click on the picture clicks the agent's button", clicked)
    r = c.call("hand_off")[0]
    note = " ".join(x["text"] for x in r["content"])
    check("ctrl+] again hands back, and the agent is told what changed", "the person had control" in note and "done clicked" in note, note[:160])

    # The header's button does what ctrl+] does. It stands left of the camera's switch, in the middle of the header
    # (40 from its right end: on the button also while it is wider, the switch having a lock in it).
    cr = w.RECT(); u.GetClientRect(h, ctypes.byref(cr))
    hx, hy = cr.right - dip(h, 12) - dip(h, 32) - dip(h, 6) - switch(h, False)[1] - dip(h, 6) - dip(h, 40), dip(h, 22)
    u.PostMessageW(h, WM_LBUTTONDOWN, 1, lparam(hx, hy)); u.PostMessageW(h, WM_LBUTTONUP, 0, lparam(hx, hy))
    time.sleep(1.0)
    r = c.call("list_windows")[0]
    held = r.get("isError") and "the person has control" in r["content"][0]["text"]
    # With the settings sheet open, a press on the header's button only closes the sheet: control stays.
    press(h, *more)
    time.sleep(0.5)
    u.PostMessageW(h, WM_LBUTTONDOWN, 1, lparam(hx, hy)); u.PostMessageW(h, WM_LBUTTONUP, 0, lparam(hx, hy))
    time.sleep(1.0)
    r = c.call("list_windows")[0]
    stays = r.get("isError") and "the person has control" in r["content"][0]["text"]
    u.PostMessageW(h, WM_LBUTTONDOWN, 1, lparam(hx, hy)); u.PostMessageW(h, WM_LBUTTONUP, 0, lparam(hx, hy))
    back = wait(lambda: not c.call("list_windows")[0].get("isError") or None, 5)
    c.call("hand_off")
    check("the header's button takes control and hands it back, as ctrl+] does", held and back, "held %s, back %s" % (bool(held), bool(back)))
    check("a press beside the open settings sheet only closes it: the button under it is not pressed", stays)

    with_ctrl(h, lambda: key(h, 0xDD))
    ex, ey = window_point(h, mb, fw["x"] + fw["w"] // 2, fw["y"] + fw["h"] // 2)
    u.PostMessageW(h, WM_LBUTTONDOWN, 1, lparam(ex, ey)); u.PostMessageW(h, WM_LBUTTONUP, 0, lparam(ex, ey))
    time.sleep(0.5)
    for ch in "zqxj ":
        u.PostMessageW(h, WM_CHAR, ord(ch), 1)
    # A syllable the IME composed and committed with the Enter that made it commit (its message comes first, the key
    # behind it), then two characters committed alone, with no composition: the agent desktop gets them in that
    # order. A WM_IME_CHAR is never typed (what the IME commits came with its message already).
    u.PostMessageW(h, WM_IME_STARTCOMPOSITION, 0, 0)
    u.PostMessageW(h, WM_IME_COMPOSITION, 0, 0x800)
    u.PostMessageW(h, WM_IME_ENDCOMPOSITION, 0, 0); key(h, 0x0D)
    u.PostMessageW(h, WM_IME_CHAR, ord("뭐"), 1)
    u.PostMessageW(h, WM_IME_COMPOSITION, 0, 0x800)
    time.sleep(0.5)
    with_ctrl(h, lambda: key(h, 0x53))  # ctrl+s: the form saves and retitles itself
    time.sleep(1.5)
    # What the person typed is theirs (it may be a password): no file of the mailbox keeps it, neither the notes
    # for the viewers' status lines nor the input file once the guest has read it.
    kept = []
    for name in os.listdir(mb):
        if name.endswith(".json"):
            try:
                raw = open(os.path.join(mb, name), "rb").read().decode("utf-8", "replace")
            except OSError:
                continue
            # Any piece of it: what is typed goes out as it is typed, in several batches, so the whole text need not
            # be in one file. (The text is made of pieces nothing else in the mailbox has.)
            pieces = ["zqx", "qxj", "xj ", "\ud55c", "\uae00", "\\ud55c", "\\uae00", '"ctrl+s"']
            if any(piece in raw for piece in pieces):
                kept.append(name)
    check("what the person typed is in no file of the mailbox", not kept, str(kept))
    with_ctrl(h, lambda: key(h, 0xDD))  # back to watching
    saved = wait(lambda: "saved" in titles() or None, 5)
    typed = c.call("ui_tree", window="saved")[0]["content"][0]["text"] if saved else ""
    if not COMMITS:
        print("     (a release build: what the IME commits is not checked, it has no test hook)", flush=True)
    value = 'value="zqxj 한\\r\\n글자"' if COMMITS else 'value="zqxj \\r\\n"'
    check("typed characters, what the IME committed before the Enter that made it commit (no WM_IME_CHAR), and ctrl+s go to the agent desktop", saved and value in typed, typed.splitlines()[1][:80] if typed else "")

    u.PostMessageW(h, WM_CHAR, ord("Z"), 1)
    time.sleep(0.8)
    after = c.call("ui_tree", window="saved")[0]["content"][0]["text"]
    box = re.search(r'value="([^"]*)"', after)
    check("ctrl+] again: back to watching, keys stay here", box and "Z" not in box.group(1), box.group(1)[-20:] if box else after[:80])

    # set_value while a viewer watches: no value is in a file of the mailbox, of a plain box, a password box, or one
    # a read-only box refused (the viewers are told which box was set, never what it was set to).
    c.call("launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command", PW_FORM])
    wait(lambda: any("pw form" in t for t in titles()) or None, 30)
    tree = c.call("ui_tree", window="pw form")[0]["content"][0]["text"]
    refs = re.findall(r'(@\d+\.\d+) Edit ', tree)
    told = {}
    for ref, value in zip(refs, ("plain-value-1", "hunter2-secret", "refused-value-3")):
        r = c.call("set_value", ref=ref, value=value)[0]
        time.sleep(0.8)
        told[value] = (r.get("isError"), [n for n in os.listdir(mb) if n.endswith(".json") and value in open(os.path.join(mb, n), "rb").read().decode("utf-8", "replace")])
    live = open(os.path.join(mb, "live-jpeg.json"), "rb").read().decode("utf-8", "replace")
    check("set_value: three boxes found (plain, password, read-only)", len(refs) == 3, tree[:200])
    check("set_value: a plain box's value is in no file either", told.get("plain-value-1") and not told["plain-value-1"][0] and not told["plain-value-1"][1], str(told.get("plain-value-1")))
    check("set_value: a password box's value is in no file", told.get("hunter2-secret") and not told["hunter2-secret"][0] and not told["hunter2-secret"][1], str(told.get("hunter2-secret")))
    check("set_value: a value that was refused is in no file", told.get("refused-value-3") and told["refused-value-3"][0] and not told["refused-value-3"][1], str(told.get("refused-value-3")))
    # What the agent types is told to the viewers as typing, never as what was typed: first that it was told at
    # all (else finding nothing would prove nothing), then that the text is in no file, nor in any frame's meta
    # read meanwhile (each is replaced by the next).
    seen = []
    def told_action():
        for _ in range(50):  # replaced with each picture: gone or half there for a moment
            try:
                raw = open(os.path.join(mb, "live-jpeg.json"), "rb").read().decode("utf-8", "replace")
                seen.append(raw)
                return json.loads(raw).get("action") or {}
            except (OSError, ValueError):
                time.sleep(0.01)
        return {}
    c.call("click", ref=refs[0])
    before = told_action().get("n", 0)
    # The request on a thread of its own: the meta is read all the while it runs, not only after it returned.
    import threading
    reply = []
    typer = threading.Thread(target=lambda: reply.append(c.call("type_text", text="agent-typed-7")[0]))
    typer.start()
    typing = wait(lambda: (lambda a: a if a.get("kind") == "type" and a.get("n", 0) > before else None)(told_action()), 5, 0.02)
    check("type_text: the viewers are told that the agent typed", typing, str(told_action()))
    while typer.is_alive():
        told_action()
        time.sleep(0.02)
    until = time.time() + 0.8  # and for a while after it returned
    while time.time() < until:
        told_action()
        time.sleep(0.02)
    typer.join()
    r = reply[0] if reply else {"isError": True, "content": [{"text": "no reply"}]}
    typed_in = [n for n in os.listdir(mb) if n.endswith(".json") and "agent-typed-7" in open(os.path.join(mb, n), "rb").read().decode("utf-8", "replace")]
    typed_in += ["live-jpeg.json as read %d times" % len(seen)] if any("agent-typed-7" in t for t in seen) else []
    check("type_text: what the agent typed is in no file", not r.get("isError") and not typed_in, "%s %s" % (r["content"][0]["text"][:60], typed_in))
    c.call("window", action="close", window="pw form")
    # The same in a browser page: neither value is in a file, and both are set.
    import tempfile
    work = tempfile.mkdtemp(prefix="doppel-watch-")
    page = os.path.join(work, "pw.html")
    open(page, "w", encoding="utf-8").write('<!doctype html><title>pw page</title><input aria-label="plain box"><input type=password aria-label="secret box">')
    c.call("launch", command=EDGE, args=["--inprivate", "--user-data-dir=" + os.path.join(work, "edge"), "--no-first-run", "--no-default-browser-check", "--window-size=700,400", "file:///" + page.replace("\\", "/")])
    wait(lambda: any("pw page" in t for t in titles()) or None, 30)
    def box(name):
        m = re.search(r'(@\d+\.\d+) Edit "%s"' % name, c.call("ui_tree", window="pw page")[0]["content"][0]["text"])
        return m and m.group(1)
    wait(lambda: box("secret box"), 15)
    web = {}
    for name, value in (("plain box", "web-plain-4"), ("secret box", "web-secret-5")):
        r = c.call("set_value", ref=box(name), value=value)[0]
        time.sleep(0.8)
        web[value] = (r.get("isError"), [n for n in os.listdir(mb) if n.endswith(".json") and value in open(os.path.join(mb, n), "rb").read().decode("utf-8", "replace")])
    check("set_value in a browser: a plain input's value is in no file", not web["web-plain-4"][0] and not web["web-plain-4"][1], str(web["web-plain-4"]))
    check("set_value in a browser: a password input's value is in no file", not web["web-secret-5"][0] and not web["web-secret-5"][1], str(web["web-secret-5"]))
    c.call("window", action="close", window="pw page")

    # A person's double click, a touchpad's small wheel steps and an emoji, through the window into a browser page
    # that says in its title what it got.
    page = os.path.join(work, "in.html")
    open(page, "w", encoding="utf-8").write("""<!doctype html><title>in page</title><body style="margin:20px;height:4000px">
<p id=t style="font:40px monospace;margin:0">alpha beta gamma</p><input id=i aria-label="type here" style="font:30px monospace;width:500px">
<script>let s='', y=0, v=''; const say=()=>document.title='in page sel['+s+'] y'+y+' v['+v+']';
t.addEventListener('mouseup',e=>setTimeout(()=>{s=getSelection().toString().trim()+'|clicks'+e.detail;say()},80));
addEventListener('scroll',()=>{y=Math.round(scrollY);say()}); i.addEventListener('input',()=>{v=i.value;say()});</script>""")
    c.call("launch", command=EDGE, args=["--inprivate", "--user-data-dir=" + os.path.join(work, "edge"), "--no-first-run", "--no-default-browser-check", "--window-size=900,600", "file:///" + page.replace("\\", "/")])
    wait(lambda: any("in page" in t for t in titles()) or None, 30)
    def rect(pattern):
        m = re.search(pattern + r'.*\[(-?\d+),(-?\d+),(\d+),(\d+)\]', c.call("ui_tree", window="in page")[0]["content"][0]["text"])
        return m and tuple(map(int, m.groups()))
    text = wait(lambda: rect(r'Text "alpha beta gamma"'), 15)
    box = rect(r'Edit "type here"')
    check("the page for the input cases is read", text and box, "%s %s" % (text, box))
    title = lambda: next((t for t in titles() if "in page" in t), "")
    with_ctrl(h, lambda: key(h, 0xDD))
    time.sleep(1.2)
    # A double click as Windows delivers it: down, up, double-click, up. The middle of the line is in "beta".
    wx, wy = window_point(h, mb, text[0] + text[2] // 2, text[1] + text[3] // 2)
    for msg in (WM_LBUTTONDOWN, WM_LBUTTONUP, 0x203, WM_LBUTTONUP):
        u.PostMessageW(h, msg, 1 if msg != WM_LBUTTONUP else 0, lparam(wx, wy)); time.sleep(0.05)
    time.sleep(1.0)
    # Click the box, then an emoji as WM_CHAR brings it: two UTF-16 units.
    bx, by = window_point(h, mb, box[0] + box[2] // 2, box[1] + box[3] // 2)
    u.PostMessageW(h, WM_LBUTTONDOWN, 1, lparam(bx, by)); u.PostMessageW(h, WM_LBUTTONUP, 0, lparam(bx, by))
    time.sleep(0.6)
    for unit in "a\U0001F600b".encode("utf-16-le").hex(" ", 2).split():
        u.PostMessageW(h, WM_CHAR, int(unit[2:] + unit[:2], 16), 1); time.sleep(0.03)
    time.sleep(1.0)
    # Four wheel steps of a quarter notch each (a precision touchpad), over the page (last: it moves the page). WM_MOUSEWHEEL has screen points.
    pt = w.POINT(wx, wy + 200); u.ClientToScreen(h, ctypes.byref(pt))
    for _ in range(4):
        u.PostMessageW(h, 0x20A, (-30 & 0xFFFF) << 16, lparam(pt.x & 0xFFFF, pt.y)); time.sleep(0.05)
    time.sleep(1.0)
    with_ctrl(h, lambda: key(h, 0xDD))
    time.sleep(1.0)
    c.call("hand_off")
    got = title()
    check("a double click selects the word, not the line (three clicks)", "sel[beta|clicks2]" in got, got[:80])
    check("small wheel steps add up to a scroll", re.search(r" y([1-9]\d*) ", got), got[:80])
    check("an emoji typed as two units arrives whole", "v[a\U0001F600b]" in got, got[:80])
    c.call("window", action="close", window="in page")

    # A window dragged by its title bar or border follows the pointer while the drag is made, not in one jump at
    # the release (said in the second test together, 2026-11-28). The window writes down each place it is put
    # in, in its own pixels (it is drawn scaled: `k` screen pixels to one of its own).
    log = os.path.join(work, "pull.log")
    c.call("launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command", PULL_FORM % log])
    rect_of = lambda: next((x for x in json.loads(c.call("list_windows")[0]["content"][0]["text"]) if x["title"] == "dd pull"), None)
    wait(rect_of, 30)
    c.call("window", action="front", window="dd pull")
    time.sleep(0.5)
    pw = rect_of()
    said = lambda kind: [tuple(map(int, l.split()[1:])) for l in open(log).read().splitlines() if l.split()[:1] == [kind]]
    k = pw["w"] / said("at")[-1][2]

    def pull(a, d, steps=10):
        """A person's drag on the agent desktop from a by d, as the window gets it: a press, moves with the
        button down, a rest, the release. How many places the dragged window had been put in before the release."""
        x, y = window_point(h, mb, *a)
        before = len(said("at"))
        u.PostMessageW(h, WM_LBUTTONDOWN, 1, lparam(x, y))
        for i in range(1, steps + 1):
            x, y = window_point(h, mb, a[0] + d[0] * i // steps, a[1] + d[1] * i // steps)
            u.PostMessageW(h, 0x200, 1, lparam(x, y)); time.sleep(0.06)  # WM_MOUSEMOVE, MK_LBUTTON
        time.sleep(0.6)
        held = len(set(said("at")[before:]))
        u.PostMessageW(h, WM_LBUTTONUP, 0, lparam(x, y))
        time.sleep(0.6)
        return held

    near = lambda got, want: all(abs(g - w) <= 6 for g, w in zip(got, want))
    x0, y0, w0, h0 = said("at")[-1]
    with_ctrl(h, lambda: key(h, 0xDD))
    time.sleep(1.2)

    def under(ax, ay):
        """The pointer rests over a point of the agent desktop, no button held: what the guest says is there
        (`ControlAck::over`), for the pointer's shape (10 to 17: a border or corner, sizing arrows)."""
        x, y = window_point(h, mb, ax, ay)
        # The window tells the guest the agent pixel its own pixel shows: as far off as one of its pixels is wide.
        off = 1000 // max(window_point(h, mb, ax + 1000, ay)[0] - x, 1) + 2
        u.PostMessageW(h, 0x200, 0, lparam(x, y))

        def told():
            try:
                over = json.load(open(os.path.join(mb, "ctl-ack.json"))).get("over")
            except (OSError, ValueError):
                return None
            return over["part"] if over and abs(over["at"][0] - ax) <= off and abs(over["at"][1] - ay) <= off else None
        return wait(told, 3, step=0.02)

    right, low = pw["x"] + pw["w"] - 3, pw["y"] + pw["h"] - 3
    parts = [under(right, pw["y"] + pw["h"] // 2), under(pw["x"] + pw["w"] // 3, pw["y"] + 20), under(pw["x"] + pw["w"] // 2, pw["y"] + pw["h"] // 2), under(right, low), under(pw["x"] + pw["w"] // 2, low)]
    check("the guest tells what is under the pointer: right border, title bar, inside, corner, bottom border", parts == [11, 2, 1, 17, 15], str(parts))
    held = pull((pw["x"] + pw["w"] // 3, pw["y"] + 20), (200, 120))
    x1, y1, w1, h1 = at1 = said("at")[-1]
    check("a window dragged by its title bar follows while the button is held", held >= 3 and near(at1, (x0 + 200 / k, y0 + 120 / k, w0, h0)),
          "%d places before the release, then %s (was %s)" % (held, at1, (x0, y0, w0, h0)))
    held = pull((pw["x"] + 200 + pw["w"] - 3, pw["y"] + 120 + pw["h"] // 2), (80, 0))
    x2, y2, w2, h2 = at2 = said("at")[-1]
    check("... and one dragged by its right border is sized while the button is held", held >= 3 and near(at2, (x1, y1, w1 + 80 / k, h1)), "%d sizes before the release, then %s" % (held, at2))
    # By its left border past the least it can be: it stops there, and its right edge stays where it was.
    pull((pw["x"] + 200 + 3, pw["y"] + 120 + pw["h"] // 2), (600, 0))
    x3, y3, w3, h3 = at3 = said("at")[-1]
    check("... and one sized past its least width stops there, its other edge in place", w3 == 320 and abs(x3 + w3 - x2 - w2) <= 2 and (y3, h3) == (y2, h2), "%s after %s" % (at3, at2))
    # A drag that begins inside a window is made when it ends, as before: one press, one release, the window stays.
    presses = len(said("down"))
    cx, cy = round(x3 * k) + 100, round(y3 * k) + 250
    pull((cx, cy), (150, 80))
    down, up = said("down")[presses:], said("up")
    check("... and a drag inside a window is a press there and a release where it ends, the window in place",
          len(down) == 1 and up and near((up[-1][0] - down[0][0], up[-1][1] - down[0][1]), (150 / k, 80 / k)) and said("at")[-1] == at3,
          "down %s up %s, window %s" % (down, up[-1:], said("at")[-1]))
    with_ctrl(h, lambda: key(h, 0xDD))
    time.sleep(1.0)
    c.call("hand_off")
    now = rect_of()
    check("... and the agent finds the window where the person left it", now and near((now["x"], now["y"], now["w"], now["h"]), [round(v * k) for v in at3]), str(now))
    # Maximized, and pulled by its title bar: it comes off at the size it had, under the pointer, and follows.
    c.call("window", action="maximize", window="dd pull")
    big = wait(lambda: (lambda r: r if r and r["w"] > now["w"] + 200 else None)(rect_of()), 5)
    taken = time.time()
    with_ctrl(h, lambda: key(h, 0xDD))
    time.sleep(1.2)
    # In the middle of the title bar, where the note that says where the input goes lies over the picture's top
    # for a while (`watch_look::info_bar`: 37 high, 24 under the top of the picture's part, as wide as its
    # words): a press on the note is on the picture under it. The press is made on the note, on the row of the
    # title bar that is under it (none, when the window is so sized that the note is above the picture).
    grab_x = big["x"] + big["w"] // 2 if big else 240
    left, top, right, _ = body(h)
    under = lambda p: abs(p[0] - (left + right) // 2) < dip(h, 60) and top + dip(h, 24) <= p[1] < top + dip(h, 24 + 37)
    grab_y = next((y for y in range(4, 30) if under(window_point(h, mb, grab_x, y))), None)
    # The note stays 4 s from when the control is confirmed, which is after it was asked for: the press is made
    # while it is certainly there.
    in_time = time.time() - taken < 3.0
    held = pull((grab_x, grab_y or 12), (150, 200))
    at4 = said("at")[-1]
    want_x = (grab_x + 150 - (grab_x - (big["x"] if big else 0)) * now["w"] / (big["w"] if big else 1)) / k
    want_y = 200 / k
    check("a maximized window pulled by its title bar, under the note, comes off at the size it had and follows",
          bool(big) and grab_y is not None and in_time and held >= 3 and (at4[2], at4[3]) == (w3, h3) and abs(at4[0] - want_x) <= 8 and abs(at4[1] - want_y) <= 8,
          "%d places before the release, then %s (maximized %s, wanted x %d, pressed on the note at row %s, in time %s)" % (held, at4, big, want_x, grab_y, in_time))
    with_ctrl(h, lambda: key(h, 0xDD))
    time.sleep(1.0)
    c.call("hand_off")
    now = rect_of()
    # Zoomed in: the agent clicks in the window and the camera goes in on it; in control the camera is held
    # there, and what the person presses is what is under the pointer in the zoomed picture. The window writes
    # down both presses: they are as far apart as the two points on the agent desktop.
    press(h, *switch(h, True)[0])
    time.sleep(0.3)
    presses = len(said("down"))
    ax, ay = now["x"] + now["w"] // 2, now["y"] + now["h"] // 2
    c.call("click", x=ax, y=ay)
    part = wait(lambda: slot(3).get("crop"), 4)
    with_ctrl(h, lambda: key(h, 0xDD))
    time.sleep(1.2)
    if part:
        press(h, *window_point(h, mb, ax - 60, ay + 80, part))
    time.sleep(0.8)
    with_ctrl(h, lambda: key(h, 0xDD))
    time.sleep(1.0)
    c.call("hand_off")
    down = said("down")[presses:]
    apart = (down[1][0] - down[0][0], down[1][1] - down[0][1]) if len(down) == 2 else None
    check("zoomed in, a press in control lands on what is under the pointer", part and apart and all(abs(g - v) <= 3 for g, v in zip(apart, (-60 / k, 80 / k))),
          "part %s, presses %s, apart %s (want %s)" % (part, down, apart, (-60 / k, 80 / k)))
    press(h, *switch(h, False)[0])
    time.sleep(0.8)
    c.call("window", action="close", window="dd pull")

    # The agent asks: the "done" button in the bar over the picture hands back without taking control.
    c.call("key", keys="shift")  # the agent acted: the note about the person's turn is used up
    c.call("hand_off", reason="nothing to do, press done")
    time.sleep(1.2)  # the window reads the turn every 0.4 s
    dx, dy = done_point(h)
    u.PostMessageW(h, WM_LBUTTONDOWN, 1, lparam(dx, dy)); u.PostMessageW(h, WM_LBUTTONUP, 0, lparam(dx, dy))
    r = c.call("hand_off", wait_s=8)[0]
    note = " ".join(x["text"] for x in r["content"])
    check("the done button answers the agent's request", "it is your turn again" in note and "without taking control" in note, note[:160])

    # The window goes to another session that shows news, that one ends, and the first one, asking and showing
    # nothing new, must come back on screen: its "done" button is there to press (first live test, 2026-11-26).
    c.call("key", keys="shift")
    c.call("hand_off", reason="come back to me")
    time.sleep(5.5)  # quiet for 5 s: another session's news is taken
    c2 = Client("watch-control-2")
    try:
        c2.call("session_start", backend="hidden")
        c2.call("launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command", FORM])
        wait(lambda: form(c2), 30)
        c2.call("screenshot")
        time.sleep(1.5)
        # The second session is on screen now: it asks for nobody, so there is no "done" button and a click where
        # the first one's was answers nothing.
        u.PostMessageW(h, WM_LBUTTONDOWN, 1, lparam(dx, dy)); u.PostMessageW(h, WM_LBUTTONUP, 0, lparam(dx, dy))
        r = c.call("hand_off", wait_s=2)[0]
        note = " ".join(x["text"] for x in r["content"])
        check("meanwhile the other session was on screen: no done button for the first", "asked the person" in note and "still so" in note, note[:120])
    finally:
        c2.call("session_stop"); c2.p.stdin.close(); c2.p.wait(10)
    time.sleep(7.5)  # its beat is 5 s old, the window looks once a second, reads the turn every 0.4 s
    u.PostMessageW(h, WM_LBUTTONDOWN, 1, lparam(dx, dy)); u.PostMessageW(h, WM_LBUTTONUP, 0, lparam(dx, dy))
    r = c.call("hand_off", wait_s=8)[0]
    note = " ".join(x["text"] for x in r["content"])
    check("after another session ended, the one that asks is on screen again and its done button answers", "it is your turn again" in note and "come back to me" in note, note[:160])

    # Closing the window while in control hands the desktop back, as ctrl+] does (second test together, 2026-11-27:
    # the agent was told "their viewer went away without handing back"). By its own button, then by ctrl+break in
    # the console it was started in (the same path as closing that console).
    def closed_in_control(how, end):
        global watch, h
        with_ctrl(h, lambda: key(h, 0xDD))
        time.sleep(1.0)
        r = c.call("list_windows")[0]
        held = r.get("isError") and "the person has control" in r["content"][0]["text"]
        t0 = time.time()
        end()
        try:
            watch.wait(5); gone = True
        except subprocess.TimeoutExpired:
            gone = False
        # Judged by this closing alone, not by a note of an earlier hand-back: the agent is let in at once (the
        # silence of a viewer that only went away is noticed after 5 s), well before that.
        r = c.call("list_windows")[0]
        free, took = not r.get("isError"), time.time() - t0
        r = c.call("hand_off")[0]
        note = " ".join(x["text"] for x in r["content"])
        check("%s while in control: the window ends and the desktop is handed back" % how,
              held and gone and free and took < 3 and "handed it back" in note and "went away" not in note,
              "held %s, gone %s, agent let in %s after %.1f s: %s" % (held, gone, free, took, note[:140]))

    closed_in_control("the window's close button", lambda: u.PostMessageW(h, 0x10, 0, 0))  # WM_CLOSE
    watch, h = start_watch(subprocess.CREATE_NEW_PROCESS_GROUP)
    time.sleep(2.5)  # the picture is on screen: control is taken only of a session shown
    import signal
    closed_in_control("ctrl+break in its console", lambda: os.kill(watch.pid, signal.CTRL_BREAK_EVENT))
finally:
    if watch and watch.poll() is None:
        watch.terminate(); watch.wait(5)
    put_back(SETTINGS)
    c.call("session_stop"); c.p.stdin.close(); c.p.wait(10)
print("watch control", "ok" if results and all(results) else "FAILED")
sys.exit(0 if results and all(results) else 1)
