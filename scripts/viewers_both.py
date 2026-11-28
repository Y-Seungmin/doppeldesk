"""Both viewers at once on one session: the terminal viewer (Sixel, view.json -> live.json) and the window viewer
(JPEG, view-jpeg.json -> live-jpeg.json) each get frames of their own kind and size, without taking the other's.
Hidden desktop; nothing appears. Run after `cargo build --release`: python scripts/viewers_both.py"""
import json, os, sys, time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_sandbox import Client  # noqa: E402
from mcp_tools import FORM, form, wait  # noqa: E402
from PIL import Image  # noqa: E402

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

    # The window viewer is told the windows in its picture (where each was drawn), the terminal viewer is not.
    fw = form(c)[0]
    inside = [w for w in jpg.get("windows", []) if w["rect"][0] >= fw["x"] and w["rect"][1] >= fw["y"] and w["rect"][2] <= fw["x"] + fw["w"]
              and w["rect"][3] <= fw["y"] + fw["h"] and (w["rect"][2] - w["rect"][0]) * (w["rect"][3] - w["rect"][1]) > 0.9 * fw["w"] * fw["h"]]
    check("the window viewer is told the form's frame", len(inside) == 1 and inside[0].get("id", 0) > 0 and "kind" not in inside[0], str(jpg.get("windows")))
    check("the terminal viewer is told no windows", "windows" not in six, str(six.get("windows")))

    # A part of the desktop for the one window viewer that asks: cut to the screen, never made larger, and named.
    def part(crop, n, also=None):
        raw = json.dumps({"beat": n, "viewer": 22, "width": 1280, "height": 800, "jpeg": True, "crop": crop}).encode().ljust(256, b" ")
        with open(os.path.join(mb, "view-jpeg.json"), "r+b") as f:
            f.write(raw)
        if also:
            beat(mb, "view-jpeg-slot0.json", n, also, 640, 400, True)

    def shown(n0, crop, want, also=None):
        for i in range(8):
            part(crop, n0 + i, also)
            time.sleep(0.4)
            j = live(mb, "live-jpeg.json")
            if j.get("crop") == want:
                break
        size = Image.open(os.path.join(mb, "live-%06d.jpg" % j.get("frame", 0))).size
        return j, size

    j, size = shown(600, [100, 100, 400, 300], [100, 100, 400, 300])
    check("a part asked for is sent at its own size", j.get("crop") == [100, 100, 400, 300] and (j.get("width"), j.get("height")) == (400, 300) == size
          and j.get("screen_width", 0) > 400, str({k: j.get(k) for k in ("crop", "width", "height", "screen_width")}) + " " + str(size))
    j, size = shown(620, [-50, -50, 200, 200], [0, 0, 150, 150])
    check("a part is cut to the screen", j.get("crop") == [0, 0, 150, 150] and size == (150, 150), str(j.get("crop")) + " " + str(size))
    j, size = shown(640, [100000, 0, 10, 10], None)
    check("a part wholly off the screen is the whole screen", "crop" not in j and size == (j.get("width"), j.get("height")) and size[0] > 400, str(j.get("crop")) + " " + str(size))
    j, size = shown(660, [100, 100, 400, 300], [100, 100, 400, 300])
    check("the part is sent again once it is on the screen", j.get("crop") == [100, 100, 400, 300] and size == (400, 300), str(j.get("crop")) + " " + str(size))
    j, size = shown(680, [100, 100, 400, 300], None, also=23)
    check("with a second window viewer everyone gets the whole screen", "crop" not in j and size[0] > 400, str(j.get("crop")) + " " + str(size))
    time.sleep(3.2)  # these two viewers are gone before the next part counts frames

    # Two viewers of each kind, each in its own file (as doppel watch / doppel view write them): window viewers get the
    # largest size asked for (they scale down), terminal viewers the smallest (they cannot), and a still screen makes
    # no new frames however their beats interleave. Sizes differ from the first part, so a frame left from it cannot pass.
    def own(jpeg, viewer, n, wd, ht):
        name = "view-%s-%016x.json" % ("jpeg" if jpeg else "six", viewer)
        open(os.path.join(mb, name), "wb").write(json.dumps({"beat": n, "viewer": viewer, "width": wd, "height": ht, "jpeg": jpeg}).encode().ljust(256, b" "))
    # A viewer whose file is emptied after one good beat: the guest must still expire it (about 30 s).
    own(True, 0xEE, 1, 320, 200)
    time.sleep(0.5)
    blank = os.path.join(mb, "view-jpeg-%016x.json" % 0xEE)
    open(blank, "wb").write(b" " * 256)
    open(os.path.join(mb, "view-jpeg-notes.json"), "wb").write(b" " * 256)  # matches the kind, but is no viewer's own file
    for i in range(4):
        own(True, 0xA1, 900 + i, 1200, 750); own(True, 0xA2, 700 + i, 640, 400)
        own(False, 0xB1, 300 + i, 800, 500); own(False, 0xB2, 400 + i, 480, 300)
        time.sleep(0.5)
    j0, s0 = live(mb, "live-jpeg.json"), live(mb, "live.json")
    for i in range(4, 8):
        own(True, 0xA1, 900 + i, 1200, 750); own(True, 0xA2, 700 + i, 640, 400)
        own(False, 0xB1, 300 + i, 800, 500); own(False, 0xB2, 400 + i, 480, 300)
        time.sleep(0.5)
    j1, s1 = live(mb, "live-jpeg.json"), live(mb, "live.json")
    check("two window viewers: the larger size", (j1.get("width"), j1.get("height")) == (1200, 750) and j1.get("frame", 0) > jpg.get("frame", 0)
          and os.path.exists(os.path.join(mb, "live-%06d.jpg" % j1.get("frame", 0))), str({k: j1.get(k) for k in ("frame", "width", "height")}))
    check("two terminal viewers: the smaller size", (s1.get("width"), s1.get("height")) == (480, 300), str((s1.get("width"), s1.get("height"))))
    # A blinking caret may add a frame or two; taking turns with sizes made one every tick.
    check("a still screen makes (almost) no new frames with two viewers each", j1.get("frame", 0) - j0.get("frame", 0) <= 4 and s1.get("frame", 0) - s0.get("frame", 0) <= 3,
          "jpeg %s -> %s, sixel %s -> %s" % (j0.get("frame"), j1.get("frame"), s0.get("frame"), s1.get("frame")))
    t0 = time.time()
    while os.path.exists(blank) and time.time() - t0 < 45:
        own(True, 0xA1, 2000 + int(time.time()), 1200, 750)  # keep one viewer beating meanwhile
        time.sleep(1)
    check("an emptied viewer file expires", not os.path.exists(blank), "%.0f s" % (time.time() - t0))
    kept = [n for n in ("view-jpeg-notes.json", "view-jpeg-slot0.json", "view-six-slot3.json", "view.json") if os.path.exists(os.path.join(mb, n))]
    check("slots, shared files and other files are never deleted", len(kept) == 4, str(kept))
finally:
    c.call("session_stop"); c.p.stdin.close(); c.p.wait(10)
print("viewers both", "ok" if results and all(results) else "FAILED")
sys.exit(0 if results and all(results) else 1)
