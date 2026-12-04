"""The tray icon end to end, without touching the real keyboard or mouse: the test posts the messages the notification
area would send (a click on the icon, the menu key), reads the tray's menu back through MSAA (the names a screen
reader reads) and chooses in it with keys posted to the menu (down to the item, Enter). On your screen: the icon in the notification area for ~20 s, the
menu for a moment, one notice ("tray-test ... 열었음") and a doppel watch window for a moment. It never touches the
Windows start-up setting or installs the skill. Run after `cargo build --release`: python scripts/tray.py"""
import ctypes, os, subprocess, sys, time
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
u.IsWindow.argtypes = [w.HWND]
WM_APP, WM_CONTEXTMENU, WM_CANCELMODE, WM_CLOSE, NIN_SELECT = 0x8000, 0x007B, 0x001F, 0x0010, 0x400
results = []

# What a screen reader is given for the menu: MSAA (IAccessible) of the popup menu window. The tray names its
# owner-drawn items with MSAAMENUINFO; checks, greying and submenus are the menu's own states. (.NET's managed UI
# Automation client reads this menu as a pane with no items; Narrator goes through MSAA for menus.)
oleacc, oleaut = ctypes.windll.oleacc, ctypes.windll.oleaut32
ctypes.windll.ole32.CoInitialize(None)


class GUID(ctypes.Structure):
    _fields_ = [("a", ctypes.c_uint32), ("b", ctypes.c_uint16), ("c", ctypes.c_uint16), ("d", ctypes.c_ubyte * 8)]


class VALUE(ctypes.Union):  # VARIANT's value: as big as its biggest member, two pointers (16 bytes in 64-bit, 8 in 32-bit)
    _fields_ = [("val", ctypes.c_longlong), ("record", ctypes.c_void_p * 2)]


class VARIANT(ctypes.Structure):
    _anonymous_ = ("u",)
    _fields_ = [("vt", ctypes.c_ushort), ("r1", ctypes.c_ushort), ("r2", ctypes.c_ushort), ("r3", ctypes.c_ushort), ("u", VALUE)]


IID_IAccessible = GUID(0x618736E0, 0x3C3D, 0x11CF, (ctypes.c_ubyte * 8)(0x81, 0x0C, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71))
ROLE_MENUITEM, STATE_UNAVAILABLE, STATE_FOCUSED, STATE_CHECKED, STATE_HOTTRACKED = 0xC, 0x1, 0x4, 0x10, 0x80
WM_KEYDOWN, VK_DOWN, VK_RETURN = 0x0100, 0x28, 0x0D


def msaa(popup):
    """The menu items as a screen reader gets them: (name, enabled, checked, selected). (Not chosen by MSAA's default
    action: for a menu item it may click with the real mouse.)"""
    acc = ctypes.c_void_p()
    if oleacc.AccessibleObjectFromWindow(ctypes.c_void_p(popup), ctypes.c_long(-4), ctypes.byref(IID_IAccessible), ctypes.byref(acc)) != 0 or not acc:
        return []
    vtbl = ctypes.cast(acc, ctypes.POINTER(ctypes.POINTER(ctypes.c_void_p)))[0]
    method = lambda i, *args: ctypes.WINFUNCTYPE(ctypes.c_long, ctypes.c_void_p, *args)(vtbl[i])
    count = ctypes.c_long()
    method(8, ctypes.POINTER(ctypes.c_long))(acc, ctypes.byref(count))
    get_name, get_role = method(10, VARIANT, ctypes.POINTER(ctypes.c_void_p)), method(13, VARIANT, ctypes.POINTER(VARIANT))
    get_state = method(14, VARIANT, ctypes.POINTER(VARIANT))
    items = []
    for child in range(1, count.value + 1):
        v = VARIANT(3, 0, 0, 0, VALUE(child))  # VT_I4
        role, state, bstr = VARIANT(), VARIANT(), ctypes.c_void_p()
        get_role(acc, v, ctypes.byref(role))
        if role.val != ROLE_MENUITEM:
            continue
        get_state(acc, v, ctypes.byref(state))
        get_name(acc, v, ctypes.byref(bstr))
        name = ctypes.wstring_at(bstr.value) if bstr.value else ""
        if bstr.value:
            oleaut.SysFreeString(bstr)
        items.append((name, not state.val & STATE_UNAVAILABLE, bool(state.val & STATE_CHECKED), bool(state.val & (STATE_FOCUSED | STATE_HOTTRACKED))))
    method(2)(acc)  # Release
    return items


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


def program_of(pid):
    """The program a process runs (its path, as os.path.normcase gives it); '' when it cannot be read."""
    k = ctypes.windll.kernel32
    k.OpenProcess.restype = w.HANDLE
    h = k.OpenProcess(0x1000, False, pid)  # PROCESS_QUERY_LIMITED_INFORMATION
    if not h:
        return ""
    try:
        buf, n = ctypes.create_unicode_buffer(1024), w.DWORD(1024)
        return os.path.normcase(buf.value) if k.QueryFullProcessImageNameW(h, 0, buf, ctypes.byref(n)) else ""
    finally:
        k.CloseHandle(h)


class PROCESSENTRY32W(ctypes.Structure):
    _fields_ = [("dwSize", w.DWORD), ("cntUsage", w.DWORD), ("th32ProcessID", w.DWORD), ("th32DefaultHeapID", ctypes.c_size_t),
                ("th32ModuleID", w.DWORD), ("cntThreads", w.DWORD), ("th32ParentProcessID", w.DWORD), ("pcPriClassBase", ctypes.c_long),
                ("dwFlags", w.DWORD), ("szExeFile", ctypes.c_wchar * 260)]


def parent_of(pid):
    """The id of the process that started `pid` (Toolhelp32); 0 when it is not found."""
    k = ctypes.windll.kernel32
    k.CreateToolhelp32Snapshot.restype = w.HANDLE
    k.Process32FirstW.argtypes = k.Process32NextW.argtypes = [w.HANDLE, ctypes.POINTER(PROCESSENTRY32W)]
    k.CloseHandle.argtypes = [w.HANDLE]
    snap = k.CreateToolhelp32Snapshot(0x2, 0)  # TH32CS_SNAPPROCESS
    e = PROCESSENTRY32W()
    e.dwSize = ctypes.sizeof(e)
    try:
        ok = k.Process32FirstW(snap, ctypes.byref(e))
        while ok:
            if e.th32ProcessID == pid:
                return e.th32ParentProcessID
            ok = k.Process32NextW(snap, ctypes.byref(e))
        return 0
    finally:
        k.CloseHandle(snap)


def menu_items(tray, again=True, choose=""):
    """Open the tray's menu, read its items as a screen reader gets them (name, enabled, checked), choose the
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
    items = msaa(popup)
    invoked = False
    if choose and any(n.startswith(choose) for n, _, _, _ in items):
        # Down until MSAA says that item is the selected one (the keys pass over the heading and the lines), then
        # Enter: posted to the menu, as its keys come; the real keyboard is not touched.
        for _ in range(2 * len(items)):
            now = msaa(popup)
            if any(sel and n.startswith(choose) for n, _, _, sel in now):
                invoked = bool(u.PostMessageW(popup, WM_KEYDOWN, VK_RETURN, 0))
                break
            u.PostMessageW(popup, WM_KEYDOWN, VK_DOWN, 0)
            time.sleep(0.05)
    if not invoked:
        u.PostMessageW(tray, WM_CANCELMODE, 0, 0)
    wait(lambda: not windows_of("#32768", mine) or None, 5)
    return [(n, on, checked) for n, on, checked, _ in items], invoked


if u.FindWindowW("DoppeldeskTray", None) or windows_of("DoppeldeskWatch"):
    sys.exit("a doppel tray or doppel watch is already running; close it first (this test counts and closes viewers)")
tray_p = subprocess.Popen([DOPPEL, "tray"])
c, ours = None, []
try:
    tray = wait(lambda: u.FindWindowW("DoppeldeskTray", None) or None, 10)
    check("the icon is in the notification area", wait(lambda: icon_shown(tray) or None, 5))
    second = subprocess.run([DOPPEL, "tray"], timeout=10)
    check("a second tray quits at once", second.returncode == 0 and tray_p.poll() is None)

    items, _ = menu_items(tray)
    names = [n for n, _, _ in items]
    # The tray speaks Korean or English (crates/doppel/src/text.rs): either is right here.
    check("no session: the menu says so, greyed", any(n in ("돌고 있는 세션 없음", "No sessions running") and not on for n, on, _ in items), str(items))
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
    check("the session is read with its agent, work and backend", len(mine) == 1 and (("숨은 데스크탑" in mine[0] and "작업 중" in mine[0]) or ("Hidden desktop" in mine[0] and "Working" in mine[0])), str(items))
    # Chosen by its name, it opens the viewer, as "Open the viewer" does (the viewer follows the sessions itself).
    check("the session's line opens the viewer", invoked and wait(lambda: windows_of("DoppeldeskWatch") or None, 10))
    _, again = menu_items(tray, choose="tray-test, ")
    time.sleep(1.5)
    check("chosen again with the viewer open: still one viewer", again and len(windows_of("DoppeldeskWatch")) == 1)
    # Its process is held (suspended) the moment its window is gone, so the click below comes while it is still
    # ending, as a quick click of a person's can (2026-12-01: that click was taken for one during its start, dropped).
    # Only a viewer this test's tray started is held; resumed after, and ended if it is still there then.
    k32 = ctypes.windll.kernel32
    k32.OpenProcess.restype = w.HANDLE
    k32.WaitForSingleObject.argtypes = [w.HANDLE, w.DWORD]
    k32.TerminateProcess.argtypes = [w.HANDLE, w.UINT]
    nt = ctypes.windll.ntdll
    nt.NtSuspendProcess.argtypes = nt.NtResumeProcess.argtypes = [w.HANDLE]
    first = windows_of("DoppeldeskWatch")
    # PROCESS_SUSPEND_RESUME | SYNCHRONIZE | PROCESS_TERMINATE. Opened before its parent is read: while a handle to it
    # is open, its id is given to no other process, so the parent read is this process's.
    procs = [(pid, k32.OpenProcess(0x0800 | 0x100000 | 0x0001, False, pid)) for pid in map(pid_of, first)]
    parents = [parent_of(pid) if p else 0 for pid, p in procs]
    mine = bool(procs) and all(parent == tray_p.pid for parent in parents)
    check("the viewer to be held is this test's tray's child", mine, "viewers %s, parents %s, tray %d" % ([pid for pid, _ in procs], parents, tray_p.pid))
    if not mine:
        for _, p in procs:
            if p:
                k32.CloseHandle(p)
        procs = []
    for h in first:
        u.PostMessageW(h, WM_CLOSE, 0, 0)
    # Gone before the click: a window still there would be counted as the one the click opened.
    gone = wait(lambda: not any(u.IsWindow(h) for h in first) or None, 10, step=0.001)
    try:
        held = [nt.NtSuspendProcess(p) == 0 for _, p in procs]
        check("the first viewer closes", gone and not windows_of("DoppeldeskWatch"))
        running = [k32.WaitForSingleObject(p, 0) == 0x102 for _, p in procs]  # WAIT_TIMEOUT: still running
        # Else the case is not tried: the click would come with nothing ending.
        check("its process is held while still ending", procs and all(held) and all(running), "held %s, still running %s" % (held, running))
        u.PostMessageW(tray, WM_APP + 1, 0, NIN_SELECT)  # a click on the icon
        check("a click opens the window viewer", wait(lambda: windows_of("DoppeldeskWatch") or None, 10))
    finally:
        for pid, p in procs:
            nt.NtResumeProcess(p)  # also one whose suspension failed or was not reached: nothing to resume then
            if k32.WaitForSingleObject(p, 5000) == 0x102:  # still there 5 s after it was let go: this one is ended
                k32.TerminateProcess(p, 1)
                print("     (the held viewer %d did not end by itself; ended)" % pid, flush=True)
            k32.CloseHandle(p)
    # This test's viewer, told by its program (the build under test; a viewer the person opens is another program's):
    # Quit must close it, and only it is cleaned up after.
    ours = [h for h in windows_of("DoppeldeskWatch") if program_of(pid_of(h)) == os.path.normcase(os.path.abspath(DOPPEL))]
    u.PostMessageW(tray, WM_APP + 1, 0, NIN_SELECT)
    time.sleep(1.5)
    check("another click brings it forward instead of opening a second", len(windows_of("DoppeldeskWatch")) == 1)
    # That viewer stays open: Quit closes it below.

    c.call("session_stop")
    time.sleep(1.5)
    after, _ = menu_items(tray)  # the server still runs: session_stop alone must take it off
    check("a stopped session leaves the menu", not any(n.startswith("tray-test, ") for n, _, _ in after) and any(n in ("돌고 있는 세션 없음", "No sessions running") for n, _, _ in after), str(after))
    c.p.stdin.close(); c.p.wait(10); c = None

    # Quit, chosen in the menu as a person chooses it (Korean or English).
    _, quit_ = menu_items(tray, choose="끝내기" if any(n == "끝내기" for n, _, _ in after) else "Quit")
    tray_p.wait(10)
    check("quitting takes the icon away", quit_ and tray_p.returncode == 0 and not icon_shown(tray))
    check("quitting closes the viewer too", wait(lambda: not any(u.IsWindow(h) for h in ours) or None, 10))
finally:
    if c:
        c.call("session_stop"); c.p.stdin.close(); c.p.wait(10)
    if tray_p.poll() is None:
        tray_p.kill()
    for h in ours:  # this test's own viewer only, if it is still there
        if u.IsWindow(h):
            u.PostMessageW(h, WM_CLOSE, 0, 0)
print("tray", "ok" if results and all(results) else "FAILED")
sys.exit(0 if results and all(results) else 1)
