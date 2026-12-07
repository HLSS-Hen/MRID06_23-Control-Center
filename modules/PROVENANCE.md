# PawnIO 模块来源与许可

本目录下的 `.bin` 文件是 **PawnIO.Modules 官方签名构建**，用于 PawnIO 驱动
（<https://pawnio.eu>）。本项目不修改、不重签这些二进制，只按原样嵌入。

| 文件 | 来源 | 用途 |
|------|------|------|
| `RyzenSMU.bin` | PawnIO.Modules 0.2.12 | SMU 邮箱 / PM 表（AMD 功耗调参） |
| `AMDFamily17.bin` | PawnIO.Modules 0.2.12 | MSR/SMN 白名单访问（CPU 温度/功耗） |

* 发布页：<https://github.com/namazso/PawnIO.Modules/releases/tag/0.2.12>
  （资产 `release_0_2_12.zip`，2026-11-17）
* 模块源码：<https://github.com/namazso/PawnIO.Modules>
* 许可：GNU LGPL-2.1-or-later（见本目录 `LICENSE-PawnIO.Modules.txt`）
* SHA-256（与本仓库文件一致）：

```
301D9CA397108E09F31BFBD5AC4C9BB4F352A5DE68532C32DB3BA7DDCDE93450  RyzenSMU.bin
DAE74615761B78BDF064DFB3E136252DDCC6FC727D88F14738D0E5800D427A91  AMDFamily17.bin
```

与 LibreHardwareMonitor 仓库内嵌的同一版本模块逐字节一致（构建时已比对 SHA-256）。

早期版本还嵌入了 `LpcIO` / `LpcACPIEC`（社区版泄漏 EC 风扇协议所用），本机实测该协议
不驱动风扇，相关代码与模块已于 2026-12-06 移除。

嵌入方式见 `crates/jlc-core/src/pawnio.rs` 的 `include_bytes!` 宏；加载时由
PawnIO 驱动做签名校验，校验失败会返回 `Error::ModuleLoad`。

## 注意

* 这些模块的签名由 PawnIO 项目私钥完成，无法用本仓库重新签名；升级 PawnIO
  模块时请从上述官方 Release 获取新 `.bin` 并更新本目录与校验值。
* 若 PawnIO 驱动版本过旧，可能因模块 ABI 不兼容而加载失败（`diagnose` 会报告
  `[FAIL] <模块>.module`）；请升级到 PawnIO 2.x。
