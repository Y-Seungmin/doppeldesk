"""The tray icon end to end, without touching the real keyboard or mouse: the test posts the messages the notification
area would send (a click on the icon, the menu key) and reads the tray's menu back. On your screen: the icon in the
notification area for ~20 s, one notice ("tray-test ... 열었음") and a doppel watch window for a moment. It never
touches the Windows start-up setting. Run after `cargo build --release`: python scripts/tray.py"""
import ctypes, os, subprocess, sys, time
from ctypes import wintypes as w

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_sandbox import DOPPEL, Client  # noqa: E402
from mcp_tools import FORM, form, wait  # noqa: E402

u = ctypes.windll.user32
shell = ctypes.windll.shell32
u.FindWindowW.restype = w.HWND
u.SendMessageW.restype = ctypes.c_ssize_t
u.SendMessageW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM]
u.PostMessageW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM]
u.GetWindowThreadProcessId.argtypes = [w.HWND, ctypes.POINTER(w.DWORD)]
u.GetForegroundWindow.restype = w.HWND
WM_APP, WM_CONTEXTMENU, WM_CLOSE, WM_GETTEXT, WM_GETTEXTLENGTH, WM_KEYDOWN = 0x8000, 0x007B, 0x0010, 0x000D, 0x000E, 0x0100
NIN_SELECT, VK_DOWN, VK_RETURN = 0x400, 0x28, 0x0D
results = []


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


def menu_window(tray):
    mine = pid_of(tray)
    return (windows_of("DoppeldeskMenu", mine) or [None])[0]


def menu_lines(tray, again=True, keep=False):
    """Open the tray's menu and read its items from the menu window's text: one per line, its kind (heading, session,
    line, command, command checked, off) and its words. Then close it again, unless `keep`. Only the tray's own menu
    window counts. When no menu opens at all, say so with the window then in front, and try once more: that miss was
    seen (2026-11-25, with the old Win32 menu: 1 run in 3) and must not read as an empty menu."""
    u.PostMessageW(tray, WM_APP + 1, 0, WM_CONTEXTMENU)
    popup = wait(lambda: menu_window(tray), 5, step=0.05)
    if not popup:
        front = u.GetForegroundWindow()
        print("     (the tray menu did not open within 5 s; front window: pid %d, %s)" % (
            pid_of(front) if front else 0, "trying once more" if again else "giving up"), flush=True)
        return menu_lines(tray, False, keep) if again else []
    n = u.SendMessageW(popup, WM_GETTEXTLENGTH, 0, 0)
    buf = ctypes.create_unicode_buffer(n + 1)
    u.SendMessageW(popup, WM_GETTEXT, n + 1, ctypes.addressof(buf))
    items = [tuple(line.split("\t", 1)) if "\t" in line else (line, "") for line in buf.value.split("\n")]
    if not keep:
        u.PostMessageW(popup, WM_CLOSE, 0, 0)
        wait(lambda: not menu_window(tray) or None, 5)
    return items


if u.FindWindowW("DoppeldeskTray", None) or windows_of("DoppeldeskWatch"):
    sys.exit("a doppel tray or doppel watch is already running; close it first (this test counts and closes viewers)")
tray_p = subprocess.Popen([DOPPEL, "tray"])
c = None
try:
    tray = wait(lambda: u.FindWindowW("DoppeldeskTray", None) or None, 10)
    check("the icon is in the notification area", wait(lambda: icon_shown(tray) or None, 5))
    second = subprocess.run([DOPPEL, "tray"], timeout=10)
    check("a second tray quits at once", second.returncode == 0 and tray_p.poll() is None)

    items = menu_lines(tray)
    before = [t for _, t in items]
    # The tray speaks Korean or English (crates/doppel/src/text.rs): either is right here.
    check("no session: the menu says so, greyed", ("off", "돌고 있는 세션 없음") in items or ("off", "No sessions running") in items, str(items))
    commands = (("보기 창 열기", "새 세션 알림", "Windows 시작할 때 켜기", "언어 · 한국어", "끝내기"), ("Open the viewer", "Notify me of new sessions", "Start with Windows", "Language · English", "Quit"))
    check("the menu has its commands", any(all(any(t.startswith(x) for t in before) for x in names) for names in commands), str(before))

    c = Client("tray-test")
    c.call("session_start", backend="hidden")
    c.call("launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command", FORM])
    wait(lambda: form(c), 30)
    time.sleep(1.5)  # the tray looks once a second
    items = menu_lines(tray, keep=True)
    mine = [t for kind, t in items if kind == "session" and t.startswith("tray-test")]
    check("the session is listed with its agent, backend and work", len(mine) == 1 and (("숨은 데스크탑" in mine[0] and "작업 중" in mine[0]) or ("Hidden desktop" in mine[0] and "Working" in mine[0])), str(items))
    # The session's line is a choice: Down (the heading is passed over) and Enter open the viewer on it.
    popup = menu_window(tray)
    u.PostMessageW(popup, WM_KEYDOWN, VK_DOWN, 0)
    u.PostMessageW(popup, WM_KEYDOWN, VK_RETURN, 0)
    check("the session's line opens the window viewer", wait(lambda: windows_of("DoppeldeskWatch") or None, 10) and not menu_window(tray))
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
    after = menu_lines(tray)  # the server still runs: session_stop alone must take it off
    check("a stopped session leaves the menu", not any(kind == "session" for kind, _ in after) and any(t in ("돌고 있는 세션 없음", "No sessions running") for _, t in after), str(after))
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
