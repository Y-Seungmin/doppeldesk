"""Starting programs on the hidden desktop, through MCP (nothing appears on the user's screen):
  - notepad is refused under any spelling, and nothing is started
  - cmd gets a console window of its own; the reply names the shell's own process
  - arguments with spaces and quotes arrive whole, in cmd and in PowerShell
  - a packaged app (Paint) started in the session is ended by session_stop; skipped when Paint is already open
Run after `cargo build --release`: python scripts/hidden_launch.py"""
import json, os, re, subprocess, sys, time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_sandbox import OUT, Client  # noqa: E402
from mcp_tools import titles_on_my_desktop, wait, windows  # noqa: E402

failed = []


def check(name, ok, detail=""):
    print(("ok   " if ok else "FAIL ") + name, "" if ok else detail, flush=True)
    if not ok:
        failed.append(name)


def text(r):
    return r[0]["content"][0]["text"]


def pids(name):
    out = subprocess.run(["tasklist", "/FO", "CSV", "/NH", "/FI", "IMAGENAME eq " + name], capture_output=True, text=True, errors="replace").stdout
    return sorted(int(m) for m in re.findall(r'^"[^"]+","(\d+)"', out, re.M))


def read(path):
    return open(path, encoding="utf-8-sig").read() if os.path.exists(path) else None


c = Client("hidden-launch")
paint = None
try:
    c.call("session_start", backend="hidden")
    mine = set(titles_on_my_desktop())
    notepads = pids("notepad.exe")

    for command in ["notepad", "NOTEPAD.EXE", r"C:\Windows\System32\notepad.exe", "C:/Windows/notepad.exe"]:
        r = c.call("launch", command=command, args=[])
        check("launch %s is refused, with the reason" % command, r[0].get("isError") and "user's own tabs" in text(r), text(r)[:200])
    r = c.call("launch", command="cmd.exe", args=["/c", "start", "", "notepad.exe"])
    check("a shell asked to run notepad is refused too", r[0].get("isError") and "user's own tabs" in text(r), text(r)[:200])
    time.sleep(1)
    check("no notepad was started", pids("notepad.exe") == notepads, "%s -> %s" % (notepads, pids("notepad.exe")))

    r = c.call("launch", command="cmd.exe", args=["/k", "title dd console"])
    said = re.search(r"\(pid (\d+)\)", text(r))
    w = wait(lambda: [x for x in windows(c) if x["title"].endswith("dd console")], 10)
    check("cmd has a console window on the agent desktop", bool(w) and w[0]["process"].lower() == "cmd.exe", "%s | %s" % (text(r)[:200], windows(c)))
    check("the reply names the shell's own process", bool(w and said) and int(said.group(1)) == w[0]["pid"], "%s | %s" % (text(r)[:120], w))
    typed = os.path.join(OUT, "hidden-launch-typed.txt")
    if os.path.exists(typed):
        os.remove(typed)
    c.call("type_text", text='echo typed in the console> "%s"' % typed)
    c.call("key", keys="enter")
    check("typing in that console works", wait(lambda: (read(typed) or "").strip() == "typed in the console", 10), repr(read(typed)))
    c.call("type_text", text="exit")
    c.call("key", keys="enter")
    check("the console closes with its shell", wait(lambda: not [x for x in windows(c) if x["title"].endswith("dd console")], 10), str(windows(c)))

    # Arguments with spaces and quotes: each must reach the program as one argument.
    args_file = os.path.join(OUT, "hidden launch args.txt")
    for path in (args_file, args_file + ".ps"):
        if os.path.exists(path):
            os.remove(path)
    c.call("launch", command="cmd.exe", args=["/c", "echo", "two words", "&&", "echo", "done", ">", args_file])
    check("cmd: an argument with a space and a path with spaces arrive whole",
          wait(lambda: (read(args_file) or "").strip() == "done", 10), repr(read(args_file)))
    c.call("launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command",
                                                      "Set-Content -Encoding UTF8 -Path '%s.ps' -Value 'two words \"quoted\" \\ end'" % args_file])
    check("powershell: a -Command with spaces, quotes and a backslash arrives whole",
          wait(lambda: (read(args_file + ".ps") or "").strip() == 'two words "quoted" \\ end', 20), repr(read(args_file + ".ps")))

    alias = os.path.join(os.environ["LOCALAPPDATA"], "Microsoft", "WindowsApps", "mspaint.exe")
    if not os.path.exists(alias):
        print("skip the packaged app: no Paint here", flush=True)
    elif pids("mspaint.exe"):
        print("skip the packaged app: Paint is open on this PC, and this test must not touch it", flush=True)
    else:
        c.call("launch", command=alias, args=[])
        paint = wait(lambda: pids("mspaint.exe"), 15)
        check("Paint started on the agent desktop", bool(paint) and wait(lambda: [x for x in windows(c) if x["process"].lower() == "mspaint.exe"], 15), str(windows(c)))
    check("nothing new on the user's desktop", not (set(titles_on_my_desktop()) - mine), str(sorted(set(titles_on_my_desktop()) - mine)))
    c.call("session_stop")
    if paint:
        check("session_stop ended the packaged app it started", wait(lambda: not pids("mspaint.exe"), 5), str(pids("mspaint.exe")))
finally:
    c.p.stdin.close()
    c.p.wait(timeout=20)
    for pid in paint or []:  # only the processes this run started
        subprocess.run(["taskkill", "/PID", str(pid), "/F"], capture_output=True)
print("hidden launch FAILED: " + ", ".join(failed) if failed else "hidden launch ok")
sys.exit(1 if failed else 0)
