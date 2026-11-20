"""Both viewers at once on one session: the terminal viewer (Sixel, view.json -> live.json) and the window viewer
(JPEG, view-jpeg.json -> live-jpeg.json) each get frames of their own kind and size, without taking the other's.
Hidden desktop; nothing appears. Run after `cargo build --release`: python scripts/viewers_both.py"""
import json, os, sys, time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_sandbox import Client  # noqa: E402
from mcp_tools import FORM, form, wait  # noqa: E402

results = []


def check(name, ok, detail=""):
    results.append(bool(ok))
    print("%-4s %s %s" % ("ok" if ok else "FAIL", name, detail), flush=True)
    return ok


def beat(mb, name, n, viewer, w, h, jpeg):
    raw = json.dumps({"beat": n, "viewer": viewer, "width": w, "height": h, "jpeg": jpeg}).encode().ljust(256, b" ")
    with open(os.path.join(mb, name), "r+b") as f:
        f.write(raw)


def live(mb, name):
    try:
        return json.load(open(os.path.join(mb, name)))
    except Exception:
        return {}


c = Client("both-viewers")
try:
    c.call("session_start", backend="hidden")
    c.call("launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command", FORM])
    wait(lambda: form(c), 30)
    mb = os.path.join(os.environ["LOCALAPPDATA"], "doppeldesk", "hidden", str(c.p.pid), "mailbox")
    six_first, jpg_first = None, None
    for i in range(6):  # both beat every half second, as two open viewers would
        beat(mb, "view.json", 100 + i, 11, 960, 600, False)
        beat(mb, "view-jpeg.json", 500 + i, 22, 1280, 800, True)
        time.sleep(0.5)
        if i == 1:
            c.call("type_text", text="both")  # something moves, so both kinds make a new frame
        six_first = six_first or live(mb, "live.json").get("frame")
        jpg_first = jpg_first or live(mb, "live-jpeg.json").get("frame")
    six, jpg = live(mb, "live.json"), live(mb, "live-jpeg.json")
    check("the terminal viewer gets Sixel frames at its size", six.get("jpeg") is False and (six.get("width"), six.get("height")) == (960, 600)
          and os.path.exists(os.path.join(mb, "live-%06d.six" % six.get("frame", 0))), str({k: six.get(k) for k in ("frame", "width", "height", "jpeg")}))
    check("the window viewer gets JPEG frames at its size", jpg.get("jpeg") is True and (jpg.get("width"), jpg.get("height")) == (1280, 800)
          and os.path.exists(os.path.join(mb, "live-%06d.jpg" % jpg.get("frame", 0))), str({k: jpg.get(k) for k in ("frame", "width", "height", "jpeg")}))
    check("both saw the typing as a new frame", six.get("frame", 0) > (six_first or 0) and jpg.get("frame", 0) > (jpg_first or 0),
          "sixel %s -> %s, jpeg %s -> %s" % (six_first, six.get("frame"), jpg_first, jpg.get("frame")))
finally:
    c.call("session_stop"); c.p.stdin.close(); c.p.wait(10)
print("viewers both", "ok" if results and all(results) else "FAILED")
sys.exit(0 if results and all(results) else 1)
