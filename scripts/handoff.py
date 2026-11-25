"""Hand-off between the agent and the person, end to end over MCP on the hidden desktop. The person's viewer is a
stand-in that writes ctl.json the way doppel watch does (hold, input, release), so nothing appears on your screen
and no real key or click is made.
Run after `cargo build --release`: python scripts/handoff.py"""
import json, os, re, sys, threading, time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_sandbox import Client  # noqa: E402
from mcp_tools import FORM, form, wait  # noqa: E402

results = []


def check(name, ok, detail=""):
    results.append(bool(ok))
    print("%-4s %s %s" % ("ok" if ok else "FAIL", name, detail), flush=True)


def text(r):
    return "\n".join(c["text"] for c in r["content"] if c["type"] == "text")


def call(c, name, **args):
    r, _ = c.call(name, **args)
    return bool(r.get("isError")), text(r)


def read_json(path):
    for _ in range(50):
        try:
            return json.load(open(path, encoding="utf-8"))
        except (OSError, ValueError):
            time.sleep(0.02)  # being replaced
    return {}


class Viewer:
    """What a viewer writes while its person is in control: batches in ctl.json, one at a time, each acked."""

    def __init__(self, mb):
        self.mb, self.seq = mb, int(time.time() * 1000)

    def send(self, actions=(), hold=False, release=False):
        self.seq += 1
        session = read_json(os.path.join(self.mb, "guest-alive.json"))["session"]
        body = json.dumps({"seq": self.seq, "session": session, "actions": list(actions), "hold": hold, "release": release}).encode()
        with open(os.path.join(self.mb, "ctl.json"), "r+b") as f:
            f.write(body + b" " * (4096 - len(body)))
        ack = wait(lambda: (lambda a: a if a.get("seq") == self.seq else None)(read_json(os.path.join(self.mb, "ctl-ack.json"))), 5, 0.05)
        return ack or {"error": "no ack"}


def hold_now(mb):
    return read_json(os.path.join(mb, "guest-alive.json")).get("hold")


c = Client("handoff")
try:
    c.call("session_start", backend="hidden")
    c.call("launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command", FORM])
    wait(lambda: form(c), 30)
    mb = os.path.join(os.environ["LOCALAPPDATA"], "doppeldesk", "hidden", str(c.p.pid), "mailbox")
    v = Viewer(mb)
    _, tree = call(c, "ui_tree", window="doppel typing test")
    ref, bx, by, bw, bh = re.search(r'(@\d+\.\d+) Button "Done".*\[(-?\d+),(-?\d+),(\d+),(\d+)\]', tree).groups()
    centre = {"action": "click", "x": int(bx) + int(bw) // 2, "y": int(by) + int(bh) // 2}

    err, t = call(c, "hand_off")
    check("nothing asked, nobody in control: hand_off says so", not err and t.startswith("it is your turn: nobody has control"), t[:70])
    err, t = call(c, "hand_off", reason="x", cancel=True)
    check("a reason and cancel together are refused", err, t[:70])

    # --- the agent asks; everything else is refused, reads included
    err, t = call(c, "hand_off", reason="press the Done button for me")
    check("hand_off with a reason answers at once", not err and t.startswith("asked the person: press the Done button for me"), t[:80])
    h = hold_now(mb)
    check("the tray and the viewers can read the request", h and h["person"] is False and h["reason"] == "press the Done button for me", str(h))
    refused = {}
    for name, args in [("click", {"ref": ref}), ("screenshot", {}), ("list_windows", {}), ("ui_tree", {}), ("key", {"keys": "enter"}),
                       ("scroll", {"x": 300, "y": 300, "dy": 1}), ("wait_for", {"title": "doppel", "timeout_ms": 500})]:
        refused[name] = call(c, name, **args)
    check("while asked every other tool is refused, reads too",
          all(e and "waiting for the person (asked" in t and "press the Done button for me" in t for e, t in refused.values()),
          str({k: v[1][:40] for k, v in refused.items() if not v[0]}))
    t0 = time.time()
    err, t = call(c, "hand_off", wait_s=2)
    check("wait_s waits and says it is still waiting", not err and "still so after waiting 2 s" in t and 1.8 < time.time() - t0 < 6, "%.1f s %s" % (time.time() - t0, t[:60]))

    # --- the person takes control at a viewer, does it, hands back
    ack = v.send(hold=True)
    h = hold_now(mb)
    check("a viewer's hold puts a person in control", not ack.get("error") and h and h["person"] is True and h["reason"], str(h))
    err, t = call(c, "click", ref=ref)
    check("the agent is refused while the person has control", err and t.startswith("the person has control of the agent desktop"), t[:70])
    err, t = call(c, "screenshot")
    check("... and cannot look either", err and "the person has control" in t, t[:50])
    ack = v.send([centre], hold=True)
    check("the person's click runs", not ack.get("error"), str(ack))
    time.sleep(1.2)
    threading.Timer(1.5, lambda: v.send(hold=False, release=True)).start()
    t0 = time.time()
    err, t = call(c, "hand_off", wait_s=20)
    took = time.time() - t0
    check("hand_off wait_s returns when the person hands back", not err and t.startswith("it is your turn again") and 1 < took < 8, "%.1f s" % took)
    note = re.search(r"Note: (.*)", t)
    note = note.group(1) if note else ""
    check("the note tells how long, why, what changed and that refs are void",
          re.search(r"the person had control of the agent desktop for \d+ s \(you asked: press the Done button for me\) and handed it back", note)
          and "done clicked" in note and "refs from before are void" in note and "leave what they did as it is" in note, note[:300])
    check("nothing is published once it is the agent's turn", hold_now(mb) is None)

    err, t = call(c, "list_windows")
    check("a read works again and carries the note until the agent acted", not err and "done clicked" in t and "Note: the person had control" in t, t[-120:])
    err, t = call(c, "click", ref=ref)
    check("a ref from before is void", err and "from before the person had control of the agent desktop" in t, t[:100])
    _, tree = call(c, "ui_tree", window="done clicked")
    ref2 = re.search(r'(@\d+\.\d+) Button "Done"', tree).group(1)
    err, t = call(c, "click", ref=ref2)
    check("a fresh ref acts, and that reply carries the note for the last time", not err and "Note: the person had control" in t, t[:80])
    err, t = call(c, "list_windows")
    check("no note after the agent acted", not err and "Note:" not in t, t[-80:])

    # --- cancel
    call(c, "hand_off", reason="never mind")
    err, t = call(c, "hand_off", cancel=True)
    check("cancel takes the request back", not err and t.startswith("request taken back"), t[:50])
    err, t = call(c, "list_windows")
    check("... and the agent goes on with no note", not err and "Note:" not in t)

    # --- done without taking control
    call(c, "hand_off", reason="nothing to do after all?")
    threading.Timer(1.0, lambda: v.send(release=True)).start()
    err, t = call(c, "hand_off", wait_s=15)
    check("done without control answers the request", not err and "answered your request (you asked: nothing to do after all?)" in t and "without taking control" in t, t[:200])
    err, t = call(c, "key", keys="shift")
    check("the agent acts again", not err, t[:60])

    # --- a person takes control unasked, and their viewer goes away
    v.send(hold=True)
    err, t = call(c, "list_windows")
    check("unasked control refuses the agent as well", err and "the person has control" in t, t[:50])
    t0 = time.time()
    err, t = call(c, "hand_off", wait_s=15)
    took = time.time() - t0
    check("a viewer gone silent ends control after about 5 s", not err and 3 < took < 9 and "their viewer went away without handing back" in t, "%.1f s %s" % (took, t[-160:]))
    call(c, "key", keys="shift")

    # --- asked, the viewer takes control and vanishes: the request stays open
    call(c, "hand_off", reason="sign in")
    v.send(hold=True)
    time.sleep(6.5)
    h = hold_now(mb)
    err, t = call(c, "list_windows")
    check("a viewer that vanishes does not answer the request", err and "waiting for the person (asked" in t and h and h["person"] is False, t[:60])
    v.send(release=True)
    err, t = call(c, "hand_off")
    check("the hand-back ends it", not err and t.startswith("it is your turn again"), t[:60])

    # --- input meant for another session holds nothing
    v.seq += 1
    body = json.dumps({"seq": v.seq, "session": 1, "actions": [], "hold": True}).encode()
    with open(os.path.join(mb, "ctl.json"), "r+b") as f:
        f.write(body + b" " * (4096 - len(body)))
    time.sleep(0.5)
    err, t = call(c, "list_windows")
    check("a hold meant for another session is not taken", not err, t[:60])
finally:
    c.call("session_stop"); c.p.stdin.close(); c.p.wait(10)
print("handoff", "ok" if results and all(results) else "FAILED")
sys.exit(0 if results and all(results) else 1)
