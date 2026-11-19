"""Checks the viewer side channel without a terminal: a hidden session with the test form open, this script plays
the viewer (heartbeats in view.json, as `doppel view` does) and checks that the guest writes Sixel frames of the
asked size, only when the screen changes, and stops when the heartbeats stop. The agent's tools keep working
meanwhile. Saves the last frame to %LOCALAPPDATA%/doppeldesk-test/view-frame.six (print it in a Sixel terminal).
Run after `cargo build --release`: python scripts/view_frames.py"""
import json, os, re, shutil, sys, time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_sandbox import OUT, Client, agent_mailbox  # noqa: E402
import mcp_tools  # noqa: E402

MB = None  # the session's mailbox, known once it started
ok = True


def check(name, cond, detail=""):
    global ok
    ok &= bool(cond)
    print("%-4s %s %s" % ("ok" if cond else "FAIL", name, detail), flush=True)


def beat(n, w=960, h=600):
    raw = json.dumps({"beat": n, "width": w, "height": h}).encode().ljust(256, b" ")
    with open(os.path.join(MB, "view.json"), "r+b") as f:
        f.write(raw)


def live():
    try:
        return json.load(open(os.path.join(MB, "live.json")))
    except (OSError, ValueError):
        return None


c = Client()
c.call("session_start", backend="hidden")
MB = agent_mailbox("hidden")
c.call("launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command", mcp_tools.FORM])
time.sleep(4)
check("no frames before a viewer beats", live() is None)

n = int(time.time())
for i in range(4):  # two seconds of a still screen
    beat(n + i); time.sleep(0.5)
first = live()
check("frames once the viewer beats", first and first["frame"] >= 1, str(first))
check("frame fits the asked 960x600 and keeps the aspect", first and first["width"] <= 960 and first["height"] <= 600
      and (first["width"] == 960 or first["height"] == 600), str(first))
six = open(os.path.join(MB, "live-%06d.six" % first["frame"]), encoding="ascii").read()
check("the frame's picture (live-<frame>.six) is a Sixel image of that size", six.startswith('\x1bP0;1;0q"1;1;%d;%d' % (first["width"], first["height"])) and six.endswith("\x1b\\"),
      "%d KB" % (len(six) // 1024))
for i in range(4, 8):
    beat(n + i); time.sleep(0.5)
still = live()
check("no new frames while nothing moves (caret aside)", still["frame"] - first["frame"] <= 4, "%d -> %d" % (first["frame"], still["frame"]))

t0 = time.time()
r, _ = c.call("type_text", text="viewer test")
check("agent tools still answer while the viewer runs", not r.get("isError"), "%d ms" % ((time.time() - t0) * 1000))
for i in range(8, 10):
    beat(n + i); time.sleep(0.5)
typed = live()
check("typing makes a new frame", typed["frame"] > still["frame"], "%d -> %d" % (still["frame"], typed["frame"]))
shutil.copy(os.path.join(MB, "live-%06d.six" % typed["frame"]), os.path.join(OUT, "view-frame.six"))

beat(n + 10, 480, 300); time.sleep(1.5)
small = live()
check("a new size from the viewer takes effect", small["width"] <= 480 and small["height"] <= 300, str(small))

time.sleep(4)  # no more beats: the guest must stop
a = live()["frame"]
c.call("type_text", text=" more")
time.sleep(1.5)
check("no frames once the viewer is gone", live()["frame"] == a, "%d -> %d" % (a, live()["frame"]))

c.call("session_stop"); c.p.stdin.close(); c.p.wait(10)
print("view frames ok" if ok else "view frames FAILED"); sys.exit(0 if ok else 1)
