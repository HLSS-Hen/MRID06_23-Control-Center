"""Publish the release build into `dist/`: the exe, its docs and a manifest.

    python tools/publish.py

Copies `target/release/蛟龙控制中心.exe` and `docs/GUI.md` into `dist/`, then
writes `dist/BUILD.txt` with the facts a reader needs to tell two builds apart
(size, SHA-256, build time, rustc, naming, icon and optimisation notes).
Nothing is rebuilt here — run `cargo build --release -p jlc-gui` first.
"""
import hashlib
import os
import shutil
import subprocess
import sys
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
NAME = "蛟龙控制中心"
EXE = f"{NAME}.exe"

MANIFEST = """{name} —— 构建产物
==========================

文件      : {exe}
大小      : {size} 字节 ({mb:.2f} MB)
SHA256    : {sha}
构建时间  : {built}
编译器    : {rustc}
目标      : x86_64-pc-windows-msvc

命名（任务管理器里三处显示一致）
  产品名 / 文件说明  {name}
  进程名（文件名）   {name}
  窗口标题 / 托盘    {name}

图标
  ico 内含 16/20/24/32/40/48/64/128（DIB）+ 256（PNG）多层，exe 与窗口都用原生层：
  * exe 资源：由 tauri-build 嵌入 icons/icon.ico；
  * 窗口图标：运行时按 DPI 从同一个 ico 取原生层（200% → ICON_SMALL 32px、
    ICON_BIG 64px）。只给一个 64px 的层会被 GDI 缩放成虚点线（花屏），
    所以宁可自己按尺寸取层；
  * DIB 头 biSizeImage 必须为 0（写非零会让解析方把 AND 掩码当像素读）；
  * 托盘用小尺寸 PNG（黑/白两版，按任务栏明暗选）。

优化配置（Cargo.toml [profile.release]）
  opt-level = 3, lto = "thin", strip = true      ← 验收期间的快速配置
  定稿时改成 lto = "fat" + codegen-units = 1 + panic = "abort"

状态（没有配置文件）
  程序不保存任何设置：不写 config.json、不写注册表、启动不重放上次的值。
  界面上的数字都是当场从固件/OS 读回来的；SMU 的 Tctl/CO、NVML 的偏移与锁频
  没有读回命令（本机 GetClockOffsets 返回 UNSUPPORTED），这几格显示 - ，
  只有本次会话里写过的值才会显示出来。

重新构建
  python tools/build-ui.py        # 只有改了界面时才需要
  cargo build --release -p jlc-gui
  python tools/publish.py
  改了图标后必须先 cargo clean -p jlc-gui，否则资源不会重新嵌入
"""


def rustc_version():
    try:
        out = subprocess.run(["rustc", "--version"], capture_output=True, text=True)
        return out.stdout.strip() or "unknown"
    except OSError:
        return "unknown"


def sibling(script, *args):
    """Run one of the other tools with the same interpreter."""
    return subprocess.run([sys.executable, os.path.join(ROOT, "tools", script), *args]).returncode


def main():
    relaunch = "--relaunch" in sys.argv[1:]
    src = os.path.join(ROOT, "target", "release", EXE)
    if not os.path.exists(src):
        sys.exit(f"missing {src} — run: cargo build --release -p jlc-gui")
    dist = os.path.join(ROOT, "dist")
    os.makedirs(dist, exist_ok=True)
    dst = os.path.join(dist, EXE)
    src_bytes = open(src, "rb").read()
    src_sha = hashlib.sha256(src_bytes).hexdigest()
    if os.path.exists(dst) and hashlib.sha256(open(dst, "rb").read()).hexdigest() == src_sha:
        # Same image already published: leave the running copy alone (and skip
        # the UAC prompt that stopping it would need).
        print("dist copy is already this exact build, keeping it")
    else:
        try:
            shutil.copyfile(src, dst)
        except PermissionError:
            # dist/<exe> is the copy currently running; stop it (one UAC prompt)
            # and retry, otherwise Windows keeps the image locked.
            print("dist copy is running, stopping it first …")
            sibling("relaunch-gui.py", "--kill")
            shutil.copyfile(src, dst)

    data = open(dst, "rb").read()
    sha = hashlib.sha256(data).hexdigest().upper()
    manifest = MANIFEST.format(
        name=NAME,
        exe=EXE,
        size=len(data),
        mb=len(data) / 1024 / 1024,
        sha=sha,
        built=time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(os.path.getmtime(dst))),
        rustc=rustc_version(),
    )
    with open(os.path.join(dist, "BUILD.txt"), "w", encoding="utf-8", newline="\r\n") as f:
        f.write(manifest)
    shutil.copyfile(os.path.join(ROOT, "docs", "GUI.md"), os.path.join(dist, "GUI.md"))

    print(f"published {dst}\n  {len(data)} bytes\n  sha256 {sha}")

    if relaunch:
        sibling("relaunch-gui.py", "--launch")


if __name__ == "__main__":
    main()
