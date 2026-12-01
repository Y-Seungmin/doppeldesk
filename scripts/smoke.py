"""Smoke test of the built binaries (no sandbox needed).
1. doppel mcp: initialize, tools/list has the v1 tools, tools/call returns an error result, not a crash.
2. the guest (doppel.exe guest) on a temp mailbox: ready.json appears, ping and an unknown action get replies.
Run after `cargo build`: python scripts/smoke.py [debug|release]"""
import json, os, subprocess, sys, tempfile, time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BIN = os.path.join(ROOT, "target", sys.argv[1] if len(sys.argv) > 1 else "debug")
V1 = {"session_start", "session_stop", "screenshot", "click", "type_text", "key", "scroll", "drag", "launch", "list_windows", "window", "ui_tree", "set_value", "wait_for", "batch", "clipboard_get", "clipboard_set", "hand_off"}


def mcp():
    p = subprocess.Popen([os.path.join(BIN, "doppel.exe"), "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)

    def rpc(msg):
        p.stdin.write(json.dumps(msg) + "\n"); p.stdin.flush()
        return json.loads(p.stdout.readline()) if "id" in msg else None

    init = rpc({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "smoke", "version": "0"}}})
    assert "result" in init, init
    rpc({"jsonrpc": "2.0", "method": "notifications/initialized"})
    names = {t["name"] for t in rpc({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})["result"]["tools"]}
    assert names == V1, names ^ V1
    call = rpc({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "click", "arguments": {"x": 1, "y": 2}}})
    assert call.get("result", {}).get("isError") is True, call
    p.stdin.close(); p.wait(5)
    print("mcp ok:", init["result"]["serverInfo"], len(names), "tools")


def guest():
    box = tempfile.mkdtemp(prefix="doppel-smoke-")
    inbox = os.path.join(box, "inbox.json")
    open(inbox, "wb").write(b'{"seq":0}'.ljust(4096, b" "))
    g = subprocess.Popen([os.path.join(BIN, "doppel.exe"), "guest", box])
    try:
        t0 = time.time()
        while not os.path.exists(os.path.join(box, "ready.json")):
            assert time.time() - t0 < 5, "no ready.json"; time.sleep(0.05)
        # screenshot only reads the screen, so it is safe on the host; click is tested in the sandbox (scripts/sandbox.py)
        cases = ((1, {"action": "ping"}, True), (2, {"action": "dance"}, False),
                 (3, {"action": "screenshot"}, True), (4, {"action": "screenshot", "scale": 0.5, "quality": 60}, True))
        for seq, body, ok in cases:
            with open(inbox, "r+b") as f:
                f.seek(0); f.write(json.dumps(dict(seq=seq, **body)).encode().ljust(4096, b" ")); f.flush(); os.fsync(f.fileno())
            res = os.path.join(box, "res-%06d.json" % seq)
            t0 = time.time()
            while not os.path.exists(res):
                assert time.time() - t0 < 5, "no reply to %d" % seq; time.sleep(0.02)
            r = json.load(open(res))
            assert r["seq"] == seq and r["ok"] is ok, r
            if body["action"] == "screenshot":
                shot = os.path.join(box, r["data"]["file"])
                assert open(shot, "rb").read(3) == b"\xff\xd8\xff", "not a JPEG"
                assert os.path.getsize(shot) == r["data"]["bytes"] > 1000
                os.remove(shot)  # it is the host screen; do not leave it lying around
            print("guest", body["action"], "->", r, "%d ms" % ((time.time() - t0) * 1000))
    finally:
        g.kill()


mcp()
guest()
print("smoke ok")
