"""Rewrite the executable's FileDescription in place.

tauri-build fills both `ProductName` and `FileDescription` from `productName`.
We want them to differ:

    产品名 / 任务管理器的“名称”   MRID6 Control Center
    文件说明（属性里的“描述”）     蛟龙控制中心

Rather than rebuilding the whole VS_VERSIONINFO tree (easy to get subtly wrong),
this replaces just the one string inside the existing resource and fixes that
node's wValueLength. Everything after it keeps its offset, so the tree stays
identical apart from one shorter value followed by zero padding — the standard
in-place edit every resource editor performs.

    python tools/finalize-exe.py dist/jlc-gui.exe            # 就地改写
    python tools/finalize-exe.py dist/jlc-gui.exe --check    # 只读校验（PowerShell 读）

Must run after `cargo build --release` and before the exe is started.
"""
import argparse
import ctypes
import ctypes.wintypes as w
import os
import subprocess
import sys

DESCRIPTION = "\u86df\u9f99\u63a7\u5236\u4e2d\u5fc3"      # 蛟龙控制中心
RT_VERSION = 16
LANG_EN_US = 0x0409

k32 = ctypes.WinDLL("kernel32", use_last_error=True)


k32.LoadLibraryExW.argtypes = [w.LPCWSTR, w.HANDLE, w.DWORD]
k32.LoadLibraryExW.restype = w.HMODULE
k32.FindResourceW.argtypes = [w.HMODULE, w.LPCWSTR, w.LPCWSTR]
k32.FindResourceW.restype = w.HANDLE
k32.LoadResource.argtypes = [w.HMODULE, w.HANDLE]
k32.LoadResource.restype = w.HANDLE
k32.LockResource.argtypes = [w.HANDLE]
k32.LockResource.restype = ctypes.c_void_p
k32.SizeofResource.argtypes = [w.HMODULE, w.HANDLE]
k32.SizeofResource.restype = w.DWORD
k32.FreeResource.argtypes = [w.HANDLE]
k32.FreeLibrary.argtypes = [w.HMODULE]
k32.FreeLibrary.restype = w.BOOL
k32.BeginUpdateResourceW.argtypes = [w.LPCWSTR, w.BOOL]
k32.BeginUpdateResourceW.restype = w.HANDLE
k32.UpdateResourceW.argtypes = [w.HANDLE, w.LPCWSTR, w.LPCWSTR, w.WORD,
                                ctypes.c_void_p, w.DWORD]
k32.UpdateResourceW.restype = w.BOOL
k32.EndUpdateResourceW.argtypes = [w.HANDLE, w.BOOL]
k32.EndUpdateResourceW.restype = w.BOOL

LOAD_LIBRARY_AS_DATAFILE = 0x00000002


def read_version_blob(path: str) -> bytes:
    mod = k32.LoadLibraryExW(path, None, LOAD_LIBRARY_AS_DATAFILE)
    if not mod:
        raise OSError(f"LoadLibraryEx 失败: {ctypes.get_last_error()}")
    try:
        res = k32.FindResourceW(mod, ctypes.cast(1, w.LPCWSTR), ctypes.cast(RT_VERSION, w.LPCWSTR))
        if not res:
            raise OSError("找不到 RT_VERSION 资源")
        size = k32.SizeofResource(mod, res)
        handle = k32.LoadResource(mod, res)
        ptr = k32.LockResource(handle)
        return ctypes.string_at(ptr, size)
    finally:
        k32.FreeLibrary(mod)


def edit_file_description(blob: bytes, text: str) -> bytes:
    """把 FileDescription 的值换成 text，其余字节原样保留。"""
    # 资源里的 key 带结尾 NUL，长度必须是 32 字节，否则值会错位
    key = ("FileDescription" + "\x00").encode("utf-16-le")
    index = blob.find(key)
    if index < 6:
        raise ValueError("资源里没有 FileDescription")

    header_at = index - 6
    w_length, w_value_len, w_type = (int.from_bytes(blob[header_at + i: header_at + i + 2], "little")
                                     for i in (0, 2, 4))
    value_at = header_at + 6 + len(key)
    # key 之后要按 4 字节对齐（FileDescription 恰好对齐，保险起见仍算一次）
    while (value_at - header_at) % 4:
        value_at += 1

    old_value_len = w_value_len * 2                 # 字节数（含结尾 NUL）
    new_value = text.encode("utf-16-le") + b"\x00\x00"
    if len(new_value) > old_value_len:
        raise ValueError("新描述比原值长，无法原地替换")

    out = bytearray(blob)
    out[value_at: value_at + old_value_len] = new_value + b"\x00" * (old_value_len - len(new_value))
    out[header_at + 2: header_at + 4] = (len(text) + 1).to_bytes(2, "little")
    # 节点总长度不变：多出来的空间变成填充，后续节点偏移不动
    assert int.from_bytes(out[header_at:header_at + 2], "little") == w_length
    return bytes(out)


def patch(path: str) -> int:
    blob = read_version_blob(path)
    fixed = edit_file_description(blob, DESCRIPTION)

    handle = k32.BeginUpdateResourceW(path, False)
    if not handle:
        print(f"BeginUpdateResource 失败: {ctypes.get_last_error()}", file=sys.stderr)
        return 1
    buf = ctypes.create_string_buffer(fixed, len(fixed))
    ok = k32.UpdateResourceW(handle, ctypes.cast(RT_VERSION, w.LPCWSTR),
                             ctypes.cast(1, w.LPCWSTR), LANG_EN_US, buf, len(fixed))
    if not ok:
        print(f"UpdateResource 失败: {ctypes.get_last_error()}", file=sys.stderr)
        k32.EndUpdateResourceW(handle, True)
        return 1
    if not k32.EndUpdateResourceW(handle, False):
        print(f"EndUpdateResource 失败: {ctypes.get_last_error()}", file=sys.stderr)
        return 1
    return 0


def describe(path: str) -> int:
    """用 PowerShell 读版本信息（Windows 自己的解析器，互不依赖）。"""
    ps = (
        "$v = (Get-Item -LiteralPath '{}').VersionInfo; "
        "'  ProductName     : ' + $v.ProductName; "
        "'  FileDescription : ' + $v.FileDescription; "
        "'  FileVersion     : ' + $v.FileVersion"
    ).format(path.replace("'", "''"))
    r = subprocess.run(["powershell", "-NoProfile", "-Command", ps],
                       capture_output=True, text=True, encoding="utf-8", errors="replace")
    print(r.stdout.rstrip() or r.stderr.strip())
    return 0 if "FileDescription : " in r.stdout and r.stdout.strip() else 1


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("exe")
    ap.add_argument("--check", action="store_true", help="只读取版本信息，不改写")
    args = ap.parse_args()

    path = os.path.abspath(args.exe)
    if not os.path.exists(path):
        print(f"找不到 {path}", file=sys.stderr)
        return 2
    if args.check:
        return describe(path)

    rc = patch(path)
    if rc:
        return rc
    print(f"已改写 FileDescription: {path}")
    return describe(path)


if __name__ == "__main__":
    raise SystemExit(main())
