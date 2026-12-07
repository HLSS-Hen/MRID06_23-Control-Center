"""Build the app/tray icons from the official MECHREVO favicon.

Source: crates/jlc-gui/icons/mechrevo-favicon.ico
        (downloaded from https://www.mechrevo.com/cn/favicon.ico)

The mark is the favicon's silhouette filled flat, with a **1px inward black
stroke** so a white mark stays legible on a white background (Explorer, Task
Manager) without looking outlined from the outside.

Two details that matter on Windows:

* the .ico stores classic **BMP (DIB) frames** for 16–128 px and a PNG frame only
  at 256 px. All-PNG icons render as noise in the small-icon paths used by Task
  Manager / the taskbar (that was the "花屏" icon).
* the 4-bit AND mask is written explicitly, so the alpha channel survives even
  in consumers that ignore the alpha plane.

* `icon.png` / `icon.ico` — application icon (window, Explorer, Task Manager).
* `tray.png` (black) and `tray-light.png` (white) — notification area; flat,
  no stroke, because that surface already follows the taskbar theme.

    python tools/build-icons.py
"""
import io
import os
import struct

from PIL import Image, ImageChops, ImageFilter

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ICONS = os.path.join(ROOT, "crates", "jlc-gui", "icons")
SRC = os.path.join(ICONS, "mechrevo-favicon.ico")
OUT_PNG = os.path.join(ICONS, "icon.png")
OUT_ICO = os.path.join(ICONS, "icon.ico")
OUT_TRAY = os.path.join(ICONS, "tray.png")
OUT_TRAY_LIGHT = os.path.join(ICONS, "tray-light.png")

ICO_SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256]
PNG_FRAME_FROM = 256  # 256 px 用 PNG 帧，其余用 BMP 帧

# 16/20 px 直接绘制会把描边和形状细节挤成一团黑块，改由 24 px 帧等比缩小，
# 观感和 24+ 一致（已验证：比在 16 px 上重画清楚得多）。
DOWNSCALE_FROM = {16: 24, 20: 24}

src = Image.open(SRC)
src.size = max(src.info.get("sizes") or [src.size])
src.load()
rgba = src.convert("RGBA")
alpha = rgba.getchannel("A")
print(f"source {rgba.size}, opaque "
      f"{sum(1 for v in alpha.get_flattened_data() if v > 8) / (rgba.width * rgba.height):.3f}")


def mark(size: int, fill, stroke=None, stroke_px: float = 1.0) -> Image.Image:
    """Silhouette at `size` px with an optional inward stroke of `stroke_px`."""
    ss = 4  # 超采样，边缘才平滑
    work = size * ss
    mask = alpha.resize((work, work), Image.LANCZOS)
    hard = mask.point(lambda v: 255 if v > 127 else 0)

    canvas = Image.new("RGBA", (work, work), (0, 0, 0, 0))
    canvas.paste(Image.new("RGBA", (work, work), fill + (255,)), (0, 0), mask)

    if stroke is not None:
        k = max(1, round(stroke_px * ss))
        inner = hard.filter(ImageFilter.MinFilter(2 * k + 1))  # 向内收缩 k 像素
        ring = ImageChops.subtract(hard, inner)                # 只剩内侧 1px 边
        canvas.paste(Image.new("RGBA", (work, work), stroke + (255,)), (0, 0), ring)

    return canvas.resize((size, size), Image.LANCZOS)


def dib_frame(img: Image.Image) -> bytes:
    """32bpp BGRA DIB + 4-bit AND mask, the layout a classic .ico frame uses."""
    w, h = img.size
    px = img.convert("RGBA").load()

    pixels = bytearray()
    for y in range(h - 1, -1, -1):            # DIB 是自下而上
        for x in range(w):
            r, g, b, a = px[x, y]
            pixels += bytes((b, g, r, a))

    # AND mask：1 = 透明；每行按 4 字节对齐
    row_bytes = ((w + 31) // 32) * 4
    mask = bytearray()
    for y in range(h - 1, -1, -1):
        row = bytearray(row_bytes)
        for x in range(w):
            if px[x, y][3] < 128:
                row[x // 8] |= 0x80 >> (x % 8)
        mask += row

    header = struct.pack(
        "<IiiHHIIiiII",
        40,          # biSize
        w,           # biWidth
        h * 2,       # biHeight —— 像素 + 掩码
        1,           # biPlanes
        32,          # biBitCount
        0,           # biCompression = BI_RGB
        0,           # biSizeImage：图标里必须为 0，写非零会让解析方把掩码当像素
        0, 0, 0, 0,
    )
    return header + bytes(pixels) + bytes(mask)


def stroke_for(size: int) -> float:
    """1px 描边只在 >=32px 成立；更小的尺寸必须按比例加粗，否则整块糊掉。"""
    if size >= 32:
        return 1.0
    return 1.5


def write_ico(path: str, sizes: list[int]) -> None:
    frames = []
    for s in sizes:
        source = DOWNSCALE_FROM.get(s)
        if source is not None:
            im = mark(source, (255, 255, 255), stroke=(0, 0, 0),
                      stroke_px=stroke_for(source)).resize((s, s), Image.LANCZOS)
        else:
            im = mark(s, (255, 255, 255), stroke=(0, 0, 0), stroke_px=stroke_for(s))
        if s >= PNG_FRAME_FROM:
            buf = io.BytesIO()
            im.save(buf, format="PNG", optimize=True)
            frames.append((s, buf.getvalue()))
        else:
            frames.append((s, dib_frame(im)))

    header = struct.pack("<HHH", 0, 1, len(frames))
    directory = b""
    offset = 6 + 16 * len(frames)
    body = b""
    for s, blob in frames:
        dim = 0 if s >= 256 else s
        directory += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(blob), offset)
        offset += len(blob)
        body += blob

    with open(path, "wb") as fh:
        fh.write(header + directory + body)


mark(512, (255, 255, 255), stroke=(0, 0, 0), stroke_px=stroke_for(512)).save(OUT_PNG)
write_ico(OUT_ICO, ICO_SIZES)

# 托盘图标：单色扁平，跟随任务栏主题，不描边
mark(32, (0, 0, 0)).save(OUT_TRAY)
mark(32, (255, 255, 255)).save(OUT_TRAY_LIGHT)
print("wrote", OUT_PNG, OUT_ICO, OUT_TRAY, OUT_TRAY_LIGHT)
