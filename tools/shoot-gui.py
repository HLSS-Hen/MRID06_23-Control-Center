"""Launch jlc-gui.exe elevated, bring it to the foreground, and capture it."""
import ctypes
import os
import ctypes.wintypes as w
import sys
import time

from PIL import ImageGrab

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
# 默认抓存档的那份（target 可能已被 cargo clean 清掉）
EXE = os.path.join(ROOT, "dist", "MRID6_23 Control center.exe")
if not os.path.exists(EXE):
    EXE = os.path.join(ROOT, "target", "release", "MRID6_23_Control_center.exe")
OUT = sys.argv[1] if len(sys.argv) > 1 else os.path.join(ROOT, "docs", "images", "gui-v5-light.png")
WAIT = float(sys.argv[2]) if len(sys.argv) > 2 else 6.0
LAUNCH = "--no-launch" not in sys.argv
TITLE = "\u86df\u9f99\u63a7\u5236\u4e2d\u5fc3"  # 蛟龙控制中心

user32 = ctypes.windll.user32
try:
    ctypes.windll.shcore.SetProcessDpiAwareness(2)
except Exception:
    user32.SetProcessDPIAware()

if LAUNCH:
    ctypes.windll.shell32.ShellExecuteW(None, "runas", EXE, None, None, 1)
    time.sleep(WAIT)

hwnd = user32.FindWindowW(None, TITLE)
if not hwnd:
    raise SystemExit("window not found")


def force_foreground(h):
    # The foreground lock refuses SetForegroundWindow from a background
    # process; a synthetic ALT keypress clears the lock.
    VK_MENU, KEYEVENTF_KEYUP = 0x12, 0x0002
    user32.keybd_event(VK_MENU, 0, 0, 0)
    user32.keybd_event(VK_MENU, 0, KEYEVENTF_KEYUP, 0)
    user32.ShowWindow(h, 9)  # SW_RESTORE
    user32.BringWindowToTop(h)
    user32.SetForegroundWindow(h)
    # HWND_TOPMOST then not-topmost: forces a repaint above siblings.
    HWND_TOPMOST, HWND_NOTOPMOST = w.HWND(-1), w.HWND(-2)
    SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW = 0x0002, 0x0001, 0x0040
    user32.SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW)
    user32.SetWindowPos(h, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW)
    user32.SetForegroundWindow(h)


force_foreground(hwnd)
time.sleep(1.2)
r = w.RECT()
user32.GetWindowRect(hwnd, ctypes.byref(r))
print("rect", r.left, r.top, r.right, r.bottom, "size", r.right - r.left, r.bottom - r.top)
im = ImageGrab.grab(bbox=(r.left, r.top, r.right, r.bottom), all_screens=True)
im.save(OUT)
print("saved", OUT, im.size)
