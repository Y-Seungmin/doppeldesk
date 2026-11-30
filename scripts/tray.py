"""The tray icon end to end, without touching the real keyboard or mouse: the test posts the messages the notification
area would send (a click on the icon, the menu key), reads the tray's menu back through UI Automation (the names a
screen reader reads) and chooses in it the same way. On your screen: the icon in the notification area for ~20 s, the
menu for a moment, one notice ("tray-test ... 열었음") and a doppel watch window for a moment. It never touches the
Windows start-up setting or installs the skill. Run after `cargo build --release`: python scripts/tray.py"""
import ctypes, os, subprocess, sys, tempfile, time
from ctypes import wintypes as w

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_sandbox import DOPPEL, Client  # noqa: E402
from mcp_tools import FORM, form, wait  # noqa: E402

u = ctypes.windll.user32
shell = ctypes.windll.shell32
u.FindWindowW.restype = w.HWND
u.PostMessageW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM]
u.GetWindowThreadProcessId.argtypes = [w.HWND, ctypes.POINTER(w.DWORD)]
u.GetForegroundWindow.restype = w.HWND
WM_APP, WM_CONTEXTMENU, WM_CANCELMODE, WM_CLOSE, NIN_SELECT = 0x8000, 0x007B, 0x001F, 0x0010, 0x400
results = []

# What a screen reader is given for the menu: its items through UI Automation (the tray names its owner-drawn items
# with MSAAMENUINFO; Windows' MSAA proxy makes them UI Automation elements). With a name to choose, that item is
# invoked, as a screen reader user would.
UIA = r"""
param([long]$h, [string]$choose)
[Console]::OutputEncoding = [Text.Encoding]::UTF8
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$A = [System.Windows.Automation.AutomationElement]
$kind = New-Object System.Windows.Automation.PropertyCondition($A::ControlTypeProperty, [System.Windows.Automation.ControlType]::MenuItem)
$items = $A::FromHandle([IntPtr]$h).FindAll([System.Windows.Automation.TreeScope]::Descendants, $kind)
foreach ($i in $items) {
    $p = $null; $t = '-'
    if ($i.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$p)) { $t = $p.Current.ToggleState }
    "item`t{0}`t{1}`t{2}" -f $i.Current.Name, $i.Current.IsEnabled, $t
}
if ($choose) {
    foreach ($i in $items) {
        if ($i.Current.Name.StartsWith($choose)) {
            $p = $null
            if ($i.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$p)) { $p.Invoke(); 'invoked' }
            break
        }
    }
}
"""


def check(name, ok, detail=""):
    results.append(bool(ok))
    print("%-4s %s %s" % ("ok" if ok else "FAIL", name, detail), flush=True)


class NOTIFYICONIDENTIFIER(ctypes.Structure):
    _fields_ = [("cbSize", w.DWORD), ("hWnd", w.HWND), ("uID", w.UINT), ("guidItem", ctypes.c_byte * 16)]


def icon_shown(h):
    ident = NOTIFYICONIDENTIFIER(ctypes.sizeof(NOTIFYICONIDENTIFIER), h, 1)
    r = w.RECT()
    return shell.Shell_NotifyIconGetRect(ctypes.byref(ident), ctypes.byref(r)) == 0


def pid_of(h):
    pid = w.DWORD()
    u.GetWindowThreadProcessId(h, ctypes.byref(pid))
    return pid.value


def windows_of(cls, pid=None):
    """Visible top-level windows of a class; with `pid`, only that process's (#32768 is every program's menu)."""
    out = []
    def cb(h, _):
        name = ctypes.create_unicode_buffer(64)
        u.GetClassNameW(h, name, 64)
        if name.value == cls and u.IsWindowVisible(h) and (pid is None or pid_of(h) == pid):
            out.append(h)
        return True
    u.EnumWindows(ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)(cb), 0)
    return out


def uia(popup, choose=""):
    with tempfile.NamedTemporaryFile("w", suffix=".ps1", delete=False, encoding="utf-8-sig") as f:
        f.write(UIA)
    try:
        out = subprocess.run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", f.name, str(popup), choose],
                             capture_output=True, timeout=60).stdout.decode("utf-8", "replace")
    finally:
        os.unlink(f.name)
    items = [tuple(line.split("\t")[1:]) for line in out.splitlines() if line.startswith("item\t")]
    return items, "invoked" in out.splitlines()


def menu_items(tray, again=True, choose=""):
    """Open the tray's menu, read its items as a screen reader gets them (name, enabled, toggle state), choose the
    item whose name starts with `choose` if given, else close the menu. Only the tray's own menu window counts. When
    no menu opens at all, say so with the window then in front, and try once more: that miss was seen (2026-11-25:
    1 run in 3, not reproduced in 22 reads) and must not read as an empty menu."""
    mine = pid_of(tray)
    u.PostMessageW(tray, WM_APP + 1, 0, WM_CONTEXTMENU)
    popup = wait(lambda: (windows_of("#32768", mine) or [None])[0], 5, step=0.05)
    if not popup:
        front = u.GetForegroundWindow()
        print("     (the tray menu did not open within 5 s; front window: pid %d, %s)" % (
            pid_of(front) if front else 0, "trying once more" if again else "giving up"), flush=True)
        return menu_items(tray, False, choose) if again else ([], False)
    items, invoked = uia(popup, choose)
    if not invoked:
        u.PostMessageW(tray, WM_CANCELMODE, 0, 0)
    wait(lambda: not windows_of("#32768", mine) or None, 5)
    return items, invoked


def watch_lines():
    """The command lines of the doppel watch processes running."""
    q = "Get-CimInstance Win32_Process -Filter \"Name like 'doppel%'\" | ForEach-Object CommandLine"
    out = subprocess.run(["powershell", "-NoProfile", "-Command", q], capture_output=True, text=True, timeout=60).stdout
    return [line for line in out.splitlines() if " watch" in line]


if u.FindWindowW("DoppeldeskTray", None) or windows_of("DoppeldeskWatch"):
    sys.exit("a doppel tray or doppel watch is already running; close it first (this test counts and closes viewers)")
tray_p = subprocess.Popen([DOPPEL, "tray"])
c = None
try:
    tray = wait(lambda: u.FindWindowW("DoppeldeskTray", None) or None, 10)
    check("the icon is in the notification area", wait(lambda: icon_shown(tray) or None, 5))
    second = subprocess.run([DOPPEL, "tray"], timeout=10)
    check("a second tray quits at once", second.returncode == 0 and tray_p.poll() is None)

    items, _ = menu_items(tray)
    names = [n for n, _, _ in items]
    # The tray speaks Korean or English (crates/doppel/src/text.rs): either is right here.
    check("no session: the menu says so, greyed", any(n in ("돌고 있는 세션 없음", "No sessions running") and on == "False" for n, on, _ in items), str(items))
    commands = (("보기 창 열기", "새 세션 알림", "Windows 시작할 때 켜기", "Claude Code용 스킬 설치 (선택), ", "언어, 한국어", "끝내기"),
                ("Open the viewer", "Notify me of new sessions", "Start with Windows", "Install the Claude Code skill (optional), ", "Language, English", "Quit"))
    check("a screen reader gets every command by its name", any(all(any(n.startswith(x) for n in names) for x in group) for group in commands), str(names))

    c = Client("tray-test")
    c.call("session_start", backend="hidden")
    c.call("launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command", FORM])
    wait(lambda: form(c), 30)
    time.sleep(1.5)  # the tray looks once a second
    items, invoked = menu_items(tray, choose="tray-test, ")
    mine = [n for n, _, _ in items if n.startswith("tray-test, ")]
    check("the session is read with its agent, work and backend", len(mine) == 1 and (("숨은 데스크탑" in mine[0] and "작업 중" in mine[0]) or ("Hidden desktop" in mine[0] and "Working" in mine[0])), str(names))
    # Chosen by its name, it opens the viewer on that session: the viewer is started with its folder.
    folder = os.path.join("hidden", str(c.p.pid), "")
    started = wait(lambda: [line for line in watch_lines() if "--session" in line and folder in line] or None, 10)
    check("the session's line opens the viewer on that session", invoked and started and windows_of("DoppeldeskWatch"), str(started))
    # With the viewer open, the session is sent to it (WM_COPYDATA): no second viewer.
    _, again = menu_items(tray, choose="tray-test, ")
    time.sleep(1.5)
    check("chosen again with the viewer open: still one viewer", again and len(windows_of("DoppeldeskWatch")) == 1)
    for h in windows_of("DoppeldeskWatch"):
        u.PostMessageW(h, WM_CLOSE, 0, 0)
    wait(lambda: not windows_of("DoppeldeskWatch") or None, 10)

    u.PostMessageW(tray, WM_APP + 1, 0, NIN_SELECT)  # a click on the icon
    check("a click opens the window viewer", wait(lambda: windows_of("DoppeldeskWatch") or None, 10))
    u.PostMessageW(tray, WM_APP + 1, 0, NIN_SELECT)
    time.sleep(1.5)
    check("another click brings it forward instead of opening a second", len(windows_of("DoppeldeskWatch")) == 1)
    for h in windows_of("DoppeldeskWatch"):
        u.PostMessageW(h, WM_CLOSE, 0, 0)

    c.call("session_stop")
    time.sleep(1.5)
    after, _ = menu_items(tray)  # the server still runs: session_stop alone must take it off
    check("a stopped session leaves the menu", not any(n.startswith("tray-test, ") for n, _, _ in after) and any(n in ("돌고 있는 세션 없음", "No sessions running") for n, _, _ in after), str(after))
    c.p.stdin.close(); c.p.wait(10); c = None

    u.PostMessageW(tray, WM_CLOSE, 0, 0)
    tray_p.wait(10)
    check("quitting takes the icon away", tray_p.returncode == 0 and not icon_shown(tray))
finally:
    if c:
        c.call("session_stop"); c.p.stdin.close(); c.p.wait(10)
    if tray_p.poll() is None:
        tray_p.kill()
print("tray", "ok" if results and all(results) else "FAILED")
sys.exit(0 if results and all(results) else 1)
