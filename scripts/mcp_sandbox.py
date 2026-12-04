"""End-to-end through MCP with the Windows Sandbox backend (opens a Sandbox window twice, ~1-2 minutes).
1. session_start -> screenshot -> right-click the desktop -> screenshot (context menu should be open) -> session_stop
2. session_start, then close the client without session_stop: the server must close the sandbox itself.
Screenshots are saved to %LOCALAPPDATA%/doppeldesk-test/mcp-*.jpg for a look.
Run after `cargo build --release`: python scripts/mcp_sandbox.py"""
import base64, io, json, os, subprocess, sys, time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
# DOPPEL_EXE: test another build, e.g. the doppel.exe from an unpacked release zip.
DOPPEL = os.environ.get("DOPPEL_EXE") or os.path.join(ROOT, "target", "release", "doppel.exe")
OUT = os.path.join(os.environ["LOCALAPPDATA"], "doppeldesk-test"); os.makedirs(OUT, exist_ok=True)
PROCS = ("windowssandbox.exe", "windowssandboxserver.exe", "windowssandboxremotesession.exe", "windowssandboxclient.exe")


def agent_mailbox(backend):
    """The running session's mailbox on the host: one for the Sandbox, one per server process for the hidden desktop
    (the newest is the session this script just started)."""
    base = os.path.join(os.environ["LOCALAPPDATA"], "doppeldesk")
    if backend == "sandbox":
        return os.path.join(base, "sandbox", "mailbox")
    dirs = [os.path.join(base, "hidden", d, "mailbox") for d in os.listdir(os.path.join(base, "hidden"))]
    dirs = [d for d in dirs if os.path.exists(os.path.join(d, "ready.json"))]
    return max(dirs, key=lambda d: os.path.getmtime(os.path.join(d, "ready.json")))


def changed_fraction(jpeg_a, jpeg_b):
    """Share of pixels that differ by more than JPEG noise between two same-size screenshots."""
    from PIL import Image, ImageChops
    a, b = (Image.open(io.BytesIO(j)).convert("L") for j in (jpeg_a, jpeg_b))
    diff = ImageChops.difference(a, b).point(lambda v: 255 if v > 40 else 0)
    return sum(diff.histogram()[255:]) / (a.width * a.height)


def sandbox_running():
    out = subprocess.run(["tasklist", "/FO", "CSV", "/NH"], capture_output=True, text=True).stdout.lower()
    return any('"%s"' % p in out for p in PROCS)


class Client:
    def __init__(self, name="e2e", shells=True):
        # The tests draw their forms with PowerShell, which launch refuses on the hidden desktop unless the user
        # allowed shells: shells=False is the server as a user has it by default.
        env = {k: v for k, v in os.environ.items() if k.upper() != "DOPPEL_ALLOW_SHELL"}
        if shells:
            env["DOPPEL_ALLOW_SHELL"] = "1"
        self.p = subprocess.Popen([DOPPEL, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8", env=env)
        self.id = 0
        self.rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": name, "version": "0"}})
        self.send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def send(self, msg):
        self.p.stdin.write(json.dumps(msg) + "\n"); self.p.stdin.flush()

    def rpc(self, method, params=None):
        self.id += 1
        self.send({"jsonrpc": "2.0", "id": self.id, "method": method, "params": params or {}})
        return json.loads(self.p.stdout.readline())

    def call(self, name, **args):
        t0 = time.time()
        r = self.rpc("tools/call", {"name": name, "arguments": args})["result"]
        texts = [c["text"] for c in r["content"] if c["type"] == "text"]
        images = [base64.b64decode(c["data"]) for c in r["content"] if c["type"] == "image"]
        print("%-14s %6d ms  error=%s  %s" % (name, (time.time() - t0) * 1000, r.get("isError", False), " | ".join(texts)), flush=True)
        return r, images


def main():
    assert not sandbox_running(), "close the running Windows Sandbox first"
    ok = True
    c = Client()
    r, _ = c.call("screenshot"); ok &= r.get("isError") is True  # no session yet
    r, _ = c.call("session_start", network=False); ok &= not r.get("isError")
    r, _ = c.call("session_start"); ok &= "already running" in r["content"][0]["text"]
    time.sleep(5)  # let the desktop finish drawing
    r, img = c.call("screenshot"); ok &= len(img) == 1 and img[0][:3] == b"\xff\xd8\xff"
    open(os.path.join(OUT, "mcp-1-desktop.jpg"), "wb").write(img[0])
    _, before = c.call("screenshot", scale=0.5, quality=70)
    r, _ = c.call("click", x=900, y=500, button="right"); ok &= not r.get("isError")
    # The Windows 11 desktop menu takes ~1-2 s to draw the first time, so poll until the screen changes.
    changed, t0 = False, time.time()
    while not changed and time.time() - t0 < 5:
        time.sleep(0.5)
        _, img = c.call("screenshot", scale=0.5, quality=70)
        changed = changed_fraction(before[0], img[0]) > 0.005  # pixels, not JPEG size: busy wallpapers hide a menu
    ok &= changed; print("context menu changed the screen:", changed)
    open(os.path.join(OUT, "mcp-2-context-menu.jpg"), "wb").write(img[0])
    r, _ = c.call("session_stop"); ok &= not r.get("isError")
    time.sleep(3); ok &= not sandbox_running(); print("after session_stop, sandbox running:", sandbox_running())
    c.p.stdin.close(); c.p.wait(10)

    c = Client()
    r, _ = c.call("session_start", network=False); ok &= not r.get("isError")
    c.p.stdin.close(); c.p.wait(30)  # client goes away without session_stop
    time.sleep(3); left = sandbox_running(); ok &= not left; print("after client exit, sandbox running:", left)
    print("mcp sandbox ok" if ok else "mcp sandbox FAILED"); sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
