# 功能对照表：社区版 JiaoLong7.3 v0.3.10.0 ↔ jiaolong-rs

> 本文是历史验证记录：其中的 `jiaolong ...` 命令来自已移除的 `jlc-cli`。
> 那些能力现在只在 `jlc-core` 里、由 GUI 调用，命令本身不再可用。

图例：✅ 已实现并在真机验证 ・ 🟡 已实现，未在真机做写操作验证 ・ ⬜ 未实现（路线图）

## 硬件功能

| 功能 | 社区版实现 | jiaolong-rs 实现 | 状态 |
|------|-----------|------------------|------|
| 性能模式（均衡/狂飙/安静） | WMI `SystemPerMode` | `jiaolong mode` / `wmi.rs` | ✅（读；写入在验证脚本中执行过 balance） |
| Type-C 供电禁止狂飙 | `GetSP_IsTypeC()` | `smu`/`wmi` 的 `AcType` 检查 | ✅ |
| BIOS 风扇档位 22..58 | WMI `MaxFanSpeed` + `MaxFanSpeedSwitch` | `jiaolong fan set/auto` | ✅（22/42/58 实测转速变化） |
| 风扇转速读取 | WMI `CPUGPUFanSpeed` | `jiaolong fan get` | ✅ |
| EC 风扇曲线（泄漏协议） | 每秒写 EC `0xC83C/0xC83D/0xB20` | —（已移除） | ❌（本机 EC 写入不驱动风扇，满载复测 42–58 档转速恒 5750–5780） |
| 每模式风扇档位记忆 | `AppSettings.json` 三个字段 | `Config::fan_level_for_mode` | ✅（逻辑） |
| SPL / SPPT 功耗限制 | WMI `CPUPower` {2,w}/{3,w} | —（已移除，改用 SMU slow/fast） | ❌ |
| 温度墙 | WMI `CPUPower` {4,t} | —（已移除，改用 SMU Tctl） | ❌ |
| 自定义模式开关 | WMI `CPUPower` {0/1} | —（已移除） | ❌ |
| SMU slow/fast PPT | UXTU `--slow-limit/--fast-limit` ×1000 | `jiaolong power smu-slow/smu-fast`（MP1 手工握手） | ✅（TestMessage 双邮箱通过） |
| SMU Tctl 温度限制 | UXTU `--tctl-temp` | `jiaolong power smu-tctl` | ✅（下发 99 °C 成功） |
| 全核 Curve Optimizer | UXTU `--set-coall=1048576-n` | `jiaolong power co <n>`（RSMU `0x07`） | 🟡（编码已验证；未实际下发 CO） |
| 每核 CO | UXTU `--set-coper` | `smu::set_coper_raw` | ⬜（API 预留） |
| CPU 温度 | LHM（WinRing0 MSR/SMN） | PawnIO `AMDFamily17` SMN 0x59800 | ✅（73–99 °C） |
| CPU 封装功耗 | LHM MSR 能量计数 | `PackagePower`（MSR 0x…299/0x…29B） | ✅ |
| CPU 频率上限 | `powercfg PROCFREQMAX` | `jiaolong power freq-max`（powrprof） | 🟡 |
| 关闭睿频 | `powercfg PERFBOOSTMODE` | `jiaolong power boost on/off` | 🟡 |
| 核心停放上限 | `powercfg` CPMINCORES/CPMAXCORES | `jiaolong power cores N` | 🟡（百分比停车，非逐核；可见处理器数不变） |
| Windows 电源模式 | `powercfg /overlaysetactive` | `jiaolong power mode efficiency/balanced/performance` | 🟡 |
| GPU 传感器（温度/频率/功耗/风扇/显存） | LHM NVAPI/NVML | `jiaolong gpu status`（NVML） | ✅ |
| GPU 核心/显存偏移 | `NvAPIWrapper SetPerformanceStates20` | `jiaolong gpu oc --core --mem`（NVML `SetClockOffsets`） | ✅（读取到社区版残留 +100 MHz；写入 API 路径已跑通） |
| GPU 锁频/解锁 | `nvidia-smi -lgc/-rgc` | `jiaolong gpu lock/unlock`（NVML） | ✅（1200 MHz 锁定/解锁成功） |
| 安静性能模式（狂飙 + EC 定速） | 社区版 `QuietPerformancePage`（EC 直写） | —（已移除） | ❌（本机实测 EC 写入不驱动风扇，转速仍由温度曲线决定） |
| 键盘背光关闭 | WMI `RGBKeyboardBrightness=0`（MRID6 实测 Fn 关闭行为） | `jiaolong rgb preset off` | ✅ |
| 白光恒亮/亮度 | WMI `RGBKeyboardMode=Fixed` + `RGBKeyboardColor=FFFFFF` + Brightness 0..3 | `jiaolong rgb preset white --brightness N` | ✅（MRID6） |
| AutoCyclic / 软件彩虹 | WMI mode=1 在本机无动画；社区“彩虹”是软件循环写色 | **不提供** | — |
| 触摸板锁 | WMI `TPLock` | `jiaolong misc tp on/off` | 🟡 |
| Fn 锁 | WMI `FnLock` | `jiaolong misc fn-lock on/off` | 🟡 |
| 氛围灯/Logo 灯 | WMI `Ambientlight` | `jiaolong misc ambient on/off` | 🟡 |
| 显卡直连（MUX） | WMI `GPUMode` + 自动重启 | `jiaolong misc mux hybrid|discrete [--reboot]` | 🟡 |
| 锁屏降噪/解锁恢复 | `SessionSwitch` 事件 | ⬜ 路线图 | ⬜ |
| 自动模式（GPU 功耗阈值切模式） | `VariableMonitor` + AutoMode | ⬜ 路线图 | ⬜ |
| 开机自启（计划任务） | `JiaoLongPlus` 任务 | ⬜ 路线图 | ⬜ |
| OSD 服务启停 | `ServiceController BLDHotKeyService` | ⬜ 路线图 | ⬜ |
| Fn 热键 / HID 事件 | `HID_EVENT20` + 键盘钩子 | `wmi::listen_events`（API 已有，未接入 CLI） | 🟡 |
| 键盘 Caps/Num 灯状态 | 全局键盘钩子 | 未实现（与硬件控制无关） | ⬜ |
| WinRing0 检测/告警 | 无 | `jiaolong info/diagnose`（服务 + SHA1） | ✅ |
| 只读自检 | 无 | `jiaolong diagnose`（13 项） | ✅ |
| 演练模式 | 无 | `--dry-run` | ✅ |
| 卷轴式 CLI / JSON 输出 | 无（仅 `--minimize`） | `--json`（status/diagnose） | ✅ |

## 架构对照

| 层 | 社区版 | jiaolong-rs |
|----|--------|-------------|
| UI | WPF + MaterialDesign（单窗口 + 托盘） | CLI（`jlc-cli`）+ Tauri 图形界面（`jlc-gui`，WebView2，覆盖全部控制/监控） |
| 状态 | 程序目录 `AppSettings.json` + base64 `AppMachineInfo` | `%ProgramData%\jiaolong-rs\config.json` |
| WMI | 同步 `ManagementObject.InvokeMethod` | `wmi` crate + `IWbemClassObject` 原始字节数组 |
| EC | WinRing0 `WriteIoPortByte`（无安全检查） | 不访问（实测无效，已移除） |
| SMU | WinRing0 PCI 0xB8/0xBC + 自实现握手 | PawnIO `RyzenSMU`（RSMU ioctl + MP1 寄存器） |
| 传感器 | LibreHardwareMonitorLib（内嵌 WinRing0） | PawnIO `AMDFamily17` + NVML |
| GPU OC | NvAPIWrapper + `nvidia-smi` 子进程 | NVML 动态加载 |
| 电源 | `powercfg.exe` 子进程 | `powrprof.dll` 直接调用 |
| 反作弊兼容 | 手工 `StopAce()` 挂起进程 | 不做此类操作（不干预其他进程） |
| 管理员 | 清单 `requireAdministrator` | 按需 UAC（`jiaolong elevate`）+ 操作前检查 |
