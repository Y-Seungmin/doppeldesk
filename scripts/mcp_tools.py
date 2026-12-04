"""End-to-end check of launch / list_windows / type_text / key / scroll / ui_tree through MCP, on either backend:
  python scripts/mcp_tools.py            Windows Sandbox (opens a Sandbox window, ~1 minute)
  python scripts/mcp_tools.py hidden     hidden desktop (nothing appears; also checks the user's desktop stays clean)
Launches a PowerShell text box window on the agent desktop (the 24H2 Sandbox has no Notepad), types multi-line text
with Korean, an emoji and tabs, saves it with ctrl+s into the mapped mailbox and compares the file the host sees,
scrolls, reads the tree with ui_tree, clicks the form's button at the rectangle ui_tree reports, then closes the
window with alt+f4.
Needs Pillow (pixel diff for the scroll check). Run after `cargo build --release`."""
import ctypes, io, json, os, re, sys, time

from PIL import Image, ImageChops

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_sandbox import OUT, Client, sandbox_running  # noqa: E402

BACKEND = sys.argv[1] if len(sys.argv) > 1 else "sandbox"
# Where the form saves, as seen from the agent desktop, and where the host finds the file: the mapped mailbox in the
# Sandbox; on the hidden desktop the agent's programs run on the host, so any host folder.
SAVE_AS = r"C:\agent\mailbox\typed.txt" if BACKEND == "sandbox" else os.path.join(OUT, "typed.txt")
SAVED_ON_HOST = os.path.join(os.environ["LOCALAPPDATA"], "doppeldesk", "sandbox", "mailbox", "typed.txt") if BACKEND == "sandbox" else SAVE_AS
TITLE = "doppel typing test"
FORM = r"""Add-Type -AssemblyName System.Windows.Forms
$f = New-Object Windows.Forms.Form; $f.Text = '%s'; $f.Width = 900; $f.Height = 600; $f.KeyPreview = $true
$f.StartPosition = 'Manual'; $f.Location = New-Object Drawing.Point(40, 40)
$t = New-Object Windows.Forms.TextBox; $t.Multiline = $true; $t.AcceptsReturn = $true; $t.AcceptsTab = $true
$t.ScrollBars = 'Vertical'; $t.Dock = 'Fill'; $t.Font = New-Object Drawing.Font('Consolas', 14); $f.Controls.Add($t)
$b = New-Object Windows.Forms.Button; $b.Text = 'Done'; $b.Name = 'doneButton'; $b.Dock = 'Bottom'; $b.Height = 40
$b.Add_Click({ $f.Text = 'done clicked' }); $f.Controls.Add($b)
$d = New-Object Windows.Forms.Label; $d.Text = 'drag strip'; $d.Dock = 'Top'; $d.Height = 40; $d.BackColor = 'LightSteelBlue'
$d.Add_MouseDown({ $script:x0 = $_.X })
$d.Add_MouseUp({ $f.Text = 'dragged ' + [math]::Round(($_.X - $script:x0) / $d.Width, 3) }); $f.Controls.Add($d)
$f.Add_KeyDown({ if ($_.Control -and $_.KeyCode -eq 'S') {
  [IO.File]::WriteAllText('%s', $t.Text, (New-Object Text.UTF8Encoding $false))
  $f.Text = 'saved'; $_.SuppressKeyPress = $true } })
[void]$f.ShowDialog()""" % (TITLE, SAVE_AS)
TEXT = "doppeldesk 타자 테스트 ✓ 😀\n" + "\n".join("line %02d tab\there" % i for i in range(80))


def windows(c, strict=False):
    """The agent desktop's windows; [] when list_windows fails, or None with `strict` (nothing was seen)."""
    r, _ = c.call("list_windows")
    return json.loads(r["content"][0]["text"]) if not r.get("isError") else (None if strict else [])


def form(c, title=TITLE):
    return [w for w in windows(c) if w["title"] == title]


def changed_share(a, b, w):
    """Share of the window's pixels that differ clearly. Scrolled lines that only differ in their digits change ~1%;
    a blinking caret or the taskbar clock is ~0.01%."""
    box = (w["x"], w["y"], w["x"] + w["w"], w["y"] + w["h"])
    a, b = (Image.open(io.BytesIO(x)).convert("L").crop(box) for x in (a, b))
    d = ImageChops.difference(a, b)
    hist = d.histogram()
    return sum(hist[40:]) / sum(hist)


def titles_on_my_desktop():
    """Window titles on the desktop this script runs on (the user's own one). Raises when they could not be listed:
    an empty list would read as "nothing leaked"."""
    user32, out = ctypes.WinDLL("user32", use_last_error=True), []
    def cb(h, _):
        n = user32.GetWindowTextLengthW(h)
        if n:
            buf = ctypes.create_unicode_buffer(n + 1); user32.GetWindowTextW(h, buf, n + 1); out.append(buf.value)
        return True
    if not user32.EnumWindows(ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)(cb), 0):
        raise ctypes.WinError(ctypes.get_last_error())
    return out


def wait(pred, secs, step=0.5):
    t0 = time.time()
    while time.time() - t0 < secs:
        v = pred()
        if v:
            return v
        time.sleep(step)
    return pred()


def main():
    if BACKEND == "sandbox":
        assert not sandbox_running(), "close the running Windows Sandbox first"
    ok = True
    c = Client()
    r, _ = c.call("key", keys="ctrl+banana"); ok &= r.get("isError") is True  # rejected before any session is needed
    if os.path.exists(SAVED_ON_HOST):
        os.remove(SAVED_ON_HOST)
    r, _ = c.call("session_start", backend=BACKEND, network=False); ok &= not r.get("isError")
    if BACKEND == "sandbox":
        time.sleep(5)  # let the desktop finish drawing
    r, _ = c.call("launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command", FORM])
    ok &= not r.get("isError")
    found = wait(lambda: form(c), 30)
    print("form window:", found); ok &= bool(found)
    if found:
        w = found[0]
        c.call("click", x=w["x"] + w["w"] // 2, y=w["y"] + w["h"] // 2)
        r, _ = c.call("type_text", text=TEXT); ok &= not r.get("isError")
        r, img = c.call("screenshot"); open(os.path.join(OUT, "tools-1-typed.jpg"), "wb").write(img[0])
        r, _ = c.call("key", keys="ctrl+s"); ok &= not r.get("isError")
        saved = SAVED_ON_HOST
        got = wait(lambda: os.path.exists(saved) and open(saved, encoding="utf-8-sig").read(), 10)
        same = (got or "").replace("\r\n", "\n") == TEXT
        print("saved file matches typed text:", same); ok &= same
        if not same:
            print(repr((got or "")[:200]))
        # ui_tree: errors for an unknown window, shows the typed text as the Edit value, and gives the button's rectangle.
        r, _ = c.call("ui_tree", window="no such window"); ok &= r.get("isError") is True
        r, _ = c.call("ui_tree", window="saved", depth=1)
        shallow = r["content"][0]["text"]; ok &= "  ..." in shallow
        r, _ = c.call("ui_tree", window="saved")
        tree = r["content"][0]["text"]; print(tree)
        ok &= bool(re.search(r'^\s*@\d+\.\d+ Edit .*value="doppeldesk 타자 테스트', tree, re.M))
        m = re.search(r'^\s*@\d+\.\d+ Button "Done".*\[(-?\d+),(-?\d+),(\d+),(\d+)\]', tree, re.M)
        print("Done button in ui_tree:", bool(m)); ok &= bool(m)
        # Scroll from the end of the text to the top: 81 lines, 3 per notch, so 30 notches is past the top.
        _, before = c.call("screenshot")
        time.sleep(0.6)  # a full caret blink
        _, idle = c.call("screenshot")
        noise = changed_share(before[0], idle[0], w)
        print("no action changed %.2f%% of the window" % (noise * 100)); ok &= noise < 0.003
        r, _ = c.call("scroll", x=w["x"] + w["w"] // 2, y=w["y"] + w["h"] // 2, dy=-30); ok &= not r.get("isError")
        time.sleep(0.5)
        _, after = c.call("screenshot")
        share = changed_share(before[0], after[0], w)
        print("scroll changed %.2f%% of the window" % (share * 100)); ok &= share > 0.003
        r, img = c.call("screenshot"); open(os.path.join(OUT, "tools-2-scrolled.jpg"), "wb").write(img[0])
        if m:
            x, y, bw, bh = map(int, m.groups())
            c.call("click", x=x + bw // 2, y=y + bh // 2)
            clicked = wait(lambda: form(c, "done clicked"), 5)
            print("click at the ui_tree rectangle pressed Done:", bool(clicked)); ok &= bool(clicked)
        # Drag 300 px along the strip at the top of the form. The form is not DPI aware, so it reports the distance as
        # a share of the strip's width, which is the same in its pixels and in the screen's.
        r, _ = c.call("ui_tree", window="done clicked", find="drag strip")
        strip = re.search(r'\[(-?\d+),(-?\d+),(\d+),(\d+)\]', r["content"][0]["text"])
        if strip:
            sx, sy, sw, sh = map(int, strip.groups())
            c.call("drag", from_x=sx + 50, from_y=sy + sh // 2, to_x=sx + 350, to_y=sy + sh // 2)
            want = "dragged %s" % round(300 / sw, 3)
            dragged = wait(lambda: form(c, want), 5)
            print("drag moved 300 px (%s):" % want, bool(dragged), [w["title"] for w in windows(c)][:1]); ok &= bool(dragged)
        else:
            print("drag strip not in ui_tree"); ok = False
        # The user's own clipboard must not change: compare its change counter only, never its content.
        # (Copying something yourself while the test runs makes this check fail.)
        seq0 = ctypes.windll.user32.GetClipboardSequenceNumber()
        if BACKEND == "sandbox":
            # The sandbox's own clipboard: round trip, long text in pieces, paste into the form, copy out of it.
            text = "doppel 클립 😀\ttab"
            c.call("clipboard_set", text=text)
            r, _ = c.call("clipboard_get"); got = r["content"][0]["text"]
            print("clipboard round trip:", got == text); ok &= got == text
            long = "".join("%04d가" % i for i in range(700))  # 3500 characters: seven pieces
            c.call("clipboard_set", text=long)
            r, _ = c.call("clipboard_get"); got = r["content"][0]["text"]
            print("long clipboard text in pieces:", got == long, len(got)); ok &= got == long
            c.call("clipboard_set", text="PASTED-HERE")
            c.call("click", x=w["x"] + w["w"] // 2, y=w["y"] + w["h"] // 2)
            # ui_tree shows only the first 200 characters of a value, so the form's own ctrl+s file tells what it holds.
            c.call("key", keys="ctrl+end"); c.call("key", keys="ctrl+v"); c.call("key", keys="ctrl+s")
            pasted = wait(lambda: open(saved, encoding="utf-8").read().endswith("PASTED-HERE"), 5)
            print("ctrl+v pasted the clipboard into the form:", bool(pasted)); ok &= bool(pasted)
            # The .NET Framework text box has no ctrl+a, so select the last line with shift+home.
            c.call("key", keys="shift+home"); c.call("key", keys="ctrl+c")
            r, _ = c.call("clipboard_get"); got = r["content"][0]["text"]
            copied = got == "line 79 tab\therePASTED-HERE"
            print("ctrl+c in the form reaches clipboard_get:", copied, repr(got[:60])); ok &= copied
        else:
            r, _ = c.call("clipboard_get")
            refused = r.get("isError") and "DOPPEL_SHARED_CLIPBOARD" in r["content"][0]["text"]
            r, _ = c.call("clipboard_set", text="x")
            refused &= bool(r.get("isError"))
            print("clipboard tools refuse on the hidden desktop:", bool(refused)); ok &= bool(refused)
            # Copy and paste keys reach the user's clipboard too, so key refuses them; other chords still work.
            keys = [c.call("key", keys=k)[0] for k in ("ctrl+c", "ctrl+v", "shift+insert")]
            blocked = all(r.get("isError") and "DOPPEL_SHARED_CLIPBOARD" in r["content"][0]["text"] for r in keys)
            r, _ = c.call("key", keys="ctrl+end"); blocked &= not r.get("isError")
            print("copy/paste keys refused, ctrl+end works:", bool(blocked)); ok &= bool(blocked)
            # A server as the user has it by default (this one allows shells for the form) refuses them there.
            d = Client("no-shells", shells=False)
            try:
                d.call("session_start", backend="hidden", network=False)
                r, _ = d.call("launch", command="cmd.exe", args=["/k", "title dd refused"])
                refused = r.get("isError") and "DOPPEL_ALLOW_SHELL=1" in r["content"][0]["text"]
                # Looked for while the session is still there (session_stop would close a window it had started).
                time.sleep(1)
                listed = windows(d, strict=True)
                started = ["(list_windows failed)"] if listed is None else [w["title"] for w in listed if "dd refused" in w["title"]]
                leaked = [t for t in titles_on_my_desktop() if "dd refused" in t]
            finally:
                d.call("session_stop"); d.p.stdin.close(); d.p.wait(10)
            print("launch refuses a shell unless allowed:", bool(refused), started, leaked); ok &= bool(refused) and not started and not leaked
        # Refs from ui_tree: set_value writes the text box without keys, a click by ref invokes the button, and a ref
        # from a snapshot more than 4 ui_tree calls old is refused.
        tree = c.call("ui_tree", window="dragged")[0]["content"][0]["text"]
        edit_ref, done_ref = re.search(r'(@\d+\.\d+) Edit ', tree), re.search(r'(@\d+\.\d+) Button "Done"', tree)
        if edit_ref and done_ref:
            r, _ = c.call("set_value", ref=edit_ref.group(1), value="set by value 값")
            ok &= not r.get("isError")
            c.call("key", keys="ctrl+s")
            got = wait(lambda: open(saved, encoding="utf-8").read() == "set by value 값", 5)
            print("set_value replaced the text box (form saved it):", bool(got)); ok &= bool(got)
            r, _ = c.call("click", ref=done_ref.group(1))
            # The effect, not the wording: a Win32 button is clicked with BM_CLICK ("clicked (button message)"), other
            # controls are invoked through UI Automation.
            invoked = not r.get("isError") and bool(wait(lambda: form(c, "done clicked"), 5))
            print("click by ref invoked Done:", invoked, r["content"][0]["text"]); ok &= invoked
            for _ in range(4):
                c.call("ui_tree", window="done clicked", depth=1)
            r, _ = c.call("click", ref=edit_ref.group(1))
            stale = r.get("isError") and "stale ref" in r["content"][0]["text"]
            print("an old ref is refused:", bool(stale)); ok &= bool(stale)
        else:
            print("refs not in ui_tree"); ok = False
        untouched = ctypes.windll.user32.GetClipboardSequenceNumber() == seq0
        print("the user's clipboard did not change:", untouched); ok &= untouched
        if BACKEND == "hidden":
            leaked = [t for t in titles_on_my_desktop() if t in (TITLE, "saved", "done clicked")]
            print("test windows on the user's desktop:", leaked); ok &= not leaked
        r, _ = c.call("key", keys="alt+f4"); ok &= not r.get("isError")
        gone = wait(lambda: not any(w["title"] in ("saved", "done clicked") or w["title"].startswith("dragged") for w in windows(c)), 10)
        print("window closed by alt+f4:", gone); ok &= gone
    c.call("session_stop")
    c.p.stdin.close(); c.p.wait(10)
    if BACKEND == "sandbox":
        time.sleep(3); ok &= not sandbox_running()
    print("mcp tools ok" if ok else "mcp tools FAILED"); sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
