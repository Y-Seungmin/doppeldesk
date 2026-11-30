"""Runs a test that opens doppel watch or a hidden desktop only when it may: you have not touched the PC for 60 s
and no doppel watch of yours is open (a watch test borrows the real Ctrl key, and one that runs while you work or
watch gets in your way or fails). With --screen, also only while no screensaver runs (pictures of a window come out
blank under it). Otherwise it says why and runs nothing (exit 3).
Usage: python scripts/gui_ok.py [--idle SECONDS] [--screen] -- COMMAND [ARGS...]"""
import ctypes, re, subprocess, sys
from ctypes import wintypes as w


class LASTINPUTINFO(ctypes.Structure):
    _fields_ = [("cbSize", w.UINT), ("dwTime", w.DWORD)]


def idle_seconds():
    li = LASTINPUTINFO(ctypes.sizeof(LASTINPUTINFO), 0)
    if not ctypes.windll.user32.GetLastInputInfo(ctypes.byref(li)):
        return 0.0
    ctypes.windll.kernel32.GetTickCount.restype = w.DWORD
    return ((ctypes.windll.kernel32.GetTickCount() - li.dwTime) & 0xFFFFFFFF) / 1000


def screensaver():
    on = w.BOOL(0)
    ctypes.windll.user32.SystemParametersInfoW(0x72, 0, ctypes.byref(on), 0)  # SPI_GETSCREENSAVERRUNNING
    return bool(on.value)


def watches():
    """Command lines of doppel watch windows open now."""
    out = subprocess.run(["powershell", "-NoProfile", "-Command",
                          "Get-CimInstance Win32_Process -Filter \"Name='doppel.exe'\" | ForEach-Object { $_.CommandLine }"],
                         capture_output=True, text=True).stdout
    return [line.strip() for line in out.splitlines() if re.search(r"\swatch(\s|$)", line)]


def main(argv):
    need, screen = 60.0, False
    while argv[:1] in (["--idle"], ["--screen"]):
        if argv[0] == "--idle":
            need, argv = float(argv[1]), argv[2:]
        else:
            screen, argv = True, argv[1:]
    if argv[:1] != ["--"] or len(argv) < 2:
        print(__doc__)
        return 2
    idle, saver, open_ = idle_seconds(), screensaver(), watches()
    why = [r for r, bad in (("you used the PC %.0f s ago (less than %.0f)" % (idle, need), idle < need),
                            ("the screensaver runs", screen and saver),
                            ("doppel watch is open: %s" % "; ".join(open_), bool(open_))) if bad]
    if why:
        print("not run: " + ", ".join(why), flush=True)
        return 3
    print("idle %.0f s, no doppel watch%s: running %s" % (idle, ", screen on" if screen else "", " ".join(argv[1:])), flush=True)
    return subprocess.call(argv[1:])


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
