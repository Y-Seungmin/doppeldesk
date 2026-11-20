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

    # Two viewers of each kind, each in its own file (as doppel watch / doppel view write them): window viewers get the
    # largest size asked for (they scale down), terminal viewers the smallest (they cannot), and a still screen makes
    # no new frames however their beats interleave.
    def own(jpeg, viewer, n, wd, ht):
        name = "view-%s-%016x.json" % ("jpeg" if jpeg else "six", viewer)
        open(os.path.join(mb, name), "wb").write(json.dumps({"beat": n, "viewer": viewer, "width": wd, "height": ht, "jpeg": jpeg}).encode().ljust(256, b" "))
    for i in range(4):
        own(True, 0xA1, 900 + i, 1280, 800); own(True, 0xA2, 700 + i, 640, 400)
        own(False, 0xB1, 300 + i, 960, 600); own(False, 0xB2, 400 + i, 480, 300)
        time.sleep(0.5)
    j0, s0 = live(mb, "live-jpeg.json"), live(mb, "live.json")
    for i in range(4, 8):
        own(True, 0xA1, 900 + i, 1280, 800); own(True, 0xA2, 700 + i, 640, 400)
        own(False, 0xB1, 300 + i, 960, 600); own(False, 0xB2, 400 + i, 480, 300)
        time.sleep(0.5)
    j1, s1 = live(mb, "live-jpeg.json"), live(mb, "live.json")
    check("two window viewers: the larger size", (j1.get("width"), j1.get("height")) == (1280, 800), str((j1.get("width"), j1.get("height"))))
    check("two terminal viewers: the smaller size", (s1.get("width"), s1.get("height")) == (480, 300), str((s1.get("width"), s1.get("height"))))
    # A blinking caret may add a frame or two; taking turns with sizes made one every tick.
    check("a still screen makes (almost) no new frames with two viewers each", j1.get("frame", 0) - j0.get("frame", 0) <= 4 and s1.get("frame", 0) - s0.get("frame", 0) <= 3,
          "jpeg %s -> %s, sixel %s -> %s" % (j0.get("frame"), j1.get("frame"), s0.get("frame"), s1.get("frame")))
finally:
    c.call("session_stop"); c.p.stdin.close(); c.p.wait(10)
print("viewers both", "ok" if results and all(results) else "FAILED")
sys.exit(0 if results and all(results) else 1)
