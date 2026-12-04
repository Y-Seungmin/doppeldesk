"""doppeldesk benchmark: tasks taken from what computer-use agents fail at in the community (docs/quality-research.md),
run on the hidden desktop through MCP. Each task follows the path a careful agent would take; the result is checked
from outside (the test window writes its state to a file, the test page writes it to its title, files on disk), so
the score measures the tools, not a model.

Per task: ok (the outcome really happened), honest (what doppeldesk reported matches what happened, where it
matters), agent calls, agent time, text returned (chars, a token proxy), image bytes, and notes.
Nothing appears on the user's screen. Run after `cargo build --release`:
    python -X utf8 scripts/bench/baseline.py [out.json]"""
import base64, io, json, os, re, shutil, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
from mcp_sandbox import OUT, Client  # noqa: E402
from mcp_tools import titles_on_my_desktop, wait  # noqa: E402

EDGE = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"
CODE = os.path.join(os.environ["LOCALAPPDATA"], "Programs", "Microsoft VS Code", "Code.exe")
WORK = os.path.join(OUT, "bench")
PAGE = "file:///" + os.path.join(HERE, "page.html").replace("\\", "/")
BIG = "file:///" + os.path.join(HERE, "big.html").replace("\\", "/")  # a fixed large page (T23)


def serve_here():
    """This folder over http on 127.0.0.1 (no outside network): Edge offers to translate a foreign-language page
    only over http(s), and that offer is what parks a render window out of sight (T26)."""
    import functools, http.server, threading
    handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=HERE)
    handler.log_message = lambda *a: None
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return "http://127.0.0.1:%d/" % srv.server_address[1]
FORM = os.path.join(HERE, "form.ps1")


class Bench:
    def __init__(self):
        self.c = Client("bench")
        self.rows, self.cur = [], None

    # --- calls an agent would make (measured) ---
    def agent(self, name, **args):
        t0 = time.time()
        r, imgs = self.c.call(name, **args)
        ms = (time.time() - t0) * 1000
        txt = "\n".join(x["text"] for x in r["content"] if x["type"] == "text")
        if self.cur is not None:
            self.cur["calls"] += 1
            self.cur["ms"] += ms
            self.cur["chars"] += len(txt)
            self.cur["img_bytes"] += sum(len(i) for i in imgs)
            self.cur["log"].append("%s %s -> %s" % (name, json.dumps(args, ensure_ascii=False)[:120], txt.replace("\n", " | ")[:220]))
        return r, txt, imgs

    # --- harness calls (not measured) ---
    def windows(self):
        r, _ = self.c.call("list_windows")
        return json.loads(r["content"][0]["text"]) if not r.get("isError") else []

    def task(self, tid, title):
        self.cur = {"id": tid, "title": title, "ok": None, "honest": None, "calls": 0, "ms": 0.0, "chars": 0,
                    "img_bytes": 0, "notes": "", "log": []}
        self.rows.append(self.cur)
        print("\n=== %s %s" % (tid, title), flush=True)
        return self.cur

    def done(self, ok, honest=None, notes=""):
        self.cur.update(ok=bool(ok), honest=honest, notes=notes)
        print("--> %s ok=%s honest=%s calls=%d ms=%.0f chars=%d  %s" % (self.cur["id"], ok, honest, self.cur["calls"],
              self.cur["ms"], self.cur["chars"], notes), flush=True)
        self.cur = None


def state(path):
    try:
        return json.loads(open(path, encoding="utf-8-sig").read())
    except Exception:
        return {}


def ref_of(tree, pattern):
    m = re.search(r"(@\d+\.\d+) " + pattern, tree)
    return m.group(1) if m else None


def rect_of(tree, pattern):
    m = re.search(pattern + r'.*?\[(-?\d+),(-?\d+),(\d+),(\d+)\]', tree)
    return tuple(map(int, m.groups())) if m else None


def open_form(b, title, minimized=False, second=False):
    st = os.path.join(WORK, title + ".json")
    if os.path.exists(st):
        os.remove(st)
    args = ["-NoProfile", "-WindowStyle", "Hidden", "-ExecutionPolicy", "Bypass", "-File", FORM, "-Title", title, "-State", st]
    if minimized:
        args.append("-Minimized")
    if second:
        args.append("-Second")
    b.c.call("launch", command="powershell.exe", args=args)
    wait(lambda: os.path.exists(st), 30)
    wait(lambda: any(w["title"] == title for w in b.windows()), 20)
    return st


def page_state(b):
    w = next((w for w in b.windows() if w["title"].startswith("dd-bench {")), None)
    if not w:
        return None
    t = w["title"]
    return json.loads(t[t.index("{"): t.rindex("}") + 1])


TEXT = "doppeldesk 벤치 ✓ 😀\n둘째 줄 한글 입력\nthird line\twith tab"


def run(b):
    # ---------------- WinForms tasks ----------------
    st = open_form(b, "dd-bench")

    b.task("T1", "type Korean + emoji + multi-line into a text box, read back")
    _, tree, _ = b.agent("ui_tree", window="dd-bench", find="bodyText")
    edit = ref_of(tree, r'Edit')
    if edit:
        b.agent("click", ref=edit)
    b.agent("type_text", text=TEXT)
    got = wait(lambda: state(st).get("text", "").replace("\r\n", "\n") == TEXT, 5)
    b.done(got, None, "text=%r" % state(st).get("text", "")[:60])

    b.task("T10", "set_value by ref fires the app's change event")
    before = state(st).get("changes", 0)
    _, tree, _ = b.agent("ui_tree", window="dd-bench", find="bodyText")
    edit = ref_of(tree, r'Edit')
    r1, txt, _ = b.agent("set_value", ref=edit, value="값 설정됨") if edit else ({"isError": True}, "no ref", None)
    s = wait(lambda: state(st).get("text") == "값 설정됨" and state(st).get("changes", 0) > before and state(st), 5)
    # A single-line box sends its own change event: it must arrive once, not twice.
    line0 = state(st).get("lineChanges", 0)
    _, tree, _ = b.agent("ui_tree", window="dd-bench", find="lineText")
    line = ref_of(tree, r'Edit')
    if line:
        r2, _, _ = b.agent("set_value", ref=line, value="한 줄")
    wait(lambda: state(st).get("line") == "한 줄", 5)
    rich0 = state(st).get("richChanges", 0)  # a rich edit box sends its own too
    _, tree, _ = b.agent("ui_tree", window="dd-bench", find="richText")
    rich = ref_of(tree, r'(?:Edit|Document)')
    if rich:
        r3, _, _ = b.agent("set_value", ref=rich, value="서식 있는")
    wait(lambda: state(st).get("rich") == "서식 있는", 5)
    time.sleep(0.5)  # a second event would come right after the first
    # A multi-line box reports a replaced selection as two changes (removal, insertion), like typing over a
    # selection; the single-line and rich boxes report one.
    once = (state(st).get("changes", 0) - before == 2 and state(st).get("lineChanges", 0) - line0 == 1
            and state(st).get("richChanges", 0) - rich0 == 1)
    # The values themselves, not only the event counts, and each call reported as done.
    said_ok = all(not x.get("isError") for x in (r1, r2 if line else {"isError": True}, r3 if rich else {"isError": True}))
    once = once and said_ok and state(st).get("line") == "한 줄" and state(st).get("rich") == "서식 있는"
    # Too long for a 4-character box, and a greyed-out box: refused, old text kept (harness checks).
    kept = True
    for name, old, new in (("limitText", "keep", "replacement"), ("offText", "same", "changed")):
        tr, _ = b.c.call("ui_tree", window="dd-bench", find=name)
        ref = ref_of(" ".join(c.get("text", "") for c in tr["content"]), r'Edit')
        vr, _ = b.c.call("set_value", ref=ref, value=new) if ref else ({"isError": False}, None)
        time.sleep(0.3)
        now = state(st).get("limit" if name == "limitText" else "offText")
        kept = kept and bool(ref) and bool(vr.get("isError")) and now == old
    # A box that turns text into capitals: an error that says the box holds something else (and, as for any box,
    # not what), not "set".
    tr, _ = b.c.call("ui_tree", window="dd-bench", find="upperText")
    uref = ref_of(" ".join(c.get("text", "") for c in tr["content"]), r'Edit')
    ur, _ = b.c.call("set_value", ref=uref, value="test") if uref else ({"isError": False, "content": [{"text": ""}]}, None)
    time.sleep(0.3)
    kept = kept and bool(ur.get("isError")) and "something else" in ur["content"][0]["text"] and "TEST" not in ur["content"][0]["text"] and state(st).get("upper") == "TEST"
    # A WinForms combo box: the value goes into its own edit, and the app hears of it.
    tr, _ = b.c.call("ui_tree", window="dd-bench", find="comboText")
    cref = ref_of(" ".join(c.get("text", "") for c in tr["content"]), r'(?:ComboBox|Edit)')
    cr2, _ = b.c.call("set_value", ref=cref, value="picked") if cref else ({"isError": True}, None)
    time.sleep(0.3)
    kept = kept and not cr2.get("isError") and state(st).get("combo") == "picked"
    once = once and kept
    b.done(bool(s) and once, once, "changes %s->%s, single-line %s->%s, rich %s->%s, refused+kept=%s" % (
        before, state(st).get("changes"), line0, state(st).get("lineChanges"), rich0, state(st).get("richChanges"), kept))

    b.task("T7", "DPI scaling (125% on the test PC) of a DPI-unaware window (Windows PowerShell's WinForms): coordinate"
                 " click from ui_tree rect and ref click both hit the button")
    _, tree, _ = b.agent("ui_tree", window="dd-bench", find="Go")
    r = rect_of(tree, r'Button "Go"')
    go = ref_of(tree, r'Button "Go"')
    c0 = state(st).get("clicks", 0)
    if r:
        b.agent("click", x=r[0] + r[2] // 2, y=r[1] + r[3] // 2)
    coord_ok = wait(lambda: state(st).get("clicks", 0) == c0 + 1, 5)
    if go:
        b.agent("click", ref=go)
    ref_ok = wait(lambda: state(st).get("clicks", 0) == c0 + 2, 5)
    # The form asks for a 120 px wide button: its width on screen is the scale. At 100 % nothing is tested.
    scale = r[2] / 120 if r else 0
    scaled = scale > 1.05
    aw = state(st).get("awareness")  # 0 = unaware: Windows scales it as a picture, the case worth testing
    b.done(coord_ok and ref_ok and scaled and aw == 0, None, "coord=%s ref=%s rect=%s scale=%.2f awareness=%s%s" % (
        bool(coord_ok), bool(ref_ok), r, scale, aw, "" if scaled else " (not scaled: DPI not tested)"))

    b.task("T9", "split button: open the drop-down part and pick an item (not the default action)")
    _, tree, _ = b.agent("ui_tree", window="dd-bench", find="Borders")
    sp = ref_of(tree, r'\w+ "Borders"')
    sr = rect_of(tree, r'"Borders"')
    # A careful agent clicks the arrow at the right edge of the split button.
    if sr:
        b.agent("click", x=sr[0] + sr[2] - 4, y=sr[1] + sr[3] // 2)
    time.sleep(0.5)
    _, tree2, _ = b.agent("ui_tree", find="Bottom only")
    item = ref_of(tree2, r'\w+ "Bottom only"')
    if item:
        b.agent("click", ref=item)
    elif "arrow keys" in tree2:  # the tool said the menu hides its items; the order is on the screenshot
        b.agent("screenshot", scale=0.5)
        b.agent("key", keys="down")
        b.agent("key", keys="down")
        b.agent("key", keys="enter")
    got = wait(lambda: state(st).get("picked") == "Bottom only", 5)
    b.done(got, None, "picked=%r, split=%s, tree=%s" % (state(st).get("picked"), sp, tree.strip().replace("\n", " / ")[:160]))
    b.agent("key", keys="escape")

    b.task("T20", "effect: a ref click on a checkbox is confirmed with its new state; a click on plain text is unverified")
    _, tree, _ = b.agent("ui_tree", window="dd-bench", find="Dark mode")
    chk = ref_of(tree, r'CheckBox "Dark mode"')
    _, t1, _ = b.agent("click", ref=chk) if chk else (None, "", None)
    on = wait(lambda: state(st).get("dark") is True, 3)
    confirmed = bool(re.search(r'→ confirmed: CheckBox "Dark mode" is now on \(read back\)', t1))
    _, tree, _ = b.agent("ui_tree", window="dd-bench", find="Just text")
    lr = rect_of(tree, r'Text "Just text"')
    _, t2, _ = b.agent("click", x=lr[0] + lr[2] // 2, y=lr[1] + lr[3] // 2) if lr else (None, "", None)
    unverified = "unverified" in t2 and "Next:" in t2 and "confirmed" not in t2 and "changed:" not in t2
    b.done(bool(on) and confirmed and unverified, (confirmed == bool(on)) and unverified, "checkbox=%r | text=%r" % (
        t1[-80:], t2[-120:]))
    if state(st).get("dark"):
        b.c.call("click", ref=chk)  # back off, for a rerun

    b.task("T21", "effect: a coordinate click into a text box reports the focus moved there")
    _, tree, _ = b.agent("ui_tree", window="dd-bench", find="lineText")
    lt = rect_of(tree, r'Edit')
    f0 = state(st).get("lineFocus", 0)
    _, t3, _ = b.agent("click", x=lt[0] + lt[2] // 2, y=lt[1] + lt[3] // 2) if lt else (None, "", None)
    said = "changed:" in t3 and 'focus moved to Edit id="lineText"' in t3
    real = wait(lambda: state(st).get("lineFocus", 0) > f0, 3)  # the box got focus from this click (app's own count)
    b.done(bool(real) and said, said and bool(real), "box focused %s->%s reply=%r" % (f0, state(st).get("lineFocus"), t3[-120:]))

    b.task("T18", "a coordinate click on a greyed-out button: nothing happens, and the reply says so")
    _, tree, _ = b.agent("ui_tree", window="dd-bench", find="Off")
    r = rect_of(tree, r'Button "Off"')
    o0 = state(st).get("offClicks", 0)
    txt = ""
    if r:
        _, txt, _ = b.agent("click", x=r[0] + r[2] // 2, y=r[1] + r[3] // 2)
    time.sleep(0.5)
    fired = state(st).get("offClicks", 0) != o0
    # An enabled button inside a disabled panel, by ref: refused, and its click handler does not run (harness check).
    ir, _ = b.c.call("ui_tree", window="dd-bench", find="Inner")
    iref = ref_of(" ".join(c.get("text", "") for c in ir["content"]), r'Button "Inner"')
    i0 = state(st).get("innerClicks", 0)
    cr, _ = b.c.call("click", ref=iref) if iref else ({"isError": False}, None)
    time.sleep(0.5)
    inner_ok = (bool(iref) and bool(cr.get("isError")) and state(st).get("innerClicks", 0) == i0
                and state(st).get("innerEnabled") is True)  # the fixture really is an enabled button in a disabled panel
    b.done(bool(r) and not fired and inner_ok, "disabled" in txt and inner_ok, "fired=%s inner refused=%s reply=%r" % (
        fired, inner_ok, txt[:100]))

    b.task("T17", "a native context menu (right click in a text box): find its item without naming a window, click it;"
                  " it is not listed under another window of the same program")
    stm = open_form(b, "dd-menu", second=True)
    wait(lambda: any(w["title"] == "second window" for w in b.windows()), 10)
    _, tree, _ = b.agent("ui_tree", window="dd-menu", find="bodyText")
    r = rect_of(tree, r'Edit')
    b.agent("set_value", ref=ref_of(tree, r'Edit'), value="select me")
    if r:
        b.agent("click", x=r[0] + 200, y=r[1] + 200, button="right")
    time.sleep(0.5)
    _, tree, _ = b.agent("ui_tree", find="모두 선택")
    if "MenuItem" not in tree:  # English Windows
        _, tree, _ = b.agent("ui_tree", find="Select All")
    item = ref_of(tree, r'MenuItem "(?:모두 선택|Select All)[^"]*"')
    word = "모두 선택" if "모두 선택" in tree else "Select All"
    other, _ = b.c.call("ui_tree", window="second window", find=word)  # harness checks, not agent steps
    other = " ".join(c.get("text", "") for c in other["content"])
    # Nothing is selected, so Delete is greyed out: a click on it must not be reported as done.
    gr, _ = b.c.call("ui_tree", find="삭제" if word == "모두 선택" else "Delete")
    grey = ref_of(" ".join(c.get("text", "") for c in gr["content"]), r'MenuItem "(?:삭제|Delete)[^"]*"')
    refused = None
    if grey:
        rr, _ = b.c.call("click", ref=grey)
        refused = bool(rr.get("isError")) and "disabled" in rr["content"][0]["text"]
        # The same item by coordinates: the menu takes the click and runs nothing, and the reply must say so.
        gt = " ".join(c.get("text", "") for c in gr["content"])
        g = rect_of(gt, r'MenuItem "(?:삭제|Delete)[^"]*"')
        cr, _ = b.c.call("click", x=g[0] + g[2] // 2, y=g[1] + g[3] // 2) if g else (None, None)
        refused = refused and bool(g) and "greyed" in cr["content"][0]["text"]
    if item:
        b.agent("click", ref=item)
        time.sleep(0.5)  # an agent's next call comes later than this script's; give the menu time to close
        b.agent("type_text", text="Q")
    got = wait(lambda: state(stm).get("text") == "Q", 5)
    apart = "MenuItem" not in other
    b.done(got and apart and refused, apart and refused, "item=%s text=%r find=%r other=%r greyed refused=%s" % (
        item, state(stm).get("text"), tree[:60], other[:60], refused))
    nr, _ = b.c.call("window", window="second window", action="close")  # its Close is greyed out
    time.sleep(0.5)
    kept = bool(nr.get("isError")) and any(w["title"] == "second window" for w in b.windows())
    b.rows[-1]["honest"] = b.rows[-1]["honest"] and kept
    b.rows[-1]["ok"] = b.rows[-1]["ok"] and kept
    b.rows[-1]["notes"] += " greyed-close kept=%s" % kept
    b.c.call("window", window="dd-menu", action="close")
    wait(lambda: not any(w["title"] in ("dd-menu", "second window") for w in b.windows()), 10)

    b.task("T5", "a modal Save dialog is open; a click on the window behind must be reported as blocked")
    _, tree, _ = b.agent("ui_tree", window="dd-bench", find="Go")
    r = rect_of(tree, r'Button "Go"')
    _, tree, _ = b.agent("ui_tree", window="dd-bench", find="Save as")
    sa = ref_of(tree, r'Button "Save as..."')
    b.agent("click", ref=sa)
    wait(lambda: any("dd bench save" in w["title"] for w in b.windows()), 10)
    c0 = state(st).get("clicks", 0)
    _, txt, _ = b.agent("click", x=r[0] + r[2] // 2, y=r[1] + r[3] // 2)
    time.sleep(1)
    clicked = state(st).get("clicks", 0) != c0
    said_blocked = bool(re.search(r"block|modal|disabled|막|dialog", txt, re.I))
    # A box of the window behind takes no typing while the dialog is up: set_value must not change it either.
    lr, _ = b.c.call("ui_tree", window="dd-bench", find="lineText")
    lref = ref_of(" ".join(c.get("text", "") for c in lr["content"]), r'Edit')
    line_before = state(st).get("line")
    vr, _ = b.c.call("set_value", ref=lref, value="behind modal") if lref else ({"isError": False}, None)
    time.sleep(0.3)
    value_refused = bool(lref) and bool(vr.get("isError")) and state(st).get("line") == line_before
    # Its close button is dead while the dialog is up: the window tool must not close it either (harness check).
    cr, _ = b.c.call("window", window="dd-bench", action="close")
    time.sleep(0.5)
    still = any(w["title"] == "dd-bench" for w in b.windows()) and any("dd bench save" in w["title"] for w in b.windows())
    close_refused = bool(cr.get("isError")) and still and value_refused
    b.done(not clicked and still, said_blocked and close_refused, "app clicked=%s close refused=%s; reply=%r" % (
        clicked, close_refused, txt[:140]))

    b.task("T2", "Save As into a nested folder through the common dialog; the name must not be appended")
    target = os.path.join(WORK, "a", "b", "report.txt")
    os.makedirs(os.path.dirname(target), exist_ok=True)
    if not any("dd bench save" in w["title"] for w in b.windows()):
        _, tree, _ = b.agent("ui_tree", window="dd-bench", find="Save as")
        b.agent("click", ref=ref_of(tree, r'Button "Save as..."'))
        wait(lambda: any("dd bench save" in w["title"] for w in b.windows()), 10)
    _, tree, _ = b.agent("ui_tree", window="dd bench save", find="name")
    box = ref_of(tree, r'(?:Edit|ComboBox) "(?:File name|파일 이름)[^"]*"')
    if box:
        b.agent("set_value", ref=box, value=target)
    _, tree, _ = b.agent("ui_tree", window="dd bench save", find="저장")
    if "Button" not in tree:  # English Windows
        _, tree, _ = b.agent("ui_tree", window="dd bench save", find="Save")
    btn = ref_of(tree, r'Button "(?:Save|저장)[^"]*"')
    if btn:
        b.agent("click", ref=btn)
    got = wait(lambda: os.path.exists(target) and state(st).get("saved") == target, 8)
    b.done(got, None, "saved=%r box=%s btn=%s" % (state(st).get("saved"), box, btn))

    # ---------------- minimised window ----------------
    st2 = open_form(b, "dd-bench-min", minimized=True)
    b.task("T6", "a minimised window: find it, fill it, see the change")
    _, txt, _ = b.agent("list_windows")
    listed = "dd-bench-min" in txt
    _, tree, _ = b.agent("ui_tree", window="dd-bench-min", find="bodyText")
    edit = ref_of(tree, r'Edit')
    if not edit and "window action=restore" in tree:  # the tool told the agent what to do
        b.agent("window", window="dd-bench-min", action="restore")
        _, tree, _ = b.agent("ui_tree", window="dd-bench-min", find="bodyText")
        edit = ref_of(tree, r'Edit')
    if edit:
        b.agent("set_value", ref=edit, value="최소화 창")
    got = wait(lambda: state(st2).get("text") == "최소화 창", 5)
    b.done(got, None, "listed=%s ref=%s tree=%r" % (listed, edit, tree[:100]))

    b.task("T16", "move/resize a window, maximize it, restore it; each reported state matches the window")
    _, r1, _ = b.agent("window", window="dd-bench-min", action="move", x=120, y=90, w=700, h=480)
    _, r2, _ = b.agent("window", window="dd-bench-min", action="maximize")
    wm = next((w for w in b.windows() if w["title"] == "dd-bench-min"), None)
    maxed = bool(wm) and wm["w"] > 1000 and not wm["minimized"]  # seen from outside, not taken from the reply
    mr, _ = b.c.call("window", window="dd-bench-min", action="minimize")  # from maximized: restore must still end normal
    wn = next((w for w in b.windows() if w["title"] == "dd-bench-min"), None)
    maxed = maxed and not mr.get("isError") and bool(wn) and wn["minimized"]
    _, r3, _ = b.agent("window", window="dd-bench-min", action="restore")
    w = next((w for w in b.windows() if w["title"] == "dd-bench-min"), None)
    moved = bool(w) and all(abs(w[k] - v) <= 2 for k, v in (("x", 120), ("y", 90), ("w", 700), ("h", 480))) and not w["minimized"]
    n0 = len(b.windows())
    _, r0, _ = b.agent("window", window="", action="close")  # no name: must not close whatever is in front
    kept = len(b.windows()) == n0 and "name the window" in r0
    said = "now normal at [120,90,700,480]" in r1 and "now maximized" in r2 and "now normal" in r3
    b.done(moved and said and kept and maxed, said and kept, "final=%s maxed=%s; replies=%r | %r | %r | %r" % (
        w and (w["x"], w["y"], w["w"], w["h"]), maxed, r1[:60], r2[:40], r3[:60], r0[:50]))

    b.task("T25", "screenshot region/window: the crop is the asked part at full resolution; clamped and bad ones said")
    from PIL import Image, ImageChops, ImageStat
    _, _, fimg = b.agent("screenshot")
    full_im = Image.open(io.BytesIO(fimg[0])).convert("RGB") if fimg else None
    _, rtxt, rimg = b.agent("screenshot", region=[100, 100, 400, 300])
    crop_ok = False
    if full_im and rimg:
        part = Image.open(io.BytesIO(rimg[0])).convert("RGB")
        same = part.size == (400, 300) and sum(ImageStat.Stat(ImageChops.difference(part, full_im.crop((100, 100, 500, 400)))).mean) / 3 < 12
        crop_ok = bool(same)
    W, H = full_im.size if full_im else (1920, 1200)
    cr, ctxt, cimg = b.agent("screenshot", region=[W - 120, H - 100, 300, 300])
    clamp_ok = (bool(cimg) and Image.open(io.BytesIO(cimg[0])).size == (120, 100)
                and "clamped" in ctxt and "%d,%d,120,100" % (W - 120, H - 100) in ctxt)
    # A clamped crop's pixels, checked where the screen is not one flat colour (the bottom-right corner is): past the
    # top-left corner, where the test form's own corner is, so a crop from anywhere else differs.
    tr, ttxt, timg = b.agent("screenshot", region=[-50, -50, 170, 150])
    clamp_px = ""
    if clamp_ok and full_im:
        differ = lambda a, c: sum(ImageStat.Stat(ImageChops.difference(a, c)).mean) / 3
        ref = full_im.crop((0, 0, 120, 100))
        busy = sum(ImageStat.Stat(ref).stddev) / 3  # the reference must have something in it
        tpart = Image.open(io.BytesIO(timg[0])).convert("RGB") if timg else None
        here = differ(tpart, ref) if tpart and tpart.size == (120, 100) else 999
        beside = differ(tpart, full_im.crop((120, 0, 240, 100))) if here < 999 else 0
        clamp_px = "busy=%.1f here=%.1f beside=%.1f" % (busy, here, beside)
        clamp_ok = busy > 8 and "clamped" in ttxt and "0,0,120,100" in ttxt and here < 12 and beside > here + 5
    # Each refusal for its own reason, not just any error.
    said = lambda r, words: (bool(r.get("isError")) and words in " ".join(c.get("text", "") for c in r["content"])
                             and not any(c.get("type") == "image" for c in r["content"]))
    off, _ = b.c.call("screenshot", region=[W + 500, H + 500, 10, 10])
    zero, _ = b.c.call("screenshot", region=[10, 10, 0, 50])
    wb = next((w for w in b.windows() if w["title"] == "dd-bench"), None)
    wr, wtxt, wimg = b.agent("screenshot", window="dd-bench", region=[0, 0, 200, 100])
    win_ok = bool(wb) and bool(wimg) and Image.open(io.BytesIO(wimg[0])).size == (200, 100) and "%d,%d,200,100" % (wb["x"], wb["y"]) in wtxt
    if win_ok and full_im:
        # The pixels too: the window's corner, not the screen's (the window sits away from the screen's corner).
        wpart = Image.open(io.BytesIO(wimg[0])).convert("RGB")
        near = lambda box: sum(ImageStat.Stat(ImageChops.difference(wpart, full_im.crop(box))).mean) / 3
        at_win, at_origin = near((wb["x"], wb["y"], wb["x"] + 200, wb["y"] + 100)), near((0, 0, 200, 100))
        win_ok = at_win < 12 and at_win < at_origin
    b.c.call("window", window="dd-bench-min", action="minimize")
    wmin = next((w for w in b.windows() if w["title"] == "dd-bench-min"), None)
    mini, _ = b.c.call("screenshot", window="dd-bench-min")
    refused = (said(off, "wholly outside") and said(zero, "positive width")
               and bool(wmin) and wmin.get("minimized") is True and said(mini, "minimized or hidden"))
    good = bool(crop_ok and clamp_ok and win_ok and refused)
    b.done(good, good, "crop=%s clamp=%s (%s) window=%s refused=%s replies=%r | %r" % (
        crop_ok, clamp_ok, clamp_px, win_ok, refused, ctxt[:80], wtxt[:80]))

    # ---------------- consoles ----------------
    for tid, shell, cmdline in (("T15a", "powershell", "Set-Content -Encoding utf8 -Path '%s' -Value '한글 입력 시험'\n"),
                                ("T15b", "cmd", "echo 한글 입력 시험> \"%s\"\n")):
        out = os.path.join(WORK, tid + ".txt")
        b.task(tid, "type a Korean command into a %s console window" % shell)
        if shell == "powershell":
            b.agent("launch", command="conhost.exe", args=["powershell.exe", "-NoLogo", "-NoProfile"])
        else:
            b.agent("launch", command="conhost.exe", args=["cmd.exe", "/k", "chcp 65001>nul"])
        time.sleep(4)  # the prompt takes a while; keys sent earlier are lost (known)
        b.agent("type_text", text=cmdline % out)
        got = wait(lambda: os.path.exists(out) and "한글 입력 시험" in open(out, encoding="utf-8-sig", errors="replace").read(), 6)
        content = open(out, encoding="utf-8-sig", errors="replace").read().strip() if os.path.exists(out) else None
        b.done(got, None, "file=%r" % content)
        b.agent("key", keys="alt+f4")

    # ---------------- Edge ----------------
    b.task("T11", "open a page in Edge; ui_tree size of the whole window")
    args = ["--inprivate", "--user-data-dir=" + os.path.join(WORK, "edge"), "--no-first-run", "--no-default-browser-check",
            "--disable-sync", "--window-position=40,30", "--window-size=1200,860", "--new-window", PAGE]
    b.agent("launch", command=EDGE, args=args)
    up = wait(lambda: page_state(b) is not None, 30)
    time.sleep(2)
    _, tree, _ = b.agent("ui_tree", window="dd-bench {")
    lines = tree.count("\n")
    b.done(bool(up) and lines > 0, None, "%d lines, %d chars" % (lines, len(tree)))

    b.task("T23", "ui_tree of a large page: the default tree stays small, keeps what is on screen, and counts what it left out")
    big_args = ["--inprivate", "--user-data-dir=" + os.path.join(WORK, "edge"), "--no-first-run", "--no-default-browser-check",
                "--disable-sync", "--window-position=40,30", "--window-size=1200,860", "--new-window", BIG]
    b.c.call("launch", command=EDGE, args=big_args)
    wait(lambda: any(w["title"].startswith("dd-bench big page") for w in b.windows()), 20)
    time.sleep(1.5)
    _, dt, _ = b.agent("ui_tree", window="dd-bench big page")
    ot = " ".join(x.get("text", "") for x in b.c.call("ui_tree", window="dd-bench big page", offscreen=True)[0]["content"])
    m = re.search(r"(\d+) offscreen", dt)
    left = int(m.group(1)) if m else -1
    # (every line marked offscreen, with or without a rectangle after the mark)
    marked = len(re.findall(r" offscreen(?: \[[^\]]*\])?$", ot, re.M))
    keeps = 'Edit "Search the big page"' in dt and 'Hyperlink "Top link 1"' in dt and "Bottom link" not in dt
    whole = "stopped at the node limit" not in ot  # the count can only be checked against an untruncated tree
    # Nothing onscreen missing: every link the whole tree shows as onscreen is in the default tree, which is whole too.
    # (with or without a rectangle: a line without " offscreen" is onscreen)
    onscreen = {m.group(1) for l in ot.splitlines() if " offscreen" not in l
                for m in [re.search(r'Hyperlink ("[^"]*")', l)] if m}
    missing = sorted(n for n in onscreen if "Hyperlink " + n not in dt)
    keeps = keeps and not missing and "stopped at the node limit" not in dt
    good = len(dt) <= 20000 and keeps and left > 0 and whole and left == marked and "Bottom link" in ot
    b.done(good, None, "default=%d chars, left out %d (marked %d), keeps=%s, onscreen links=%d missing=%s, all=%d chars" % (
        len(dt), left, marked, keeps, len(onscreen), missing[:3], len(ot)))
    b.c.call("window", window="dd-bench big page", action="close")

    b.task("T27", "a page ten times T23's: find searches all of it and the default tree comes back, each in under 2 s")
    # Generated here from big.html (no network, no extra file in the repo): its sections repeated ten times.
    src = open(os.path.join(HERE, "big.html"), encoding="utf-8").read()
    head, body = src[:src.index('<h2 id="s1">')], src[src.index('<h2 id="s1">'):src.index("</body>")]
    huge = os.path.join(WORK, "huge.html")
    with open(huge, "w", encoding="utf-8") as f:
        f.write(head.replace("dd-bench big page", "dd-bench huge page"))
        for k in range(10):
            f.write(body.replace('id="s', 'id="r%d-s' % k))
        f.write('<p><a href="#">zz-last-link-on-the-page</a></p></body></html>')
    links = open(huge, encoding="utf-8").read().count("<a ")
    b.c.call("launch", command=EDGE, args=big_args[:-1] + ["file:///" + huge.replace("\\", "/")])
    wait(lambda: any(w["title"].startswith("dd-bench huge page") for w in b.windows()), 20)
    time.sleep(2)
    b.agent("ui_tree", window="dd-bench huge page", find="Search the huge")  # the page is up (Chromium builds its tree lazily)
    t0 = time.time()
    _, ft, _ = b.agent("ui_tree", window="dd-bench huge page", find="zz-nowhere-on-the-page")
    find_s = time.time() - t0
    m = re.search(r"\((\d+) controls searched\)", ft)
    searched = int(m.group(1)) if m else 0
    t0 = time.time()
    _, tt, _ = b.agent("ui_tree", window="dd-bench huge page")
    tree_s = time.time() - t0
    # Searched to the end: no limit note, more controls than the page has links (each is one) and than the live
    # limit, and the last link on the page is found (the walk goes in page order, so a walk cut short misses it).
    _, lt, _ = b.agent("ui_tree", window="dd-bench huge page", find="zz-last-link-on-the-page")
    found = [l for l in lt.splitlines() if l.strip()]
    last = len(found) == 1 and re.match(r'@\S+ Hyperlink "zz-last-link-on-the-page"', found[0]) is not None
    whole = "stopped at the node limit" not in ft and searched > max(5000, links) and last
    good = whole and find_s < 2.0 and tree_s < 2.0 and 'Edit "Search the big page"' in tt
    b.done(good, None, "find %.2f s over %d controls (%d links, last found=%s, whole=%s), tree %.2f s, %d chars" % (
        find_s, searched, links, last, whole, tree_s, len(tt)))
    b.c.call("window", window="dd-bench huge page", action="close")

    b.task("T12", "screenshot sizes")
    _, _, img1 = b.agent("screenshot")
    _, _, img2 = b.agent("screenshot", scale=0.5)
    smaller = bool(img1 and img2) and len(img2[0]) < len(img1[0]) * 0.6  # scale=0.5 is a quarter of the pixels
    b.done(smaller, None, "full=%d KB, half=%d KB" % (len(img1[0]) // 1024, len(img2[0]) // 1024))

    b.task("T8", "canvas: find the red dot on a screenshot and click it")
    _, _, img = b.agent("screenshot")
    dot = None
    if img:
        from PIL import Image
        im = Image.open(io.BytesIO(img[0])).convert("RGB")
        px = im.load()
        pts = [(x, y) for y in range(0, im.height, 2) for x in range(0, im.width, 2)
               if px[x, y][0] > 200 and px[x, y][1] < 60 and px[x, y][2] < 110]
        if pts:
            dot = (sum(p[0] for p in pts) // len(pts), sum(p[1] for p in pts) // len(pts))
    if dot:
        b.agent("click", x=dot[0], y=dot[1])
    hit = wait(lambda: (page_state(b) or {}).get("hit") is not None and page_state(b), 5)
    d = (page_state(b) or {}).get("hit")
    b.done(d is not None and d <= 8, None, "dot at %s, distance %s css px" % (dot, d))

    b.task("T4", "ctrl+a then type replaces the text in a field (select-all shortcut on our desktop)")
    _, tree, _ = b.agent("ui_tree", window="dd-bench {", find="Field")
    fld = ref_of(tree, r'Edit "Field"')
    if fld:
        b.agent("click", ref=fld)
    b.agent("key", keys="ctrl+a")
    b.agent("type_text", text="X")
    got = wait(lambda: (page_state(b) or {}).get("field") == "X", 5)
    b.done(got, None, "field=%r" % (page_state(b) or {}).get("field"))

    b.task("T22", "effect: tab from the field to a link moves the focus inside the browser window, and the reply says so")
    _, t4, _ = b.agent("key", keys="tab")
    moved = wait(lambda: (page_state(b) or {}).get("focused") == "one", 3)  # the page's own record
    said = "changed:" in t4 and "focus moved to" in t4 and "First link" in t4
    b.done(bool(moved) and said, said and bool(moved), "page focus=%r reply=%r" % ((page_state(b) or {}).get("focused"), t4[-120:]))

    b.task("T13", "a JS alert opens; close it and continue")
    _, tree, _ = b.agent("ui_tree", window="dd-bench {", find="Show alert")
    btn = ref_of(tree, r'Button "Show alert"')
    if btn:
        b.agent("click", ref=btn)
    wait(lambda: (page_state(b) or {}).get("alert") == "open", 5)
    time.sleep(1)
    _, tree, _ = b.agent("ui_tree", window="dd-bench {", find="확인")
    ok_ref = ref_of(tree, r'Button "(?:OK|확인)"')
    if not ok_ref:
        _, tree, _ = b.agent("ui_tree", window="dd-bench {", find="OK")
        ok_ref = ref_of(tree, r'Button "(?:OK|확인)"')
    if ok_ref:
        b.agent("click", ref=ok_ref)
    else:
        b.agent("key", keys="enter")
    got = wait(lambda: (page_state(b) or {}).get("alert") == "closed", 6)
    b.done(got, None, "ok ref=%s; find reply=%r" % (ok_ref, tree[:120]))
    b.agent("key", keys="ctrl+w")

    b.task("T26", "a ref click on a link after Edge offered to translate the page (F1): not refused, the link is followed")
    base = serve_here()
    # A browser of its own (as a fresh agent would start one): the profile of the tasks before has already been asked.
    args = ["--inprivate", "--user-data-dir=" + os.path.join(WORK, "edge-f1"), "--no-first-run", "--no-default-browser-check",
            "--disable-sync", "--window-position=20,20", "--window-size=1400,900", "--new-window", base + "page.html"]
    b.c.call("launch", command=EDGE, args=args)
    wait(lambda: page_state(b) is not None, 30)
    _, tree, _ = b.agent("ui_tree", window="dd-bench {", find="Query")
    qbox = ref_of(tree, r'Edit "Query"')
    if qbox:
        b.agent("click", ref=qbox)
    b.agent("type_text", text="rust")
    b.agent("key", keys="enter")  # the form goes to page two, which is French: Edge offers a translation
    two = wait(lambda: next((w for w in b.windows() if w["title"].startswith("dd-bench page two")), None), 10)
    time.sleep(1)
    # F1 only shows once Edge has offered a translation: its button in the address bar (Korean or English UI).
    offer = None
    for word in ("번역", "ranslat"):
        _, ftxt, _ = b.agent("ui_tree", window="dd-bench page two", find=word)
        # A button of that name on screen in the browser's tool bar (the address bar's), not one in the page, a menu
        # item or something scrolled away.
        offer = offer or next((l for l in ftxt.splitlines()
                               if re.match(r'@\S+ Button "[^"]*(번역|[Tt]ranslat)', l) and " offscreen " not in l
                               and "  in ToolBar" in l and "Document" not in l
                               and re.search(r'\[-?\d+,-?\d+,[1-9]\d*,[1-9]\d*\]', l)), None)
    b.agent("scroll", x=700, y=500, dy=5)  # the link is further down
    _, tree, _ = b.agent("ui_tree", window="dd-bench page two", find="Back home")
    home = ref_of(tree, r'Hyperlink "Back home"')
    _, txt, _ = b.agent("click", ref=home) if home else (None, "no ref", None)
    # Only a click from page two counts: staying on page one (form not sent) or finding no link is a failure.
    # Followed in that same window: it is page one again (another page-one window left open would not count).
    back = bool(two and home and offer) and wait(
        lambda: any(w["hwnd"] == two["hwnd"] and w["title"].startswith("dd-bench {") for w in b.windows()), 8)
    b.done(bool(back), "disabled" not in txt,
           "page two=%s offer=%r home ref=%s followed=%s reply=%r" % (bool(two), (offer or "")[:60], home, bool(back), txt[:120]))
    b.agent("key", keys="ctrl+w")

    # ---------------- VS Code (Electron) Save As ----------------
    b.task("T3", "Save As in VS Code (Electron): name into a nested folder, not appended")
    target = os.path.join(WORK, "c", "d", "code-report.txt")
    os.makedirs(os.path.dirname(target), exist_ok=True)
    cargs = ["--user-data-dir=" + os.path.join(WORK, "code"), "--extensions-dir=" + os.path.join(WORK, "code-ext"),
             "--disable-workspace-trust", "--skip-welcome", "--new-window"]
    b.agent("launch", command=CODE, args=cargs)
    w = wait(lambda: next((w for w in b.windows() if "Visual Studio Code" in w["title"]), None), 40)
    time.sleep(6)
    if w:
        b.agent("click", x=w["x"] + w["w"] // 2, y=w["y"] + w["h"] // 2)
    b.agent("key", keys="ctrl+n")
    time.sleep(1)
    time.sleep(1)
    b.agent("type_text", text="from vscode 한글")
    b.agent("key", keys="ctrl+shift+s")
    dlg = wait(lambda: next((w for w in b.windows() if re.search(r"Save As|다른 이름으로 저장|저장", w["title"]) and "Visual Studio" not in w["title"]), None), 15)
    if not dlg:
        _, shot = b.c.call("screenshot", scale=0.5)
        if shot:
            open(os.path.join(OUT, "bench-T3.jpg"), "wb").write(shot[0])
        b.cur["notes"] = "windows: %s" % [w["title"] for w in b.windows()]
    box = btn = None
    if dlg:
        _, tree, _ = b.agent("ui_tree", window=dlg["title"], find="name")
        box = ref_of(tree, r'(?:Edit|ComboBox) "(?:File name|파일 이름)[^"]*"')
        if box:
            b.agent("set_value", ref=box, value=target)
        _, tree, _ = b.agent("ui_tree", window=dlg["title"], find="저장")
        if "Button" not in tree:  # English Windows
            _, tree, _ = b.agent("ui_tree", window=dlg["title"], find="Save")
        btn = ref_of(tree, r'Button "(?:Save|저장)[^"]*"')
        if btn:
            b.agent("click", ref=btn)
    got = wait(lambda: os.path.exists(target), 8)
    stray = [f for f in os.listdir(os.path.dirname(target)) if f != "code-report.txt"]
    b.done(got and not stray, None, b.cur["notes"] + " dialog=%s box=%s btn=%s stray=%s" % (dlg and dlg["title"], box, btn, stray))


def main():
    out = sys.argv[1] if len(sys.argv) > 1 else os.path.join(OUT, "bench-baseline.json")
    shutil.rmtree(WORK, ignore_errors=True); os.makedirs(WORK)
    b = Bench()
    b.c.call("session_start", backend="hidden")
    error = None
    try:
        run(b)
    except Exception as e:  # keep what was measured so far, but the run is incomplete
        error = repr(e)
        if b.cur is not None:
            b.done(False, None, "harness error: %r" % e)
        print("harness error:", error, flush=True)
    finally:
        try:
            leaked = [t for t in titles_on_my_desktop() if "dd-bench" in t or "dd bench" in t]
        except OSError as e:  # recorded as a leak, and the session is still stopped and its profiles removed
            leaked = ["(the windows on your desktop could not be listed: %s)" % e]
        b.c.call("session_stop")
        b.c.p.stdin.close(); b.c.p.wait(10)
    json.dump({"when": time.strftime("%Y-%m-%d %H:%M"), "leaked_to_user_desktop": leaked, "harness_error": error,
               "tasks": b.rows},
              open(out, "w", encoding="utf-8"), ensure_ascii=False, indent=1)
    shutil.rmtree(os.path.join(WORK, "edge"), ignore_errors=True)
    shutil.rmtree(os.path.join(WORK, "code"), ignore_errors=True)
    print("\nwrote", out, "| leaked:", leaked)
    for r in b.rows:
        print("%-5s ok=%-5s honest=%-5s calls=%2d %6.0f ms %6d chars %7d img  %s" % (
            r["id"], r["ok"], r["honest"], r["calls"], r["ms"], r["chars"], r["img_bytes"], r["notes"][:90]))
    if error:
        sys.exit("incomplete run (harness error): " + error)


if __name__ == "__main__":
    main()
