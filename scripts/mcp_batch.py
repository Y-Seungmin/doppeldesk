"""wait_for and batch through MCP, on either backend:
  python scripts/mcp_batch.py            hidden desktop (nothing appears)
  python scripts/mcp_batch.py sandbox    Windows Sandbox (opens a Sandbox window, ~1 minute)
One batch launches a form and waits for its window and button (wait_for title, control); a second clicks the text box,
types, presses ctrl+s and waits for the new title. Also: a wait_for that times out says what it saw, one with two
conditions is refused, a batch stops at its first failing step, an empty batch is refused, title_gone after alt+f4.
Run after `cargo build --release`."""
import json, os, re, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_sandbox import Client, sandbox_running

BACKEND = sys.argv[1] if len(sys.argv) > 1 else "hidden"
FORM = r"""Add-Type -AssemblyName System.Windows.Forms
$f = New-Object Windows.Forms.Form; $f.Text = 'dd wait test'; $f.Width = 600; $f.Height = 400; $f.KeyPreview = $true
$f.StartPosition = 'Manual'; $f.Location = New-Object Drawing.Point(40, 40)
$t = New-Object Windows.Forms.TextBox; $t.Dock = 'Top'; $f.Controls.Add($t)
$b = New-Object Windows.Forms.Button; $b.Text = 'Done'; $b.Name = 'doneButton'; $b.Dock = 'Bottom'; $f.Controls.Add($b)
$f.Add_KeyDown({ if ($_.Control -and $_.KeyCode -eq 'S') { $f.Text = 'saved ' + $t.Text; $_.SuppressKeyPress = $true } })
[void]$f.ShowDialog()"""

if BACKEND == "sandbox":
    assert not sandbox_running()
c = Client()
ok = True
def check(name, cond, detail=""):
    global ok
    ok &= bool(cond); print(("ok  " if cond else "BAD ") + name, detail, flush=True)
def text(r):
    return r["content"][0]["text"]
try:
    r, _ = c.call("session_start", backend=BACKEND, network=False)
    t0 = time.time()
    r, _ = c.call("batch", steps=[
        {"tool": "launch", "command": "powershell.exe", "args": ["-NoProfile", "-WindowStyle", "Hidden", "-Command", FORM]},
        {"tool": "wait_for", "title": "dd wait test", "timeout_ms": 30000},
        {"tool": "wait_for", "control": "doneButton", "window": "dd wait test"},
    ])
    check("open and find", not r.get("isError"), text(r).replace("\n", " | ")[:200])
    w = [x for x in json.loads(text(c.call("list_windows")[0])) if x["title"] == "dd wait test"][0]
    bx = re.search(r'doneButton" \[(\d+),(\d+),(\d+),(\d+)\]', text(r))
    x = int(bx.group(1)) + 40  # the text box spans the top of the client area, above the button's x range
    y = w["y"] + (w["h"] - (int(bx.group(2)) + int(bx.group(4)) - w["y"])) + 12  # just under the title bar
    r, _ = c.call("batch", steps=[
        {"tool": "click", "x": x, "y": y},
        {"tool": "type_text", "text": "hello batch"},
        {"tool": "key", "keys": "ctrl+s"},
        {"tool": "wait_for", "title": "saved hello batch"},
    ])
    check("click, type, save, wait in one batch", not r.get("isError") and "4. window" in text(r), "%.1f s total" % (time.time() - t0))
    t1 = time.time()
    r, _ = c.call("wait_for", title="no such window", timeout_ms=600)
    check("wait_for times out with what it saw", r.get("isError") and "timed out" in text(r) and "saved hello batch" in text(r), "%.1f s" % (time.time() - t1))
    r, _ = c.call("wait_for", title="x", control="y")
    check("wait_for wants exactly one condition", r.get("isError"))
    r, _ = c.call("batch", steps=[{"tool": "key", "keys": "ctrl+banana"}, {"tool": "type_text", "text": "never"}])
    check("batch stops at the first failure", r.get("isError") and "1. FAILED" in text(r) and "step 2 not run" in text(r))
    r, _ = c.call("batch", steps=[])
    check("empty batch refused", r.get("isError"))
    r, _ = c.call("batch", steps=[{"tool": "key", "keys": "alt+f4"}, {"tool": "wait_for", "title_gone": "saved hello"}])
    check("title_gone after alt+f4", not r.get("isError") and "no window title contains" in text(r))
finally:
    c.call("session_stop")
print("mcp batch ok" if ok else "mcp batch FAILED"); sys.exit(0 if ok else 1)
