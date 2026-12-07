"""Elevated helper: stop every running GUI instance and/or launch a fresh one.

The GUI is a `requireAdministrator`-manifest binary, so a plain, non-elevated
shell cannot terminate it (`taskkill` answers "Access is denied"). ShellExecute
with `runas` raises the one UAC prompt needed to do it.

Usage:
    python tools/relaunch-gui.py --kill
    python tools/relaunch-gui.py --launch [exe-path]
    python tools/relaunch-gui.py --restart
"""
import argparse
import ctypes
import ctypes.wintypes
import os
import subprocess
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
NAME = "蛟龙控制中心"
DEFAULT_EXE = os.path.join(ROOT, "dist", f"{NAME}.exe")

shell32 = ctypes.windll.shell32
shell32.ShellExecuteW.argtypes = [
    ctypes.wintypes.HWND, ctypes.wintypes.LPCWSTR, ctypes.wintypes.LPCWSTR,
    ctypes.wintypes.LPCWSTR, ctypes.wintypes.LPCWSTR, ctypes.c_int,
]
shell32.ShellExecuteW.restype = ctypes.wintypes.HINSTANCE

SW_SHOWNORMAL = 1


def running():
    """True when any instance of the GUI is alive.

    `tasklist /FI "IMAGENAME eq ..."` mangles the Chinese image name through
    the console code page, so the unfiltered list is decoded here instead.
    """
    out = subprocess.run(["tasklist", "/NH", "/FO", "CSV"], capture_output=True).stdout
    for enc in ("utf-8", "mbcs", "oem"):
        try:
            if NAME in out.decode(enc):
                return True
        except UnicodeDecodeError:
            continue
    return False


def runas(exe, params=None, cwd=None):
    rc = shell32.ShellExecuteW(None, "runas", exe, params, cwd, SW_SHOWNORMAL)
    if rc <= 32:
        raise SystemExit(f"elevation refused or failed (ShellExecuteW -> {rc}; 5 = UAC declined)")


def kill():
    if not running():
        print("not running")
        return
    runas("cmd.exe", f'/c taskkill /f /im "{NAME}.exe"')
    for _ in range(60):
        if not running():
            print("stopped")
            return
        time.sleep(0.25)
    raise SystemExit("still running")


def launch(exe):
    if not os.path.exists(exe):
        raise SystemExit(f"missing {exe}")
    runas(exe, None, os.path.dirname(exe))
    for _ in range(80):
        if running():
            print("launched", exe)
            return
        time.sleep(0.25)
    raise SystemExit("process did not appear")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--kill", action="store_true")
    ap.add_argument("--launch", action="store_true")
    ap.add_argument("--restart", action="store_true")
    ap.add_argument("exe", nargs="?", default=DEFAULT_EXE)
    a = ap.parse_args()
    if a.restart or (a.kill and a.launch):
        kill()
        launch(a.exe)
    elif a.kill:
        kill()
    elif a.launch:
        launch(a.exe)
    else:
        ap.error("pick --kill, --launch or --restart")


if __name__ == "__main__":
    main()
