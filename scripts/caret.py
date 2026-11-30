"""Where the caret of the window in front is, told to a window viewer while a person has control (`Live::caret`;
doppel watch draws what the person's IME composes there). End to end over MCP on the hidden desktop: a WinForms text
box (a Win32 edit: the system caret, in a program that does not know DPI) and an Edge input (Chromium: the caret it
tells MSAA). The viewer is a stand-in that writes view-jpeg.json and ctl.json as doppel watch does, so nothing
appears on your screen and no real key or click is made.
Run after `cargo build --release`: python scripts/caret.py"""
import atexit, io, json, os, re, shutil, sys, tempfile, time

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
    told_before = wait(lambda: read_json(os.path.join(mb, "live-jpeg.json")).get("frame"), 10, 0.1)
    no_caret = caret(mb) is None
    ack = v.send(hold=True)
    return told_before and no_caret, ack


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


c = Client("caret")
try:
    c.call("session_start", backend="hidden")
    mb = os.path.join(os.environ["LOCALAPPDATA"], "doppeldesk", "hidden", str(c.p.pid), "mailbox")
    v = Viewer(mb, 0xCA2E7, int(time.time() * 1000))
    c.call("launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command", FORM])
    wait(lambda: form(c), 30)
    run(c, mb, v, "doppel typing test", r'Edit ', 100, "winforms")
    c.call("window", action="close", window="doppel typing test")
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
finally:
    c.call("session_stop"); c.p.stdin.close(); c.p.wait(10)

print("%d/%d ok" % (sum(results), len(results)))
sys.exit(0 if all(results) else 1)
