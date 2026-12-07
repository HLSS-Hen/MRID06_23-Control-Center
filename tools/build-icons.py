"""Build the app/tray icons from the official MECHREVO favicon.

Source: crates/jlc-gui/icons/mechrevo-favicon.ico
        (downloaded from https://www.mechrevo.com/cn/favicon.ico)

The mark is the favicon's silhouette filled with one flat colour on a
transparent background, so it stays crisp at every size and needs no outline:

* `icon.png` / `icon.ico` — the application icon (window, Explorer, taskbar),
  flat white; the window frame is painted dark by DWM so white reads correctly.
* `tray.png` (black) and `tray-light.png` (white) — notification area; the tray
  picks whichever contrasts with the taskbar theme.

    python tools/build-icons.py
"""
import os

from PIL import Image

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ICONS = os.path.join(ROOT, "crates", "jlc-gui", "icons")
SRC = os.path.join(ICONS, "mechrevo-favicon.ico")
OUT_PNG = os.path.join(ICONS, "icon.png")
OUT_ICO = os.path.join(ICONS, "icon.ico")
OUT_TRAY = os.path.join(ICONS, "tray.png")
OUT_TRAY_LIGHT = os.path.join(ICONS, "tray-light.png")

ICO_SIZES = [16, 24, 32, 48, 64, 128, 256]

src = Image.open(SRC)
src.size = max(src.info.get("sizes") or [src.size])
src.load()
rgba = src.convert("RGBA")
alpha = rgba.getchannel("A")
opaque = sum(1 for v in alpha.get_flattened_data() if v > 8) / (rgba.width * rgba.height)
print(f"source {rgba.size}, opaque fraction {opaque:.3f}")


def mark(rgb: tuple[int, int, int]) -> Image.Image:
    """The favicon silhouette, filled with one flat colour."""
    out = Image.new("RGBA", rgba.size, rgb + (0,))
    out.putalpha(alpha)
    return out


def scaled(img: Image.Image, size: int) -> Image.Image:
    return img.resize((size, size), Image.LANCZOS)


app = mark((255, 255, 255))
scaled(app, 512).save(OUT_PNG)
scaled(app, 512).save(OUT_ICO, format="ICO", sizes=[(s, s) for s in ICO_SIZES])
scaled(mark((0, 0, 0)), 32).save(OUT_TRAY)
scaled(mark((255, 255, 255)), 32).save(OUT_TRAY_LIGHT)
print("wrote", OUT_PNG, OUT_ICO, OUT_TRAY, OUT_TRAY_LIGHT)
