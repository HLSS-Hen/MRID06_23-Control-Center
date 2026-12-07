# 安全性说明

> 本文是历史验证记录：其中的 `jiaolong ...` 命令来自已移除的 `jlc-cli`。
> 那些能力现在只在 `jlc-core` 里、由 GUI 调用，命令本身不再可用。

## 1. 为什么要替换 WinRing0

社区版"第三方蛟龙游戏控制中心"（JiaoLong7.3）安装并加载了一个**改名的
WinRing0 1.2.0.5**：

```
C:\Program Files (x86)\JiaoLong7.3\第三方蛟龙游戏控制中心.sys
  SHA1 D25340AE8E92A6D29F599FEF426A2BC1B5217299（与 WinRing0x64.sys 相同）
  签名证书有效期 2007-09-24 ~ 2008-09-24
服务 R0第三方蛟龙游戏控制中心（boot start, running）
```

WinRing0 的设计目标是让用户态程序直接访问硬件，它**不检查调用者**：

* `ReadIoPortByte/WriteIoPortByte` — 任意 I/O 端口读写；
* `ReadMsr/WriteMsr` — 任意 MSR 读写（可改 CPU 频率、关闭 SMEP/SMAP 等）；
* `MapPhysToLin` + `ReadMemory/WriteMemory` — 任意物理内存映射与读写，可绕过
  内核地址空间隔离（这是各类 BYOVD 攻击链的核心组件）；
* 驱动本身没有 ACL/签名/白名单限制，任何进程（包括低权限/恶意软件）都能打开
  `\\.\WinRing0_1_2_0` 并下发 IOCTL。

因此：

* Microsoft 的易受攻击驱动阻止列表会拦截该驱动，安装后系统可能提示并禁用；
* 杀软/EDR 普遍将其判为风险；
* 一旦本机被入侵，攻击者可直接把该驱动当作内核读写原语使用。

本仓库**不包含、不复制、不加载**该驱动；`jiaolong info` / `diagnose` 会检测并报告
它的存在（服务 + 文件 + SHA1），但不会自动删除——删除需要管理员手动操作，见 §4。

## 2. PawnIO 的安全模型

PawnIO（<https://pawnio.eu>）是一个微软签名的内核驱动，设计上只做"受限硬件访问"：

1. 用户态打开设备后，只能加载**PawnIO 项目签名的 Pawn 模块**；
2. 每个模块在加载时做签名校验（RSA/SHA-256），失败即拒绝；
3. 模块在 Pawn 虚拟机里运行，能用的 native 函数有限（`io_in_byte`、
   `msr_read`、`pci_config_read_dword` 等），且**由模块自己决定允许的地址范围**；
4. 所有 IOCTL 走 `METHOD_BUFFERED`，参数数量/长度由模块签名固定
   （`DEFINE_IOCTL_SIZED`），不存在任意内存拷贝；
5. 设备对象 `FILE_DEVICE_SECURE_OPEN`，默认 ACL 仅管理员可打开。

本项目使用的 2 个官方模块与其约束：

| 模块 | 暴露的 ioctl | 约束 |
|------|--------------|------|
| `RyzenSMU` | `ioctl_send_smu_command`, `ioctl_read/write_smu_register`, PM 表 ioctl | 命令 ID 限 8 位；寄存器地址白名单（0x3B10000-0x3B10FF0 等）；内核态握手 |
| `AMDFamily17` | `ioctl_read_msr`, `ioctl_write_msr`, `ioctl_read_smn` | MSR 白名单（PSTATE/PWR/CPPC/SMCA 等）；SMN 仅经 AMD PCI 0x60/0x64 |

与本项目相关的结论：

* **SMU 调参**只走 `RyzenSMU`，地址/命令范围受模块校验，模块内完成完整握手；
* 需要读 CPU 温度时用 `AMDFamily17` 的白名单 MSR/SMN，不需要 `MapPhysToLin`；
* 本项目的代码里**没有任何** `MapPhysToLin` / 任意物理内存读写路径。

## 3. jiaolong-rs 自身的限制

代码中所有写路径都会先经过 `crates/jlc-core/src/safety.rs`：

| 项 | 范围 | 来源 |
|----|------|------|
| BIOS 风扇档位 | 22..58（≈2200..5800 RPM） | 厂商 WMI；固件再按性能模式限制（安静 22–35 / 均衡 35–50 / 狂飙 50–58，实测） |
| SMU PPT | 15..200 W | **本项目工程护栏**；SMU 邮箱不校验，RyzenAdj 也是原样下发 |
| SMU Tctl | 60..105 °C | 同上（105 是否等于 Tjmax 未核实，固件可能自己再夹一层） |
| Curve Optimizer | -50..+50 | 本项目护栏；SMU 的 20-bit 编码本身支持更大步进 |
| GPU 核心/显存偏移 | -200..250 / -500..1000 MHz | 社区版 UI 范围，NVML 另有驱动侧校验 |
| GPU 锁频 | 400..2500 MHz | NVML 硬件范围 + 本项目护栏 |
| CPU 频率上限 | 1500..5400 MHz | powrprof 接受任意 MHz；范围由本项目设定 |

**这些范围的来源只有三类，份量完全不同**：

1. **实测的固件限制**——只有风扇档位的每模式窗口属于这一类（写越界会被固件丢弃或夹取，
   见 `docs/GUI.md` 的风扇窗口实测表）；
2. **厂商 UI 的约定**——历史上 SPL/SPPT/温度墙的上下限抄自原版控制台滑块（固件收到的是
   一个 byte，越界值是否被采纳没有实测）；这套 WMI 面板已整体移除，相关常量一并删除；
3. **本项目自己的护栏**——SMU 的 PPT/Tctl/CO 范围没有任何固件校验兜底（SMU 邮箱只收
   一个 32 位值，PawnIO 的 `RyzenSMU` 模块也只校验命令 ID 与寄存器地址，不校验数值），
   越界的后果完全由本工具的 clamp 拦在外面。这也是为什么这些值不适合放开。

其它保护：

* `--dry-run` 只打印计划，不打开任何设备、不写任何寄存器；
* SMU 写入前获取 `Access_PCI` 命名互斥量，EC 写入前获取
  `Access_ISABUS.HTP.Method`，避免与其他硬件工具并发访问；
* 不提供"关闭显卡功耗限制/100 °C 强制降频"这类社区版 `QuietPerformanceMode_Click`
  的极端选项：该功能在社区版中自述"未经充分测试"。

## 4. 建议的清理步骤（可选）

如果不再使用社区版，建议以管理员身份清理 WinRing0：

```powershell
# 1) 停止并删除服务（服务名以实际为准，jiaolong info 会打印）
sc.exe stop "R0第三方蛟龙游戏控制中心"
sc.exe delete "R0第三方蛟龙游戏控制中心"

# 2) 停止社区版控制中心进程后删除目录
#    （先确认已切换为 jiaolong-rs 控制风扇）
Remove-Item -Recurse -Force 'C:\Program Files (x86)\JiaoLong7.3'
```

清理后 `jiaolong info` 的警告会消失，`jiaolong diagnose` 不再报告
`known_winring0_hash`。

## 5. 残余风险

* PawnIO 驱动本身是高权限组件；只应从官网安装并保持更新。
* 本项目的 `diagnose` 会调用 SMU TestMessage（命令 0x01）做写路径自检：它不改变
  任何限制，但确实会向 SMU 邮箱写入一次。若不希望任何写操作，用
  `jiaolong info` / `jiaolong fan get` 等纯读命令。
* CPU 电压/CO 设置错误可能导致蓝屏或不稳定。本项目把 CO 限制在 -50 以内，且
  仅在你显式执行 `power co` 时下发；重启后 SMU 设置会恢复默认（不会持久化）。
* GPU 超频/锁频由 NVML 执行，驱动侧有硬件保护，但仍可能因个体差异不稳定；
  显卡崩溃通常由驱动重置恢复。
