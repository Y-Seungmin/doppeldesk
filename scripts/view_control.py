"""Control from `doppel view`, end to end without touching the real keyboard or mouse: doppel view runs inside a
pseudo console (ConPTY, what Windows Terminal itself uses), and this script types into it the bytes a terminal sends
for keys and mouse clicks. A hidden session shows the test form; the checks read the form back through MCP.
Run after `cargo build --release`:
  python scripts/view_control.py hidden     hidden desktop (default; nothing appears)
  python scripts/view_control.py sandbox    Windows Sandbox (opens a Sandbox window, ~1 minute)"""
import ctypes, json, os, re, sys, threading, time
from ctypes import wintypes as w

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_sandbox import Client, agent_mailbox  # noqa: E402
import mcp_tools  # noqa: E402

from mcp_sandbox import DOPPEL  # noqa: E402  (DOPPEL_EXE picks another build, as for the MCP server)
# mcp_tools reads the same argument for where its form saves; it only knows "sandbox" and anything else.
BACKEND = sys.argv[1] if len(sys.argv) > 1 else "hidden"
MB = None  # the session's mailbox, known once it started
COLS, ROWS, CELL = 140, 42, (10, 20)
k32 = ctypes.windll.kernel32
ok = True


def check(name, cond, detail=""):
    global ok
    ok &= bool(cond)
    print("%-4s %s %s" % ("ok" if cond else "FAIL", name, detail), flush=True)


class COORD(ctypes.Structure):
    _fields_ = [("X", ctypes.c_short), ("Y", ctypes.c_short)]


class STARTUPINFOEX(ctypes.Structure):
    _fields_ = [("StartupInfo", ctypes.c_byte * 104), ("lpAttributeList", ctypes.c_void_p)]


class PROCESS_INFORMATION(ctypes.Structure):
    _fields_ = [("hProcess", w.HANDLE), ("hThread", w.HANDLE), ("dwProcessId", w.DWORD), ("dwThreadId", w.DWORD)]


class Pty:
    """doppel view in a ConPTY; answers its cell-size query as a terminal with 10x20 cells would."""

    def __init__(self, cmd):
        k32.CreatePseudoConsole.argtypes = [COORD, w.HANDLE, w.HANDLE, w.DWORD, ctypes.POINTER(ctypes.c_void_p)]
        in_r, in_w, out_r, out_w = w.HANDLE(), w.HANDLE(), w.HANDLE(), w.HANDLE()
        k32.CreatePipe(ctypes.byref(in_r), ctypes.byref(in_w), None, 0)
        k32.CreatePipe(ctypes.byref(out_r), ctypes.byref(out_w), None, 0)
        self.hpc = ctypes.c_void_p()
        assert k32.CreatePseudoConsole(COORD(COLS, ROWS), in_r, out_w, 0, ctypes.byref(self.hpc)) == 0
        size = ctypes.c_size_t()
        k32.InitializeProcThreadAttributeList(None, 1, 0, ctypes.byref(size))
        attrs = ctypes.create_string_buffer(size.value)
        k32.InitializeProcThreadAttributeList(attrs, 1, 0, ctypes.byref(size))
        k32.UpdateProcThreadAttribute.argtypes = [ctypes.c_void_p, w.DWORD, ctypes.c_size_t, ctypes.c_void_p, ctypes.c_size_t, ctypes.c_void_p, ctypes.c_void_p]
        k32.UpdateProcThreadAttribute(attrs, 0, 0x20016, self.hpc, ctypes.sizeof(ctypes.c_void_p), None, None)  # PSEUDOCONSOLE
        si = STARTUPINFOEX(); ctypes.memmove(si.StartupInfo, ctypes.byref(ctypes.c_ulong(ctypes.sizeof(si))), 4)
        # STARTF_USESTDHANDLES with no handles: the child gets the pseudo console, not this script's redirected pipes.
        ctypes.memmove(ctypes.addressof(si.StartupInfo) + 60, ctypes.byref(ctypes.c_ulong(0x100)), 4)
        si.lpAttributeList = ctypes.cast(attrs, ctypes.c_void_p).value
        self.pi = PROCESS_INFORMATION()
        cmdline = ctypes.create_unicode_buffer(cmd)
        assert k32.CreateProcessW(None, cmdline, None, None, False, 0x00080000, None, None, ctypes.byref(si), ctypes.byref(self.pi))
        self.in_w, self.out_r, self.out = in_w, out_r, bytearray()
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        buf, n = ctypes.create_string_buffer(65536), w.DWORD()
        while k32.ReadFile(self.out_r, buf, 65536, ctypes.byref(n), None) and n.value:
            chunk = buf.raw[:n.value]
            self.out += chunk
            if b"\x1b[16t" in chunk:
                self.send("\x1b[6;%d;%dt" % (CELL[1], CELL[0]))

    def send(self, s):
        data, n = s.encode(), w.DWORD()
        k32.WriteFile(self.in_w, data, len(data), ctypes.byref(n), None)

    def text(self):
        return self.out.decode("utf-8", "replace")

    def alive(self):
        return k32.WaitForSingleObject(self.pi.hProcess, 0) == 0x102

    def close(self):
        k32.ClosePseudoConsole(self.hpc)


def cell_of(x, y):
    """Terminal cell (1-based) whose middle shows desktop pixel (x, y), from the frame the viewer last showed."""
    live = json.load(open(os.path.join(MB, "live.json")))
    px, py = x * live["width"] / live["screen_width"], y * live["height"] / live["screen_height"]
    return int(px // CELL[0]) + 1, int(py // CELL[1]) + 1


def main():
    global ok
    c = Client()
    if BACKEND == "sandbox":
        assert not mcp_tools.sandbox_running(), "close the running Windows Sandbox first"
    r, _ = c.call("session_start", backend=BACKEND, network=False)
    global MB
    MB = agent_mailbox(BACKEND)
    check("session starts (%s)" % BACKEND, not r.get("isError"), r["content"][0]["text"].splitlines()[-1])
    if BACKEND == "sandbox":
        time.sleep(5)  # let the desktop finish drawing
    c.call("launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command", mcp_tools.FORM])
    time.sleep(4)
    pty = Pty('"%s" view' % DOPPEL)
    check("viewer shows frames in the pseudo console", mcp_tools.wait(lambda: "frame" in pty.text(), 10))
    check("it starts watching only", "take control" in pty.text())

    pty.send("typed while watching")
    time.sleep(1)
    tree = c.call("ui_tree", window="doppel typing test")[0]["content"][0]["text"]
    check("watching does not pass keys on", "typed while watching" not in tree)

    # Where things are, read before taking control: in control the agent is stopped and cannot look.
    f = mcp_tools.form(c)[0]
    tree = c.call("ui_tree", window="doppel typing test")[0]["content"][0]["text"]
    bx, by, bw, bh = map(int, re.search(r'Button "Done".*\[(\d+),(\d+),(\d+),(\d+)\]', tree).groups())
    strip = c.call("ui_tree", window="doppel typing test", find="drag strip")[0]["content"][0]["text"]
    sx, sy, sw, sh = map(int, re.search(r'"drag strip".*\[(\d+),(\d+),(\d+),(\d+)\]', strip).groups())

    def control(on):
        """ctrl+] and wait for the status line; leaving control hands back, so wait until the agent may act again."""
        pty.send("\x1d")
        seen = mcp_tools.wait(lambda: (pty.text().rfind("CONTROL of") > pty.text().rfind("take control")) == on, 3)
        if not on:
            c.call("hand_off", wait_s=5)
        return seen

    check("ctrl+] switches to control", control(True))
    r = c.call("list_windows")[0]
    check("in control the agent is refused", r.get("isError") and "the person has control" in r["content"][0]["text"])

    # Click into the text box through the picture, then type with Enter, Korean and an arrow key.
    col, row = cell_of(f["x"] + f["w"] // 2, f["y"] + f["h"] // 2)
    pty.send("\x1b[<0;%d;%dM\x1b[<0;%d;%dm" % (col, row, col, row))
    pty.send("from the viewer\r한글 줄\x1b[D!")
    time.sleep(2)
    check("ctrl+] again hands back", control(False))
    want = "from the viewer\r\n한글 !줄"
    got = mcp_tools.wait(lambda: want in c.call("ui_tree", window="doppel typing test")[0]["content"][0]["text"].replace("\\r\\n", "\r\n"), 8)
    value = re.search(r'Edit "" id="\d+" value=("(?:[^"\\]|\\.)*")', c.call("ui_tree", window="doppel typing test")[0]["content"][0]["text"])
    check("click + keys from the viewer reach the text box", got, "got %s" % (value and value.group(1)))

    # Click the Done button through the picture.
    control(True)
    col, row = cell_of(bx + bw // 2, by + bh // 2)
    pty.send("\x1b[<0;%d;%dM\x1b[<0;%d;%dm" % (col, row, col, row))
    time.sleep(1.5)
    control(False)
    check("a click on the picture presses the form's button", mcp_tools.wait(lambda: mcp_tools.form(c, "done clicked"), 5))

    # Drag 300 desktop pixels along the strip at the top of the form: press on one cell, release on another.
    control(True)
    (c0, r0), (c1, r1) = cell_of(sx + 50, sy + sh // 2), cell_of(sx + 350, sy + sh // 2)
    pty.send("\x1b[<0;%d;%dM\x1b[<32;%d;%dM\x1b[<0;%d;%dm" % (c0, r0, (c0 + c1) // 2, r0, c1, r1))
    time.sleep(1.5)
    check("ctrl+] again goes back to watching", control(False))
    title = mcp_tools.wait(lambda: next((x["title"] for x in mcp_tools.windows(c) if x["title"].startswith("dragged")), None), 5)
    share = float(title.split()[1]) if title else 0
    # Cells are 10 px of a scaled-down picture, so the ends land within a cell of the asked points.
    check("a drag on the picture drags on the agent desktop", abs(share * sw - 300) < 30, "%s, %.0f of 300 px" % (title, share * sw))
    pty.send("q")
    check("q quits", mcp_tools.wait(lambda: not pty.alive(), 5))
    pty.close()
    c.call("session_stop"); c.p.stdin.close(); c.p.wait(10)
    print("view control ok" if ok else "view control FAILED"); sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
