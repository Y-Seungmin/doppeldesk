"""A client on MCP 2026-07-28 (stateless: no initialize, each request names its client in _meta), the way Claude Code
connects now: session_start must take the agent's name from _meta, for doppel watch's colour and name tag.
Run after `cargo build --release`: python scripts/mcp_modern.py   (hidden desktop, nothing appears)"""
import json, os, subprocess, sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_sandbox import DOPPEL  # noqa: E402

META = {"io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": {"name": "claude-code", "version": "0"},
        "io.modelcontextprotocol/clientCapabilities": {}}
p = subprocess.Popen([DOPPEL, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")


def call(i, name, arguments):
    msg = {"jsonrpc": "2.0", "id": i, "method": "tools/call", "params": {"name": name, "arguments": arguments, "_meta": META}}
    p.stdin.write(json.dumps(msg) + "\n"); p.stdin.flush()
    while True:
        m = json.loads(p.stdout.readline())
        if m.get("id") == i:
            return m


r = call(1, "session_start", {"backend": "hidden"})
ok = "result" in r and not r["result"].get("isError")
agent = os.path.join(os.environ["LOCALAPPDATA"], "doppeldesk", "hidden", str(p.pid), "mailbox", "agent.txt")
name = open(agent, encoding="utf-8").read() if os.path.exists(agent) else None
print("session_start without initialize:", ok)
print("agent name from _meta:", repr(name))
call(2, "session_stop", {})
p.stdin.close(); p.wait(10)
ok &= name == "claude-code"
print("mcp modern", "ok" if ok else "FAILED")
sys.exit(0 if ok else 1)
