"""Starting programs on the hidden desktop, through MCP (nothing appears on the user's screen):
  - notepad is refused under any spelling, and nothing is started
  - cmd gets a console window of its own, on the agent desktop (not in the user's terminal); the reply names the
    shell's own process, also when conhost is asked for by name; a shell that is not there is an error
  - arguments with spaces, quotes and %NAME% arrive whole and unchanged, in cmd and in PowerShell
  - a packaged app (Paint) started in the session is ended by session_stop; skipped when Paint is already open
Run after `cargo build --release`: python scripts/hidden_launch.py"""
import json, os, re, shutil, subprocess, sys, time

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
    for command in [r"C:\Windows\System32\notepad.exe.", "C:notepad.exe"]:
        r = c.call("launch", command=command, args=[])
        check("%s does not get past" % command, r[0].get("isError") and "user's own tabs" in text(r), text(r)[:200])
    r = c.call("launch", command=r"C:\missing\cmd.exe", args=["/k"])
    check("a shell that is not there is an error, not a pid", bool(r[0].get("isError")) and "pid" not in text(r), text(r)[:200])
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

    # A shell whose path has a blank in it: found, and started from there.
    spaced = os.path.join(OUT, "dir with space")
    os.makedirs(spaced, exist_ok=True)
    shutil.copyfile(os.path.join(os.environ["SystemRoot"], "System32", "cmd.exe"), os.path.join(spaced, "cmd.exe"))
    r = c.call("launch", command=os.path.join(spaced, "cmd.exe"), args=["/k", "title dd spaced"])
    said = re.search(r"\(pid (\d+)\)", text(r))
    w = wait(lambda: [x for x in windows(c) if x["title"].endswith("dd spaced")], 10)
    check("a shell in a folder with a blank in its name starts", bool(w and said) and int(said.group(1)) == w[0]["pid"], "%s | %s" % (text(r)[:200], windows(c)))
    c.call("type_text", text="exit")
    c.call("key", keys="enter")
    wait(lambda: not [x for x in windows(c) if x["title"].endswith("dd spaced")], 10)

    r = c.call("launch", command="conhost.exe", args=["cmd.exe", "/k", "title dd by name"])
    said = re.search(r"\(pid (\d+)\)", text(r))
    w = wait(lambda: [x for x in windows(c) if x["title"].endswith("dd by name")], 10)
    check("conhost asked for by name: the reply names the shell too", bool(w and said) and int(said.group(1)) == w[0]["pid"], "%s | %s" % (text(r)[:120], w))
    c.call("type_text", text="exit")
    c.call("key", keys="enter")
    wait(lambda: not [x for x in windows(c) if x["title"].endswith("dd by name")], 10)

    # Arguments with spaces, quotes and %NAME%: each must reach the program as one argument, as it was written.
    args_file = os.path.join(OUT, "hidden launch args.txt")
    for path in (args_file, args_file + ".ps"):
        if os.path.exists(path):
            os.remove(path)
    # cmd's echo prints its arguments as they came: an argument with a space comes quoted, two arguments would not.
    c.call("launch", command="cmd.exe", args=["/c", "echo", "two words", ">", args_file])
    check("cmd: an argument with a space arrives as one, and a path with spaces whole",
          wait(lambda: (read(args_file) or "").strip() == '"two words"', 10), repr(read(args_file)))
    # PowerShell does not expand %TEMP%: what is in the file is what arrived.
    value = 'two words %TEMP% %PATH% "quoted" \\ end'
    c.call("launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command",
                                                      "Set-Content -Encoding UTF8 -Path '%s.ps' -Value '%s'" % (args_file, value)])
    check("powershell: a -Command with spaces, quotes, a backslash and %NAME% arrives whole and unchanged",
          wait(lambda: (read(args_file + ".ps") or "").strip() == value, 20), repr(read(args_file + ".ps")))

    alias = os.path.join(os.environ["LOCALAPPDATA"], "Microsoft", "WindowsApps", "mspaint.exe")
    if not os.path.exists(alias):
        print("skip the packaged app: no Paint here", flush=True)
    elif pids("mspaint.exe"):
        print("skip the packaged app: Paint is open on this PC, and this test must not touch it", flush=True)
    else:
        c.call("launch", command=alias, args=[])
        # Only what is seen on the agent desktop is this run's: a Paint the user opens meanwhile is not.
        paint = sorted(x["pid"] for x in wait(lambda: [x for x in windows(c) if x["process"].lower() == "mspaint.exe"], 15) or [])
        check("Paint started on the agent desktop", bool(paint), str(windows(c)))
    check("nothing new on the user's desktop", not (set(titles_on_my_desktop()) - mine), str(sorted(set(titles_on_my_desktop()) - mine)))
    r = c.call("session_stop")
    check("session_stop names nothing left behind", text(r) == "stopped", text(r)[:200])
    if paint:
        check("session_stop ended the packaged app it started", wait(lambda: not set(paint) & set(pids("mspaint.exe")), 5), str(pids("mspaint.exe")))
finally:
    c.p.stdin.close()
    c.p.wait(timeout=20)
    # Nothing is killed here: a process id noted earlier may be another program's by now. When session_stop left
    # the Paint of this run behind, the check above says so, with its pid.
print("hidden launch FAILED: " + ", ".join(failed) if failed else "hidden launch ok")
sys.exit(1 if failed else 0)
