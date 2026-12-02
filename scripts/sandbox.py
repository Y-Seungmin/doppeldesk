"""Click + screenshot test of the guest inside Windows Sandbox (Pro/Enterprise/Education only).
Opens a Sandbox window for about a minute. The guest starts at logon next to a test form (sandbox/form.ps1)
that counts clicks on its button; the test clicks it with the window normal and then minimized.
It does not start while a Windows Sandbox runs (only one can), and it ends only the one it started (as doppeldesk does).
Run after `cargo build --release`: python scripts/sandbox.py"""
import csv, ctypes, json, os, shutil, subprocess, sys, time
from ctypes import wintypes as W

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
WORK = os.path.join(os.environ["LOCALAPPDATA"], "doppeldesk-test")  # outside OneDrive so sync stays out of the mailbox
TOOLS, BOX = os.path.join(WORK, "tools"), os.path.join(WORK, "mailbox")
BUTTON = (350, 250)  # inside the form's button (form at 100,100, button 50,50 380x140 plus title bar)
SEQ = [0]
u32 = ctypes.WinDLL("user32", use_last_error=True)
WNDENUM = ctypes.WINFUNCTYPE(W.BOOL, W.HWND, W.LPARAM)
u32.EnumWindows.argtypes = [WNDENUM, W.LPARAM]
u32.ShowWindow.argtypes = [W.HWND, ctypes.c_int]
u32.IsIconic.argtypes = [W.HWND]
u32.GetWindowThreadProcessId.argtypes = [W.HWND, ctypes.POINTER(W.DWORD)]
k32 = ctypes.WinDLL("kernel32", use_last_error=True)
k32.OpenProcess.restype = W.HANDLE
k32.OpenProcess.argtypes = [W.DWORD, W.BOOL, W.DWORD]
k32.GetProcessTimes.argtypes = [W.HANDLE] + [ctypes.POINTER(W.FILETIME)] * 4
k32.TerminateProcess.argtypes = [W.HANDLE, W.UINT]
k32.CloseHandle.argtypes = [W.HANDLE]
# The processes of a Windows Sandbox (sandbox.rs SANDBOX_PROCESSES), and its virtual machine, which is not ended.
SANDBOX = ("WindowsSandboxRemoteSession.exe", "WindowsSandboxServer.exe", "WindowsSandbox.exe", "WindowsSandboxClient.exe")
VM = "vmmemWindowsSandbox"
QUERY, TERMINATE = 0x1000, 0x0001  # PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE
k32.CreateMutexW.restype = W.HANDLE
k32.CreateMutexW.argtypes = [ctypes.c_void_p, W.BOOL, W.LPCWSTR]
k32.QueryFullProcessImageNameW.argtypes = [W.HANDLE, W.DWORD, W.LPWSTR, ctypes.POINTER(W.DWORD)]


def pids(names):
    """The pids of the processes running under these image names."""
    out = subprocess.run(["tasklist", "/FO", "CSV", "/NH"], capture_output=True, text=True, errors="replace", check=True).stdout
    want = {n.lower() for n in names}
    return [int(r[1]) for r in csv.reader(out.splitlines()) if len(r) > 1 and r[0].lower() in want and r[1].isdigit()]


def created(pid, access=QUERY):
    """(handle, creation time) of a process, or (None, None) when it cannot be opened; the caller closes the handle."""
    h = k32.OpenProcess(access, False, pid)
    if not h:
        return None, None
    c, e, k, u = (W.FILETIME() for _ in range(4))
    if not k32.GetProcessTimes(h, ctypes.byref(c), ctypes.byref(e), ctypes.byref(k), ctypes.byref(u)):
        return h, None
    return h, (c.dwHighDateTime << 32) | c.dwLowDateTime


def image(h):
    """The file name of the program of an opened process ('' when it cannot be read)."""
    buf, size = ctypes.create_unicode_buffer(32768), W.DWORD(32768)
    return os.path.basename(buf.value) if k32.QueryFullProcessImageNameW(h, 0, buf, ctypes.byref(size)) else ""


def owned_now():
    """The Sandbox processes now, as (pid, creation time): the test's own, once it is ready (none ran before). A pid is
    taken only when the process opened under it has a Sandbox program (it may have ended since the list and the pid
    gone to another), read from the handle that also gives its creation time."""
    found, names = [], {n.lower() for n in SANDBOX}
    for pid in pids(SANDBOX):
        h, made = created(pid)
        if h:
            if made is not None and image(h).lower() in names:
                found.append((pid, made))
            k32.CloseHandle(h)
    return found


def end(owned):
    """End the test's own Sandbox processes, each only while it is still the same process (a pid given since to
    another process is left alone)."""
    for pid, made in owned:
        h, now = created(pid, QUERY | TERMINATE)
        if h:
            if now == made:
                k32.TerminateProcess(h, 1)
            k32.CloseHandle(h)


def request(action, timeout=20, **kw):
    SEQ[0] += 1
    with open(os.path.join(BOX, "inbox.json"), "r+b") as f:
        f.seek(0); f.write(json.dumps(dict(seq=SEQ[0], action=action, **kw)).encode().ljust(4096, b" ")); f.flush(); os.fsync(f.fileno())
    res, t0 = os.path.join(BOX, "res-%06d.json" % SEQ[0]), time.time()
    while time.time() - t0 < timeout:
        if os.path.exists(res):
            time.sleep(0.02)
            r = json.load(open(res, encoding="utf-8")); r["ms"] = int((time.time() - t0) * 1000); return r
        time.sleep(0.02)
    return {"ok": False, "error": "timeout"}


def clicks():
    try:
        return json.load(open(os.path.join(BOX, "form-state.json"), encoding="utf-8-sig"))["clicks"]
    except (OSError, ValueError, KeyError):
        return None


def still(pid, made):
    """Whether pid is still the process made at that time."""
    h, now = created(pid)
    if h:
        k32.CloseHandle(h)
    return now == made


def sandbox_window(owned):
    """The largest visible window of the test's own Sandbox processes (not any window whose title says Sandbox)."""
    mine, found = dict(owned), []

    def cb(h, _):
        pid = W.DWORD(); u32.GetWindowThreadProcessId(h, ctypes.byref(pid))
        if u32.IsWindowVisible(h) and pid.value in mine and still(pid.value, mine[pid.value]):
            r = W.RECT(); u32.GetWindowRect(h, ctypes.byref(r)); found.append(((r.right - r.left) * (r.bottom - r.top), h))
        return True
    u32.EnumWindows(WNDENUM(cb), 0)
    return max(found)[1] if found else None


def wait(cond, secs):
    t0 = time.time()
    while not cond():
        if time.time() - t0 > secs:
            return None
        time.sleep(0.1)
    return round(time.time() - t0, 2)


def main():
    # doppeldesk's own Sandbox start mutex (sandbox.rs `Starting`), held for the whole test: another run of it, or a
    # doppel server starting a Sandbox, does not start meanwhile (both would share what is ready). Closed at exit.
    starting = k32.CreateMutexW(None, False, "Local\\doppeldesk-sandbox-start")
    if not starting or ctypes.get_last_error() == 183:  # ERROR_ALREADY_EXISTS
        print("another run of this test, or doppeldesk, is starting a Windows Sandbox; sandbox not tested")
        sys.exit(2)
    if pids(SANDBOX + (VM,)):
        # Only one Sandbox runs at a time: it would be someone's (with their work in it), or one still shutting down.
        print("a Windows Sandbox is running (or its virtual machine is still shutting down): close it first; sandbox not tested")
        sys.exit(2)
    shutil.rmtree(WORK, ignore_errors=True); os.makedirs(TOOLS); os.makedirs(BOX)
    # The guest is doppel.exe under the name doppel-guest.exe, as sandbox.rs copies it.
    shutil.copy(os.path.join(ROOT, "target", "release", "doppel.exe"), os.path.join(TOOLS, "doppel-guest.exe"))
    shutil.copy(os.path.join(ROOT, "scripts", "sandbox", "form.ps1"), TOOLS)
    open(os.path.join(BOX, "inbox.json"), "wb").write(b'{"seq":0}'.ljust(4096, b" "))  # must exist before boot
    logon = (r'cmd /c start "" C:\agent\tools\doppel-guest.exe &amp; '  # XML: & must be escaped
             r'powershell -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File C:\agent\tools\form.ps1')
    wsb = os.path.join(WORK, "test.wsb")
    open(wsb, "w", encoding="utf-8").write(f"""<Configuration>
  <Networking>Disable</Networking>
  <MemoryInMB>4096</MemoryInMB>
  <ClipboardRedirection>Disable</ClipboardRedirection>
  <MappedFolders>
    <MappedFolder><HostFolder>{TOOLS}</HostFolder><SandboxFolder>C:\\agent\\tools</SandboxFolder><ReadOnly>true</ReadOnly></MappedFolder>
    <MappedFolder><HostFolder>{BOX}</HostFolder><SandboxFolder>C:\\agent\\mailbox</SandboxFolder><ReadOnly>false</ReadOnly></MappedFolder>
  </MappedFolders>
  <LogonCommand><Command>{logon}</Command></LogonCommand>
</Configuration>""")
    out, owned = {}, []
    try:
        subprocess.Popen(["WindowsSandbox.exe", wsb])
        out["boot_to_ready_s"] = wait(lambda: os.path.exists(os.path.join(BOX, "ready.json")), 240)
        if out["boot_to_ready_s"] is not None:
            owned = owned_now()  # none ran before it, and only one runs: what runs now is the test's
        out["form_after_ready_s"] = wait(lambda: clicks() is not None, 60)
        out["ready"] = json.load(open(os.path.join(BOX, "ready.json"), encoding="utf-8"))
        normal = []
        for _ in range(5):
            before = clicks(); r = request("click", x=BUTTON[0], y=BUTTON[1]); wait(lambda: clicks() != before, 2)
            normal.append({"ok": r.get("ok"), "ms": r.get("ms"), "error": r.get("error"), "counted": clicks() != before})
        out["normal_clicks"] = normal
        s = request("screenshot"); out["normal_shot"] = {k: s.get(k) for k in ("ok", "ms", "error", "data")}
        h = sandbox_window(owned)
        if h:
            u32.ShowWindow(h, 6); time.sleep(15)  # SW_MINIMIZE
            out["iconic"] = bool(u32.IsIconic(h))
            before = clicks(); r = request("click", x=BUTTON[0], y=BUTTON[1]); wait(lambda: clicks() != before, 3)
            out["min_click"] = {"ok": r.get("ok"), "ms": r.get("ms"), "counted": clicks() != before}
            s = request("screenshot", scale=0.5); out["min_shot"] = {k: s.get(k) for k in ("ok", "ms", "error", "data")}
            out["still_iconic"] = bool(u32.IsIconic(h))
        out["clicks_total"] = clicks()
    finally:
        if owned:
            end(owned)
        else:
            # Not ready: the one it started may have failed, and a Sandbox that runs may be someone's. Left, and said.
            print("the Sandbox did not report ready; a Windows Sandbox window that is open was left as it is: close it if it is the test's")
    print(json.dumps(out, indent=1, ensure_ascii=False))
    good = all(c["counted"] for c in out.get("normal_clicks", [])) and out.get("min_click", {}).get("counted")
    print("sandbox ok" if good else "sandbox FAILED"); sys.exit(0 if good else 1)


if __name__ == "__main__":
    main()
