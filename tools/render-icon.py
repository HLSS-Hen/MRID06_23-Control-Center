"""Render a Windows icon handle (or an exe's icon) to PNG for inspection.

Usage:
    python tools/render-icon.py --hicon 0x1D08AF --size 32 --out out.png
    python tools/render-icon.py --exe dist/exe.exe  --size 16 --out out.png
"""
import argparse
import ctypes
import ctypes.wintypes as w
import struct
import sys

from PIL import Image

user32 = ctypes.windll.user32
gdi32 = ctypes.windll.gdi32
shell32 = ctypes.windll.shell32

user32.DrawIconEx.argtypes = [w.HDC, ctypes.c_int, ctypes.c_int, w.HICON, ctypes.c_int,
                              ctypes.c_int, w.UINT, w.HBRUSH, w.UINT]
user32.DrawIconEx.restype = w.BOOL
shell32.ExtractIconExW.argtypes = [w.LPCWSTR, ctypes.c_int, ctypes.POINTER(w.HICON),
                                   ctypes.POINTER(w.HICON), w.UINT]
shell32.ExtractIconExW.restype = w.UINT


class BITMAPINFOHEADER(ctypes.Structure):
    _fields_ = [
        ("biSize", w.DWORD), ("biWidth", w.LONG), ("biHeight", w.LONG),
        ("biPlanes", w.WORD), ("biBitCount", w.WORD), ("biCompression", w.DWORD),
        ("biSizeImage", w.DWORD), ("biXPelsPerMeter", w.LONG),
        ("biYPelsPerMeter", w.LONG), ("biClrUsed", w.DWORD), ("biClrImportant", w.DWORD),
    ]


class BITMAPINFO(ctypes.Structure):
    _fields_ = [("bmiHeader", BITMAPINFOHEADER), ("bmiColors", w.DWORD * 3)]


def render(hicon, size):
    hdc_screen = user32.GetDC(None)
    hdc = gdi32.CreateCompatibleDC(hdc_screen)
    bmi = BITMAPINFO()
    bmi.bmiHeader.biSize = ctypes.sizeof(BITMAPINFOHEADER)
    bmi.bmiHeader.biWidth = size
    bmi.bmiHeader.biHeight = -size  # top-down
    bmi.bmiHeader.biPlanes = 1
    bmi.bmiHeader.biBitCount = 32
    bmi.bmiHeader.biCompression = 0  # BI_RGB
    bits = ctypes.c_void_p()
    hbmp = gdi32.CreateDIBSection(hdc_screen, ctypes.byref(bmi), 0, ctypes.byref(bits), None, 0)
    old = gdi32.SelectObject(hdc, hbmp)
    # Fill with magenta so transparent areas are obvious.
    brush = gdi32.CreateSolidBrush(0x00FF00FF)
    rect = w.RECT(0, 0, size, size)
    user32.FillRect(hdc, ctypes.byref(rect), brush)
    gdi32.DeleteObject(brush)
    ok = user32.DrawIconEx(hdc, 0, 0, hicon, size, size, 0, None, 0x0003)  # DI_NORMAL
    raw = ctypes.string_at(bits, size * size * 4)
    gdi32.SelectObject(hdc, old)
    gdi32.DeleteObject(hbmp)
    gdi32.DeleteDC(hdc)
    user32.ReleaseDC(None, hdc_screen)
    img = Image.frombytes("RGBA", (size, size), raw).transpose(Image.FLIP_TOP_BOTTOM)
    # BGRA -> RGBA
    b, g, r, a = img.split()
    img = Image.merge("RGBA", (r, g, b, a))
    return img, ok


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--hicon")
    ap.add_argument("--exe")
    ap.add_argument("--size", type=int, default=32)
    ap.add_argument("--out", default="target/icon.png")
    ap.add_argument("--scale", type=int, default=8, help="nearest-neighbour zoom for viewing")
    args = ap.parse_args()

    if args.hicon:
        hicon = w.HICON(int(args.hicon, 16))
        print("hicon", hex(hicon.value or 0))
    else:
        large = w.HICON()
        small = w.HICON()
        n = shell32.ExtractIconExW(args.exe, -1, None, None, 0)
        print("icon count in exe:", n)
        shell32.ExtractIconExW(args.exe, 0, ctypes.byref(large), ctypes.byref(small), 1)
        hicon = large if args.size > 16 else small
        print("using", "large" if args.size > 16 else "small", hex(hicon.value or 0))

    img, ok = render(hicon, args.size)
    print("DrawIconEx ->", ok)
    img.save(args.out)
    if args.scale > 1:
        img.resize((args.size * args.scale, args.size * args.scale), Image.NEAREST).save(
            args.out.replace(".png", f"-x{args.scale}.png")
        )
    print("saved", args.out)


if __name__ == "__main__":
    sys.exit(main())
