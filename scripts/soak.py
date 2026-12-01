"""Long run on the hidden desktop: N mixed actions (click, type, key, screenshot, ui_tree, click by ref, set_value)
with both viewer kinds beating, measuring the guest's and the server's GDI objects, USER objects, handles and memory
every 100 actions. A leak shows as a count that keeps climbing. Run after `cargo build --release`:
  python scripts/soak.py [N]   (default 500)"""
import ctypes, json, os, re, statistics, sys, time
from ctypes import wintypes as w

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_sandbox import Client  # noqa: E402
from mcp_tools import FORM, TITLE, form, wait  # noqa: E402

N = int(sys.argv[1]) if len(sys.argv) > 1 else 500
k32, u32, psapi = ctypes.windll.kernel32, ctypes.windll.user32, ctypes.windll.psapi


class PMC(ctypes.Structure):
    _fields_ = [("cb", w.DWORD), ("PageFaultCount", w.DWORD), ("PeakWorkingSetSize", ctypes.c_size_t),
                ("WorkingSetSize", ctypes.c_size_t), ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
                ("QuotaPagedPoolUsage", ctypes.c_size_t), ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
                ("QuotaNonPagedPoolUsage", ctypes.c_size_t), ("PagefileUsage", ctypes.c_size_t),
                ("PeakPagefileUsage", ctypes.c_size_t), ("PrivateUsage", ctypes.c_size_t)]


def usage(pid):
    h = k32.OpenProcess(0x1000 | 0x0400, False, pid)  # QUERY_LIMITED_INFORMATION | QUERY_INFORMATION
    if not h:
        return None
    try:
        handles = w.DWORD(); k32.GetProcessHandleCount(h, ctypes.byref(handles))
        pmc = PMC(); pmc.cb = ctypes.sizeof(PMC); psapi.GetProcessMemoryInfo(h, ctypes.byref(pmc), pmc.cb)
        return {"gdi": u32.GetGuiResources(h, 0), "user": u32.GetGuiResources(h, 1), "handles": handles.value,
                "mb": round(pmc.PrivateUsage / 2**20, 1)}
    finally:
        k32.CloseHandle(h)


def child_pid(parent, name):
    import subprocess
    out = subprocess.run(["powershell", "-NoProfile", "-Command",
                          "(Get-CimInstance Win32_Process -Filter \"ParentProcessId=%d and Name='%s'\").ProcessId" % (parent, name)],
                         capture_output=True, text=True).stdout.split()
    return int(out[0]) if out else None


def beat(mb, name, n, viewer, wd, ht, jpeg):
    raw = json.dumps({"beat": n, "viewer": viewer, "width": wd, "height": ht, "jpeg": jpeg}).encode().ljust(256, b" ")
    with open(os.path.join(mb, name), "r+b") as f:
        f.write(raw)


c = Client("soak")
rows, times, errors = [], {}, []
try:
    c.call("session_start", backend="hidden")
    c.call("launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command", FORM])
    fw = wait(lambda: form(c), 30)[0]
    mb = os.path.join(os.environ["LOCALAPPDATA"], "doppeldesk", "hidden", str(c.p.pid), "mailbox")
    guest = child_pid(c.p.pid, "doppel.exe")  # the guest is the server's exe, run as `doppel guest`
    cx, cy = fw["x"] + fw["w"] // 2, fw["y"] + fw["h"] // 2
    t_start = time.time()
    for i in range(N + 1):
        if i % 100 == 0:
            rows.append((i, usage(guest), usage(c.p.pid)))
            print("%4d guest %s | server %s" % rows[-1], flush=True)
        if i == N:
            break
        if i % 4 == 0:  # the viewers beat about once a second
            beat(mb, "view.json", 1000 + i, 11, 960, 600, False)
            beat(mb, "view-jpeg.json", 5000 + i, 22, 1280, 800, True)
        kind = ["click", "type_text", "key", "screenshot", "ui_tree", "click_ref", "set_value"][i % 7]
        t0 = time.perf_counter()
        if kind == "click":
            r, _ = c.call("click", x=cx, y=cy)
        elif kind == "type_text":
            r, _ = c.call("type_text", text="soak %d " % i)
        elif kind == "key":
            r, _ = c.call("key", keys="end")
        elif kind == "screenshot":
            r, _ = c.call("screenshot", scale=0.5)
        elif kind == "ui_tree":
            r, _ = c.call("ui_tree", window=TITLE[:6], find="done")
            m = re.search(r"(@\d+\.\d+) Button", r["content"][0]["text"])
            done_ref = m.group(1) if m else None
        elif kind == "click_ref":
            tree = c.call("ui_tree", window="doppel")[0]["content"][0]["text"]
            m = re.search(r"(@\d+\.\d+) Edit", tree)
            edit_ref = m.group(1) if m else None
            r, _ = c.call("click", ref=edit_ref) if edit_ref else ({"isError": True, "content": [{"text": "no ref"}]}, None)
        else:
            r, _ = c.call("set_value", ref=edit_ref, value="soak value %d" % i) if edit_ref else ({"isError": True, "content": [{"text": "no ref"}]}, None)
        times.setdefault(kind, []).append((time.perf_counter() - t0) * 1000)
        if r.get("isError"):
            errors.append((i, kind, r["content"][0]["text"][:100]))
    total = time.time() - t_start
finally:
    c.call("session_stop"); c.p.stdin.close(); c.p.wait(10)

print("\n%d actions in %.0f s, %d errors" % (N, total, len(errors)))
for e in errors[:10]:
    print("  error", e)
for kind, ts in times.items():
    half = len(ts) // 2
    print("  %-10s median %4.0f ms (first half %4.0f, second half %4.0f)" % (kind, statistics.median(ts), statistics.median(ts[:half] or ts), statistics.median(ts[half:])))
g0, g1 = rows[1][1], rows[-1][1]  # from after the first 100 (warm-up) to the end
s0, s1 = rows[1][2], rows[-1][2]
grow = {k: (g1[k] - g0[k], s1[k] - s0[k]) for k in ("gdi", "user", "handles", "mb")}
print("growth after warm-up (guest, server):", grow)
ok = not errors and abs(grow["gdi"][0]) <= 10 and abs(grow["user"][0]) <= 10 and grow["handles"][0] <= 50 and grow["handles"][1] <= 50
print("soak", "ok" if ok else "FAILED")
sys.exit(0 if ok else 1)
