"""Two MCP clients with a hidden-desktop session each, at the same time (two agents on one Windows Home PC): each
has its own desktop and mailbox, sees only its own windows, and stopping one leaves the other working. A stopped
server's mailbox folder is removed. Nothing appears on the user's screen.
Run after `cargo build --release`: python scripts/two_sessions.py"""
import json, os, sys, time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_sandbox import Client  # noqa: E402
import mcp_tools  # noqa: E402

HIDDEN = os.path.join(os.environ["LOCALAPPDATA"], "doppeldesk", "hidden")
ok = True


def check(name, cond, detail=""):
    global ok
    ok &= bool(cond)
    print("%-4s %s %s" % ("ok" if cond else "FAIL", name, detail), flush=True)


def titles(c):
    r, _ = c.call("list_windows")
    return [w["title"] for w in json.loads(r["content"][0]["text"])] if not r.get("isError") else None


a, b = Client(), Client()
for c in (a, b):
    r, _ = c.call("session_start", backend="hidden")
    check("session starts", not r.get("isError"))
check("each server has its own folder", {str(a.p.pid), str(b.p.pid)} <= set(os.listdir(HIDDEN)), str(os.listdir(HIDDEN)))
form = mcp_tools.FORM
a.call("launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command", form.replace(mcp_tools.TITLE, "session A")])
b.call("launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command", form.replace(mcp_tools.TITLE, "session B")])
time.sleep(5)
ta, tb = titles(a), titles(b)
check("A sees only its own window", ta and "session A" in ta and "session B" not in ta, str(ta))
check("B sees only its own window", tb and "session B" in tb and "session A" not in tb, str(tb))
a.call("session_stop"); a.p.stdin.close(); a.p.wait(10)
time.sleep(1)
check("the stopped server's folder is gone", str(a.p.pid) not in os.listdir(HIDDEN), str(os.listdir(HIDDEN)))
r, img = b.call("screenshot", scale=0.25)
check("B still works after A stopped", not r.get("isError") and img and img[0][:3] == b"\xff\xd8\xff")
check("B still sees its window", "session B" in (titles(b) or []))
b.call("session_stop"); b.p.stdin.close(); b.p.wait(10)
print("two sessions ok" if ok else "two sessions FAILED"); sys.exit(0 if ok else 1)
