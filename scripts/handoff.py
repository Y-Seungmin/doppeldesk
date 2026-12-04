"""Hand-off between the agent and the person, end to end over MCP on the hidden desktop. The person's viewer is a
stand-in that writes ctl.json the way doppel watch does (hold, input, release), so nothing appears on your screen
and no real key or click is made.
Run after `cargo build --release`: python scripts/handoff.py"""
import json, os, re, sys, threading, time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_sandbox import Client  # noqa: E402
from mcp_tools import FORM, form, wait, windows  # noqa: E402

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
    """What a viewer writes while its person is in control: batches in ctl.json, one at a time, each acked. Every
    viewer run has its own id and counts its batches by itself, from the time it started, as the real ones do."""

    def __init__(self, mb, viewer, seq):
        self.mb, self.viewer, self.seq, self.token = mb, viewer, seq, 0

    def send(self, actions=(), hold=False, release=False, expired=False, token=None, within=None):
        self.seq += 1
        seq = self.seq
        session = read_json(os.path.join(self.mb, "guest-alive.json"))["session"]
        batch = {"seq": seq, "session": session, "actions": list(actions), "viewer": self.viewer, "hold": hold, "release": release,
                 "token": self.token if token is None else token}
        if expired:
            batch["expires_ms"] = int(time.time() * 1000) - 1000  # the viewer gave up on it a second ago
        if within:
            batch["expires_ms"] = int(time.time() * 1000) + within * 1000  # as a real viewer: it gives up after that
        body = json.dumps(batch).encode()
        with open(os.path.join(self.mb, "ctl.json"), "r+b") as f:
            f.write(body + b" " * (4096 - len(body)))
        mine = lambda a: a if a.get("seq") == seq and a.get("viewer") == self.viewer else None
        ack = wait(lambda: mine(read_json(os.path.join(self.mb, "ctl-ack.json"))), 5, 0.05) or {"error": "no ack"}
        # The token of the control the guest gave this viewer; none while it names another holder or nobody.
        self.token = ack.get("token", 0) if ack.get("holder") == self.viewer else 0
        return ack


def hold_now(mb):
    return read_json(os.path.join(mb, "guest-alive.json")).get("hold")


c = Client("handoff")
try:
    c.call("session_start", backend="hidden")
    c.call("launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command", FORM])
    wait(lambda: form(c), 30)
    mb = os.path.join(os.environ["LOCALAPPDATA"], "doppeldesk", "hidden", str(c.p.pid), "mailbox")
    # The second viewer was started later: its batch numbers are far above the first one's.
    now_ms = int(time.time() * 1000)
    v, other = Viewer(mb, 0xA11CE, now_ms - 3_600_000), Viewer(mb, 0xB0B, now_ms)
    _, tree = call(c, "ui_tree", window="doppel typing test")
    ref, bx, by, bw, bh = re.search(r'(@\d+\.\d+) Button "Done".*\[(-?\d+),(-?\d+),(\d+),(\d+)\]', tree).groups()
    centre = {"action": "click", "x": int(bx) + int(bw) // 2, "y": int(by) + int(bh) // 2}

    err, t = call(c, "hand_off")
    check("nothing asked, nobody in control: hand_off says so", not err and t.startswith("it is your turn: nobody has control"), t[:70])
    err, t = call(c, "hand_off", reason="x", cancel=True)
    check("a reason and cancel together are refused", err, t[:70])

    # --- a reason is shown to a person in a terminal, a window and a balloon: plain text only
    err, t = call(c, "hand_off", reason="sign in\r\n\x1b[2JOK:\tdone \u202e\u200bnow" + "!" * 400)
    h = hold_now(mb) or {}
    shown = h.get("reason", "")
    check("a reason loses its control and hidden characters and is cut to 200",
          not err and shown.startswith("sign in [2JOK: done now!!!") and len(shown) == 200 and not re.search(r"[\x00-\x1f\x7f-\x9f\u202e\u200b]", shown + t),
          repr(shown[:40]))
    call(c, "hand_off", cancel=True)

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
    err, t = call(c, "session_stop")
    check("session_stop is refused while the person is asked for", err and t.startswith("not stopped: you asked the person") and "hand_off cancel=true" in t, t[:80])
    t0 = time.time()
    err, t = call(c, "hand_off", wait_s=2)
    check("wait_s waits no longer than asked and says it is still waiting", not err and "still so after waiting 2 s" in t and 1.9 < time.time() - t0 < 2.6, "%.2f s %s" % (time.time() - t0, t[:60]))
    ack = v.send(hold=True, expired=True)
    err, t = call(c, "hand_off")
    check("a hold its viewer had given up on is not applied", "given up" in str(ack.get("error")) and not err and t.startswith("asked the person"), "%s / %s" % (ack, t[:40]))

    # --- the person takes control at a viewer, does it, hands back
    ack = v.send([centre], hold=True)
    err, t = call(c, "hand_off")
    check("asking for control with input in the same batch gives neither", "input is run only from the viewer in control" in str(ack.get("error")) and t.startswith("asked the person"), "%s / %s" % (ack, t[:40]))
    ack = v.send(hold=True)
    h = hold_now(mb)
    check("a viewer's hold puts a person in control", not ack.get("error") and h and h["person"] is True and h["reason"], str(h))
    check("... and the answer names that viewer and gives its control a token", ack.get("viewer") == v.viewer and ack.get("holder") == v.viewer and ack.get("token"), str(ack))
    err, t = call(c, "click", ref=ref)
    check("the agent is refused while the person has control", err and t.startswith("the person has control of the agent desktop"), t[:70])
    err, t = call(c, "screenshot")
    check("... and cannot look either", err and "the person has control" in t, t[:50])
    err, t = call(c, "session_stop")
    check("session_stop is refused while the person has control", err and t.startswith("not stopped: the person has control"), t[:80])
    ack = other.send(hold=True)
    check("another viewer cannot take the control", "another viewer is in control" in str(ack.get("error")), str(ack))
    ack = other.send([centre])
    check("... and its input is not run", "another viewer is in control" in str(ack.get("error")), str(ack))
    err, t = call(c, "click", ref=ref)
    check("... and the first viewer still has it", err and t.startswith("the person has control of the agent desktop"), t[:70])
    ack = v.send([centre], hold=True)
    check("the person's click runs, though the other viewer's refused batches had higher numbers", not ack.get("error") and ack.get("holder") == v.viewer, str(ack))
    raw = open(os.path.join(mb, "ctl.json"), "rb").read()
    check("the input file is blank once the guest has read it", not raw.strip(), repr(raw[:60]))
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
    check("a ref from before is void, and that reply to an action carries the note for the last time",
          err and "from before the person had control of the agent desktop" in t and "Note: the person had control" in t, t[:100])
    _, tree = call(c, "ui_tree", window="done clicked")
    ref2 = re.search(r'(@\d+\.\d+) Button "Done"', tree).group(1)
    err, t = call(c, "click", ref=ref2)
    check("a fresh ref acts, with no note any more", not err and "Note:" not in t, t[:80])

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
    old = v.token
    err, t = call(c, "list_windows")
    check("unasked control refuses the agent as well", err and "the person has control" in t, t[:50])
    ack = other.send(release=True)
    err, t = call(c, "list_windows")
    check("another viewer's hand-back does not end this one's control", not ack.get("error") and err and "the person has control" in t, "%s / %s" % (ack, t[:50]))
    t0 = time.time()
    err, t = call(c, "hand_off", wait_s=15)
    took = time.time() - t0
    check("a viewer gone silent ends control after about 5 s", not err and 3 < took < 9 and "their viewer went away without handing back" in t, "%.1f s %s" % (took, t[-160:]))
    call(c, "key", keys="shift")
    # The viewer wakes up (the laptop slept) and sends on what the person typed, as if still in control: the agent
    # has acted meanwhile, so none of it may land.
    _, before = call(c, "list_windows")
    ack = v.send([{"action": "type_text", "text": "hunter2"}, {"action": "key", "keys": "alt+f4"}], hold=True, token=old)
    err, after = call(c, "list_windows")
    check("input sent on with the token of a control that ended is not run, and starts no control",
          "had ended" in str(ack.get("error")) and not ack.get("holder") and not err and json.loads(before.split("\n")[0]) == json.loads(after.split("\n")[0]),
          "%s / %s" % (ack, after[:60]))
    # The same without saying hold, with the old token and with none (how viewers from before turns sent input):
    # nobody is in control, so nothing of it runs.
    acks = [v.send([{"action": "type_text", "text": "hunter2"}, {"action": "key", "keys": "alt+f4"}], token=tok) for tok in (old, 0)]
    err, after = call(c, "list_windows")
    check("input with no control behind it is not run, with an old token or with none",
          "had ended" in str(acks[0].get("error")) and "input is run only from the viewer in control" in str(acks[1].get("error"))
          and not err and json.loads(before.split("\n")[0]) == json.loads(after.split("\n")[0]), "%s / %s" % (acks, after[:60]))

    # --- asked, the viewer takes control and vanishes: the request stays open
    call(c, "hand_off", reason="sign in")
    v.send(hold=True)
    time.sleep(6.5)
    h = hold_now(mb)
    err, t = call(c, "list_windows")
    check("a viewer that vanishes does not answer the request", err and "waiting for the person (asked" in t and h and h["person"] is False, t[:60])
    ack = v.send(release=True)  # it wakes up and its person presses Ctrl+]: the hand-back of a control that is gone
    err, t = call(c, "hand_off")
    check("the hand-back of a control that ended does not close the request", "had ended" in str(ack.get("error")) and not err and t.startswith("asked the person"), "%s / %s" % (ack, t[:40]))
    other.send(release=True)
    err, t = call(c, "hand_off")
    check("the hand-back ends it (from any viewer: it answers the request)", not err and t.startswith("it is your turn again"), t[:60])
    check("the control that ended by the viewer vanishing is still told",
          re.search(r"Note: the person had control of the agent desktop for \d+ s \(you asked: sign in\)", t) and "without taking control" not in t, t[-220:])
    call(c, "key", keys="shift")

    # --- the person hands back, takes control again unasked and hands back, all before the agent's next call:
    # the agent hears of both turns in one note (the second must not replace the first)
    call(c, "hand_off", reason="twice")
    v.send(hold=True)
    time.sleep(1.2)
    v.send(release=True)
    v.send(hold=True)
    time.sleep(1.2)
    v.send(release=True)
    err, t = call(c, "hand_off")
    m = re.search(r"Note: the person had control of the agent desktop for (\d+) s \(you asked: twice\) and handed it back", t)
    check("two turns of the person's before the agent's next call are told in one note", not err and m and int(m.group(1)) >= 2, t[-200:])
    call(c, "key", keys="shift")

    # --- input meant for another session holds nothing
    v.seq += 1
    body = json.dumps({"seq": v.seq, "session": 1, "actions": [], "viewer": v.viewer, "hold": True}).encode()
    with open(os.path.join(mb, "ctl.json"), "r+b") as f:
        f.write(body + b" " * (4096 - len(body)))
    time.sleep(0.5)
    err, t = call(c, "list_windows")
    check("a hold meant for another session is not taken", not err, t[:60])

    # --- the person at a viewer: a click where no window is, and the button of a minimized window
    w = next(x for x in windows(c) if x["process"].lower().startswith("powershell"))
    def began(pid):
        """When the process began (FILETIME), as the guest tells it with a minimized window."""
        import ctypes
        from ctypes import wintypes
        k = ctypes.windll.kernel32
        k.OpenProcess.restype = wintypes.HANDLE
        h = k.OpenProcess(0x1000, False, pid)
        t = (wintypes.FILETIME * 4)()
        k.GetProcessTimes(wintypes.HANDLE(h), ctypes.byref(t[0]), ctypes.byref(t[1]), ctypes.byref(t[2]), ctypes.byref(t[3]))
        k.CloseHandle(wintypes.HANDLE(h))
        return t[0].dwHighDateTime << 32 | t[0].dwLowDateTime
    owner = [w["pid"], began(w["pid"])]
    restore = lambda **over: dict({"action": "window", "window": w["title"], "hwnd": w["hwnd"], "owner": owner, "op": "restore"}, **over)
    held = lambda ack: not ack.get("error") and ack.get("holder") == v.viewer
    box = {"action": "click", "x": w["x"] + w["w"] // 2, "y": w["y"] + w["h"] // 2}
    nowhere = {"action": "click", "x": w["x"] + w["w"] + 300, "y": w["y"] + w["h"] + 200}
    v.send(hold=True)
    v.send([box], hold=True)
    ack = v.send([nowhere, {"action": "type_text", "text": "LEAK1"}], hold=True)
    check("a click where no window is keeps the control", held(ack), str(ack))
    ack = v.send([restore(), {"action": "type_text", "text": "LEAK2"}], hold=True)
    check("the button of a window that is not minimized does nothing and keeps the control", held(ack), str(ack))
    ack = v.send([restore(op="minimize")], hold=True)
    check("a viewer cannot minimize a window", "bringing a window back" in str(ack.get("error")), str(ack))
    ack = v.send([dict(restore(), hwnd=None)], hold=True)
    check("... nor name one by title alone", "bringing a window back" in str(ack.get("error")), str(ack))
    v.send([{"action": "type_text", "text": "KEPT"}], hold=True)
    v.send(release=True)
    err, t = call(c, "window", window=w["title"], action="minimize")
    check("(the agent minimizes the window)", not err and form(c, w["title"])[0]["minimized"], t[:80])
    v.send(hold=True)
    ack = v.send([restore(hwnd=w["hwnd"] + 2)], hold=True)
    check("a handle that is no window of the desktop restores nothing", held(ack), str(ack))
    ack = v.send([restore(window="another title")], hold=True)
    check("... nor a handle whose window has another title", held(ack), str(ack))
    # Whose the window is comes with the handle and must still be so: another process's id, the same id begun at
    # another time (a process id is used again), a beginning that was not read, or none at all.
    for what, wrong in (("another process", [owner[0] + 4, owner[1]]), ("a process begun at another time", [owner[0], owner[1] + 1]),
                        ("a beginning that was not read", [owner[0], 0]), ("no owner", None)):
        ack = v.send([restore(owner=wrong)], hold=True)
        check("... nor a handle told for %s" % what, held(ack), str(ack))  # still minimized: read below, after the hand-back
    v.send(release=True)
    check("... and the window is still minimized", form(c, w["title"])[0]["minimized"])
    v.send(hold=True)
    ack = v.send([restore()], hold=True)
    v.send(release=True)
    now = form(c, w["title"])
    check("the button of a minimized window brings it back", held(ack) and now and not now[0]["minimized"], "%s %s" % (ack, now))
    # ui_tree gives the start of the text box's value: all that was typed here.
    _, tree = call(c, "ui_tree", window=w["title"])
    typed = re.search(r'Edit "[^"]*".* value="([^"]*)"', tree)
    check("what came after a miss in the same batch was not typed (what was sent later was)", typed and typed.group(1) == "KEPT", tree[:200])

    # --- the person asks for control while the agent's wait_for runs in the guest (a window's first picture, the
    # screen still): the wait stops and the control is given at once, not when the wait has run out (a real viewer
    # gives up after 3 s)
    def waiting(args, then):
        """Run wait_for with `args` while `then` asks for control; (the time the ask took, its ack, the reply, how long
        wait_for took)."""
        got = {}
        def run():
            t0 = time.time()
            got["r"] = call(c, "wait_for", **args)
            got["s"] = time.time() - t0
        th = threading.Thread(target=run)
        th.start()
        time.sleep(then)
        t0 = time.time()
        ack = v.send(hold=True, within=3)
        took = time.time() - t0
        th.join(30)
        return took, ack, got.get("r", (False, "no reply")), got.get("s", -1)
    def hand_back():
        v.send(release=True)
        call(c, "hand_off")
        call(c, "key", keys="shift")
    # A window all of one colour (no frame, nothing in it) has not drawn itself: wait_for waits up to 3 s for its
    # first picture after the title is there.
    blank = ("Add-Type -AssemblyName System.Windows.Forms; $f = New-Object Windows.Forms.Form; $f.Text = 'dd blank'; "
             "$f.FormBorderStyle = 'None'; $f.BackColor = 'White'; $f.StartPosition = 'Manual'; "
             "$f.Location = New-Object Drawing.Point(500, 300); $f.Width = 400; $f.Height = 250; [Windows.Forms.Application]::Run($f)")
    call(c, "launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command", blank])
    wait(lambda: form(c, "dd blank"), 30)
    took, ack, (err, t), secs = waiting({"title": "dd blank", "timeout_ms": 10000}, 0.7)
    check("asked for while wait_for waits for a window's first picture, the control is given at once", held(ack) and took < 1, "%.2f s %s" % (took, ack))
    check("... and wait_for ends then, with the window found", not err and t.startswith('window "dd blank"') and secs < 2, "%.1f s %s" % (secs, t[:100]))
    hand_back()
    call(c, "window", window="dd blank", action="close")
    # A clock that changes 20 times a second: the screen is never still.
    tick = ("Add-Type -AssemblyName System.Windows.Forms; $f = New-Object Windows.Forms.Form; $f.Text = 'dd ticking'; "
            "$f.StartPosition = 'Manual'; $f.Location = New-Object Drawing.Point(500, 300); $f.Width = 500; $f.Height = 250; "
            "$l = New-Object Windows.Forms.Label; $l.Dock = 'Fill'; $l.Font = New-Object Drawing.Font('Consolas', 36); $f.Controls.Add($l); "
            "$t = New-Object Windows.Forms.Timer; $t.Interval = 50; $t.Add_Tick({ $l.Text = [DateTime]::Now.ToString('HH:mm:ss.ff') }); $t.Start(); "
            "[Windows.Forms.Application]::Run($f)")
    call(c, "launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command", tick])
    call(c, "wait_for", title="dd ticking", timeout_ms=30000)
    took, ack, (err, t), secs = waiting({"idle": True, "quiet_ms": 500, "timeout_ms": 20000}, 1.5)
    check("asked for while wait_for waits for a still screen, the control is given at once", held(ack) and took < 1, "%.2f s %s" % (took, ack))
    check("... and wait_for stops at once with an error that says why", err and "a person asked for control" in t and "hand_off says whether they have it" in t and secs < 3, "%.1f s %s" % (secs, t[:140]))
    hand_back()
finally:
    c.call("session_stop"); c.p.stdin.close(); c.p.wait(10)
print("handoff", "ok" if results and all(results) else "FAILED")
sys.exit(0 if results and all(results) else 1)
