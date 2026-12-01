"""Runs a test that opens doppel watch or a hidden desktop only when it may: you have not touched the PC for 60 s
and no doppel watch of yours is open (a watch test borrows the real Ctrl key, and one that runs while you work or
watch gets in your way or fails). With --screen, also only while no screensaver runs (pictures of a window come out
blank under it). Otherwise, or when it cannot tell, it says why and runs nothing (exit 3).
Usage: python scripts/gui_ok.py [--idle SECONDS] [--screen] -- COMMAND [ARGS...]"""
import ctypes, math, shlex, subprocess, sys
from ctypes import wintypes as w


class LASTINPUTINFO(ctypes.Structure):
    _fields_ = [("cbSize", w.UINT), ("dwTime", w.DWORD)]


def idle_seconds():
    """Seconds since the person's last input; None when Windows could not be asked."""
    li = LASTINPUTINFO(ctypes.sizeof(LASTINPUTINFO), 0)
    if not ctypes.windll.user32.GetLastInputInfo(ctypes.byref(li)):
        return None
    ctypes.windll.kernel32.GetTickCount.restype = w.DWORD
    return ((ctypes.windll.kernel32.GetTickCount() - li.dwTime) & 0xFFFFFFFF) / 1000


def screensaver():
    """Whether a screensaver runs; None when Windows could not be asked."""
    on = w.BOOL(0)
    if not ctypes.windll.user32.SystemParametersInfoW(0x72, 0, ctypes.byref(on), 0):  # SPI_GETSCREENSAVERRUNNING
        return None
    return bool(on.value)


def watches():
    """Command lines of doppel watch windows open now (one whose command line cannot be read counts as one: this
    guards your work, so what it cannot tell stops the test). None when the processes could not be listed."""
    try:
        r = subprocess.run(["powershell", "-NoProfile", "-Command",
                            "$ErrorActionPreference = 'Stop'; Get-CimInstance Win32_Process -Filter \"Name='doppel.exe'\" | "
                            "ForEach-Object { if ($_.CommandLine) { $_.CommandLine } else { '(command line not readable)' } }"],
                           capture_output=True, text=True)
    except OSError:  # PowerShell could not be started
        return None
    if r.returncode != 0:
        return None
    return [line.strip() for line in r.stdout.splitlines() if runs_watch(line) or "not readable" in line]


def runs_watch(line):
    """Whether a doppel.exe command line runs `watch`: the word after the program (doppel takes its command there),
    not a word of the program's path, quoted or not (C:\\QA watch builds\\doppel.exe mcp: no; C:\\QA builds\\doppel.exe
    watch: yes; the program is the first word that ends in doppel.exe, or is doppel). One that cannot be split, or
    with no such word, counts."""
    try:
        words = [w.strip('"').lower() for w in shlex.split(line, posix=False)]
    except ValueError:
        return True
    at = next((i for i, w in enumerate(words) if w.endswith("doppel.exe") or w in ("doppel", "doppel.exe")), None)
    return at is None or words[at + 1:at + 2] == ["watch"]


def main(argv):
    need, screen = 60.0, False
    while argv[:1] in (["--idle"], ["--screen"]):
        if argv[0] == "--idle":
            try:
                need, argv = float(argv[1]), argv[2:]
            except (IndexError, ValueError):  # no number of seconds after it
                print(__doc__)
                return 2
        else:
            screen, argv = True, argv[1:]
    if argv[:1] != ["--"] or len(argv) < 2 or not math.isfinite(need) or need < 0:
        print(__doc__)
        return 2
    # The processes first, the time since your last input last (listing them takes a while: input meanwhile counts).
    open_ = watches()
    saver = screensaver()
    idle = idle_seconds()
    why = [r for r, bad in (("when you last used the PC could not be asked", idle is None),
                            ("you used the PC %.0f s ago (less than %.0f)" % (idle or 0, need), idle is not None and idle < need),
                            ("the screensaver runs", screen and saver),
                            ("whether a screensaver runs could not be asked", screen and saver is None),
                            ("the processes could not be listed", open_ is None),
                            ("doppel watch is open: %s" % "; ".join(open_ or []), bool(open_))) if bad]
    if why:
        print("not run: " + ", ".join(why), flush=True)
        return 3
    print("idle %.0f s, no doppel watch%s: running %s" % (idle, ", screen on" if screen else "", " ".join(argv[1:])), flush=True)
    return subprocess.call(argv[1:])


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
