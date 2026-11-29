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
u.GetMenuStringW.argtypes = [w.HMENU, w.UINT, w.LPWSTR, ctypes.c_int, w.UINT]
u.GetMenuItemCount.argtypes = [w.HMENU]
u.GetMenuState.argtypes = [w.HMENU, w.UINT, w.UINT]
u.GetWindowThreadProcessId.argtypes = [w.HWND, ctypes.POINTER(w.DWORD)]
u.GetForegroundWindow.restype = w.HWND
WM_APP, WM_CONTEXTMENU, WM_CANCELMODE, WM_CLOSE, MN_GETHMENU = 0x8000, 0x007B, 0x001F, 0x0010, 0x01E1
NIN_SELECT, MF_BYPOSITION, MF_GRAYED, MF_DISABLED = 0x400, 0x400, 0x1, 0x2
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


def menu_lines(tray, again=True):
    """Open the tray's menu, read its items (text, greyed, not selectable), close it again. Only the tray's own menu
    window counts (another program's open menu is not it). When no menu opens at all, say so with the window then in
    front, and try once more: that miss was seen (2026-11-25: 1 run in 3, not reproduced in 22 reads) and must not
    read as an empty menu; a menu that never opens fails both tries."""
    mine = pid_of(tray)
    u.PostMessageW(tray, WM_APP + 1, 0, WM_CONTEXTMENU)
    popup = wait(lambda: (windows_of("#32768", mine) or [None])[0], 5, step=0.05)
    if not popup:
        front = u.GetForegroundWindow()
        print("     (the tray menu did not open within 5 s; front window: pid %d, %s)" % (
            pid_of(front) if front else 0, "trying once more" if again else "giving up"), flush=True)
        return menu_lines(tray, False) if again else []
    hmenu = u.SendMessageW(popup, MN_GETHMENU, 0, 0)
    items = []
    for i in range(u.GetMenuItemCount(hmenu)):
        buf = ctypes.create_unicode_buffer(256)
        u.GetMenuStringW(hmenu, i, buf, 256, MF_BYPOSITION)
        st = u.GetMenuState(hmenu, i, MF_BYPOSITION)
        items.append((buf.value, bool(st & MF_GRAYED), bool(st & (MF_GRAYED | MF_DISABLED))))
    u.PostMessageW(tray, WM_CANCELMODE, 0, 0)
    wait(lambda: not windows_of("#32768", mine) or None, 5)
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

    before = [t for t, _, _ in menu_lines(tray)]
    # The tray speaks Korean or English (crates/doppel/src/text.rs): either is right here.
    check("no session: the menu says so", before and before[0] in ("돌고 있는 세션 없음", "No sessions running"), str(before))
    commands = (("보기 창 열기", "새 세션 알림", "Windows 시작할 때 켜기", "언어", "끝내기"), ("Open the viewer", "Notify me of new sessions", "Start with Windows", "Language", "Quit"))
    check("the menu has its commands", any(all(x in before for x in names) for names in commands), str(before))

    c = Client("tray-test")
    c.call("session_start", backend="hidden")
    c.call("launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command", FORM])
    wait(lambda: form(c), 30)
    time.sleep(1.5)  # the tray looks once a second
    items = menu_lines(tray)
    lines = [t for t, grey, _ in items if not grey]
    mine = [t for t in lines if t.startswith("tray-test")]
    check("the session is listed with its agent, backend and work", len(mine) == 1 and (("숨은 데스크탑" in mine[0] and "작업 중" in mine[0]) or ("Hidden desktop" in mine[0] and "Working" in mine[0])), str(lines))
    # The viewer cannot be pointed at one session, so its row must not look like a choice that opens it.
    check("the session row is a line to read, not a choice", all(off for t, _, off in items if t.startswith("tray-test")), str(items))

    u.PostMessageW(tray, WM_APP + 1, 0, NIN_SELECT)  # a click on the icon
    check("a click opens the window viewer", wait(lambda: windows_of("DoppeldeskWatch") or None, 10))
    u.PostMessageW(tray, WM_APP + 1, 0, NIN_SELECT)
    time.sleep(1.5)
    check("another click brings it forward instead of opening a second", len(windows_of("DoppeldeskWatch")) == 1)
    for h in windows_of("DoppeldeskWatch"):
        u.PostMessageW(h, WM_CLOSE, 0, 0)

    c.call("session_stop")
    time.sleep(1.5)
    after = [t for t, _, _ in menu_lines(tray)]  # the server still runs: session_stop alone must take it off
    check("a stopped session leaves the menu", after and after[0] in ("돌고 있는 세션 없음", "No sessions running"), str(after))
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
