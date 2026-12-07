# 协议参考（逆向结果）

> 本文是历史验证记录：其中的 `jiaolong ...` 命令来自已移除的 `jlc-cli`。
> 那些能力现在只在 `jlc-core` 里、由 GUI 调用，命令本身不再可用。

本文记录通过对社区版 `第三方蛟龙游戏控制中心.dll`（.NET 9，带 PDB）反编译、
以及对原版 `蛟龙游戏控制中心.dll`（.NET 6）对比分析得到的全部硬件协议，
并给出 `jlc-core` 的对应实现位置。

反编译工具：`ilspycmd`（ICSharpCode.Decompiler 11.2）。PDB 保留了源码文件名，
因此类/方法名与原始工程一致，逆向结论可直接映射回源码结构。

目标机器：

| 项 | 值 |
|----|-----|
| 机型 | MECHREVO Jiaolong Series MRID6（蛟龙 16 Pro，Insyde BIOS `MRID6_23_V35`） |
| CPU | AMD Ryzen 9 7940HX（family 0x19 / model 0x61 / stepping 0x2，Dragon Range） |
| GPU | NVIDIA RTX 4070 Laptop（device id 0x2820） |
| 系统 | Windows 11，PawnIO 2.2.0.0 |

---

## 1. 社区版技术栈

`第三方蛟龙游戏控制中心.dll` 反编译出的关键命名空间：

```
BLD.WMIOperation/        厂商 ACPI-WMI 封装（原版同名，未改动）
RyzenSmu/                Smu.cs, Addresses.cs, SMUCommands.cs（UXTU 的 SMU 代码）
Universal_x86_Tuning_Utility.Scripts/   Family.cs, RyzenAdj_To_UXTU.cs
Universal_x86_Tuning_Utility.Scripts.AMD_Backend/  Mem_Timings.cs
EC.RW/                   ECRW_Tool.cs（泄漏的 EC 风扇协议）
OpenLibSys/              Ols.cs（WinRing0 完整封装）
OpenLibSys_Mem/          Ols.cs（物理内存映射版 WinRing0 封装）
NVIDIA/                  NvTuning.cs（NVAPI + powercfg + nvidia-smi）
GamingControlCenter/     MainWindow.cs（3238 行的主逻辑）
Models/                  Fan.cs, CPUPower.cs, CPUTempWall.cs, Keyboard.cs, ...
```

社区版相对原版新增的功能 = UXTU 的 SMU 调参 + 泄漏的 EC 风扇曲线 +
NvAPIWrapper 显卡超频 + LibreHardwareMonitor 传感器；原版的 WMI 控制层被完整保留。

* 入口参数只有 `--minimize`（`App.OnStartup`）。
* 清单要求 `requireAdministrator`。
* 进程互斥名：`JiaoLongPlus2.0`。
* 状态文件：程序目录 `AppSettings.json`（v0.3.10.0，字段见 §7）。

### WinRing0 依赖

```
第三方蛟龙游戏控制中心.sys   14544 字节  SHA1 D25340AE8E92A6D29F599FEF426A2BC1B5217299
WinRing0x64.sys              14544 字节  同上（同一文件）
WinRing0x64.dll              62976 字节  OpenLibSys 1.3.0.18 用户态 DLL
服务名  R0第三方蛟龙游戏控制中心   ImagePath \??\...\第三方蛟龙游戏控制中心.sys  Start=3
```

签名主体 `CN=Noriyuki MIYAZAKI, E=hiyohiyo@crystalmark.info`，有效期
2007-09-24 ~ 2008-09-24（已过期十余年）。该驱动向任意用户态进程开放：

* `\\.\WinRing0_1_2_0` 设备 + IOCTL：读/写任意 I/O 端口、读写 MSR、
  `MapPhysToLin` 映射任意物理内存（`Ols.MapPhysToLin` / `OpenLibSys_Mem` 使用）。
* 这正是 Microsoft 漏洞驱动阻止列表（Vulnerable Driver Blocklist）中
  WinRing0 系列被拦截的原因；社区版因此需要用户额外允许该驱动加载。

`jiaolong info` / `jiaolong diagnose` 会通过注册表
`HKLM\SYSTEM\CurrentControlSet\Services\*` 枚举驱动服务，匹配镜像路径中的
`winring0` / `jiao` / `蛟龙`，并对 `.sys` 做 SHA1 比对。

---

## 2. 厂商 ACPI-WMI 接口（无需驱动）

社区版 `BLD.WMIOperation.WMIMethodServices.ExcMethod`：

| 项 | 值 |
|----|-----|
| 命名空间 | `root\WMI` |
| 类 | `MICommonInterface` |
| 实例 | `MICommonInterface.InstanceName='ACPI\PNP0C14\MIFS_0'` |
| 方法 | `MiInterface(InData: uint8[32]) -> OutData: uint8[32]` |

### 2.1 输入报文

```
InData[0] = 0
InData[1] = 0xFA (Get) | 0xFB (Set)
InData[2] = 0
InData[3] = 方法 ID
InData[4..] = 参数
```

### 2.2 方法 ID（`WMIMethodName`）

| ID | 名称 | 读写 | 说明 |
|----|------|------|------|
| 8 | SystemPerMode | R/W | 0=均衡 1=狂飙 2=安静 0xFF=未知 |
| 9 | GPUMode | R/W | 0=混合 1=独显直连 |
| 10 | RGBKeyboardStatus | R | |
| 11 | FnLock | R/W | 0=关 1=开 |
| 12 | TPLock | R/W | 触摸板锁 |
| 13 | CPUGPUFanSpeed | R | OutData[4..5]=CPU RPM(LE16)，[6..7]=GPU RPM(LE16) |
| 14 | GPUFanSpeed_NotUse | R | 未使用 |
| 15 | Ambientlight | R/W | 氛围灯/Logo 灯 |
| 16 | RGBKeyboardMode | R/W | 声明值：0=Off 1=AutoCyclic 2=Fixed 3=CustomColors；**MRID6 实测：Off 写入被忽略，AutoCyclic 可读回但 LED 不动画** |
| 17 | RGBKeyboardColor | R/W | OutData[4]=R [5]=G [6]=B；MRID6 写颜色会强制切到 Fixed |
| 18 | RGBKeyboardBrightness | R/W | 声明范围 0..10、128=Auto；**MRID6 实测可用 0..3，Fn 关灯后读到 0** |
| 19 | SystemAcType | R | 1=Type-C 2=圆口 |
| 20 | MaxFanSpeedSwitch | W | 手动风扇开关 |
| 21 | MaxFanSpeed | R/W | BIOS 风扇档位 22..58（RPM/100）；**每模式另有窗口**，见 §7.3 |
| 22 | CPUThermometer | R | 单字节温度（BIOS 视角） |
| 23 | CPUPower | R/W | 自定义模式子命令，见下 |

`CPUPower` 的 Set 参数（社区版 `Models/CPUPower.cs`、`MainWindow.SetSP_CustomMode`）：

```
[1]              打开自定义模式（payload 只有 1 字节，InData[4]=1）
[0]              关闭自定义模式（InData[4]=0）
[2, watts]       SPL 长时功耗（W）
[3, watts]       SPPT 短时功耗（W）
[4, celsius]     温度墙（°C）
```

Get 时 `InData[4]` 返回当前自定义模式状态（1=开）。社区版默认值：
SPL 101 W、SPPT 105 W、温度墙 99 °C；7 系 CPU 把 SPL 限制到 75..85 且默认 82。

### 2.3 事件

```
WQL: SELECT * FROM HID_EVENT20      (root\WMI)
EventDetail: uint8[8]
  [0] 事件类型（1 = HotKey）
  [1] 事件名（WMIEventName）
  [2..3] 值（风扇事件为大端 16 位）
```

事件名（节选）：4=AirPlaneMode 5=RGBKeyboardBrightness 6=TouchPadState
7=FnState 8=RGBKeyboardMode 9=CapsLkState 10=AmbientlightState 13=NumLockState
15=SystemPerMode 26=CPUFanSpeed 32=GPUFanSpeed 33=WinKeyLock。

实现：`crates/jlc-core/src/wmi.rs`（`Wmi` 结构、`Method` 枚举、快照、事件订阅）。

---

## 3. EC 风扇协议（"泄漏的 EC 通信协议"）

> **本工具已不再使用该协议控制风扇**（2026-12-06 移除，理由见 `docs/GUI.md`）。
> 以下保留为协议记录；`ec` 模块与对应 PawnIO 模块已删除，本项目不再访问 EC。

社区版自己弹出的帮助文本写道："此模式会固定为狂飙模式……通过泄漏的EC通信协议实现，
通过线性插值控制"。实际实现位于 `RyzenSmu/Smu.cs` + `EC.RW/ECRW_Tool.cs`。

### 3.1 访问通道

不走标准 ACPI EC（0x62/0x66），而是通过 LPC Super I/O 窗口 `0x4E/0x4F`：

```
outb(0x4E, 0x2E); outb(0x4F, 0x11);   // 选择子寄存器：地址高字节
outb(0x4E, 0x2F); outb(0x4F, hi);
outb(0x4E, 0x2E); outb(0x4F, 0x10);   // 选择子寄存器：地址低字节
outb(0x4E, 0x2F); outb(0x4F, lo);
outb(0x4E, 0x2E); outb(0x4F, 0x12);   // 数据寄存器
outb(0x4E, 0x2F); outb(0x4F, data);
```

即 SuperIO slot 1 的寄存器 `0x2E` 是"子寄存器选择器"，`0x2F` 是数据口；
子寄存器 `0x10`=地址低、`0x11`=地址高、`0x12`=数据。社区版在每次操作前会检查
`ECStatus()`（IBF/OBF 位）但注释掉的延时让它形同虚设。

### 3.2 寄存器

| EC 地址 | 含义 | 写入值 |
|---------|------|--------|
| `0xC83C` | CPU 风扇档位 | `RPM / 100`（18..58） |
| `0xC83D` | GPU 风扇档位 | 同上 |
| `0x0B20` | 风扇控制源位图 | bit1=1 时 EC/OS 接管风扇；`Fan_Clear` 写 0 |
| `0x2000/0x2001` | 芯片 ID（`Write_EC_Init` 读取） | 0x55 时会置 `0x1060` 的 bit7 |
| `0x1060` | 芯片版本/控制 | |

温度曲线模式下：先 `SystemPerMode = PerformanceMode(狂飙)`，然后每秒
`level = clamp(curve_rpm / 100, 18, 58)` 写入 `0xC83C/0xC83D`，再写 `0xB20 |= 2`
（社区版实际是直接写 2，见下）。

### 3.3 社区版 Read_EC_EX 是坏的（已用 IL 验证）

反编译出的 `Read_EC_EX` 在写完地址后，把局部变量 `b`（初值 0）**写进**数据口并
返回 `b`，即永远返回 0；IL 中只有 `WriteIoPortByte` 调用，没有 `ReadIoPortByte`。
因此：

* `Fan_Speed` 里 `b = Read_EC_EX(2848); b |= 2; Write_EC_EX(2848, b)` 实际等价于
  **直接写 2**；
* `Write_EC_Init` 永远读不到芯片 ID，初始化分支不会执行。

`jlc-core` 的实现（`crates/jlc-core/src/ec.rs`）：

* 用 PawnIO `LpcIO` 模块复刻同一套写序列（`ioctl_select_slot(1)` +
  `ioctl_pio_outb`），完全等价；
* 额外实现只读回读（`read_ec`，仅写选择器不写数据），用于诊断/自检；
* 显式写 `0xB20 = 0x02` 而不是读改写，避免把不可靠的回读值 OR 进控制寄存器；
* `fan auto` / 退出曲线模式时写 `0xC83C/0xC83D/0xB20 = 0`（等价社区版
  `ECRW_Tool.Fan_Clear`）。

### 3.4 本机实测：这套写入不驱动风扇

2026-12-05 直接写 `0xC83C/0xC83D` 并把 `0x0B20` 置 bit1（`fan ec-level`），回读与写入一致
（`mode=0x02`、`CPU/GPU = 18/40/58`），但转速在安静模式 67–75 °C 下始终 ≈2170 RPM；
狂飙下 18/50/58 也全是 ≈3050–3160 RPM。同一时刻 BIOS 档位 58 也只有 3152 RPM，说明
**档位是上限**，实际转速由固件温度曲线决定。

结论：本机 EC 通道写不进去（或不被固件采纳），社区版"安静性能模式"的风扇部分在本机是
无效的；也不能用它拿到"狂飙 + 低速"。回读成功不能作为生效判据。2026-12-06 prime95 满载
复测（level 42–58 转速恒 5750–5780 RPM）后，整条功能连同 `ec` 模块一起移除。

---

## 4. AMD SMU 调参

社区版把 UXTU 的 SMU 代码整段搬进 `RyzenSmu/`，通过 WinRing0
读写 PCI 配置空间 `0:0.0` 的 `0xB8/0xBC`（老平台）或 `0xC4/0xC8`（Zen4）
间接访问 SMU 邮箱。`RyzenSmu/Addresses.cs` 中的命令表与 RyzenAdj
`lib/api.c` 完全一致。

### 4.1 双邮箱

Dragon Range / Fire Range（本机 7940HX）：

| 邮箱 | MSG | RSP | ARG base | 来源 |
|------|-----|-----|----------|------|
| MP1 | `0x3B10530` | `0x3B1057C` | `0x3B109C4` | RyzenAdj `MP1_C2PMSG_*_4` |
| RSMU/PSMU | `0x3B10524` | `0x3B10570` | `0x3B10A40` | RyzenAdj `PSMU_C2PMSG_*_2` |

UA 优先级：`fast-limit` 等功耗命令走 MP1，`set-coall` / `set-coper` 走 RSMU。

### 4.2 命令 ID（Dragon Range / Fire Range）

| 命令 | 邮箱 | ID | 参数 |
|------|------|----|------|
| stapm-limit | MP1 | `0x4F` | 毫瓦 |
| fast-limit (PPT fast) | MP1 | `0x3E` | 毫瓦 |
| slow-limit (PPT slow) | MP1 | `0x5F` | 毫瓦 |
| stapm-time | MP1 | `0x4E` | 秒 |
| slow-time | MP1 | `0x60` | 秒 |
| tctl-temp | MP1 | `0x3F` | °C |
| set-coall | RSMU | `0x07` | 20 位补码，`0x100000` = 0 偏移 |
| set-coper | RSMU | `0x06` | 每核 CO 表 |
| TestMessage | 两者 | `0x01` | arg0=任意值，回显于 arg0 |

（其它家族的表见 `crates/jlc-core/src/smu.rs` 的 `SmuPlatform::for_cpu`，
包含 Phoenix/HawkPoint/Strix、Rembrandt、Cezanne/Renoir。）

### 4.3 邮箱握手

```
1. 等待 RSP == 0（上一条完成）；仍非 0 则写 0 复位
2. 依次写 ARG+0/4/8/12/16/20
3. 写 MSG = 命令 ID
4. 轮询 RSP，直到非 0（超时约 2000 * 50µs）
5. RSP == 1 成功；0xFC 忙 / 0xFD 前置条件 / 0xFE 未知命令 / 0xFF 失败
6. 回读 6 个 ARG
```

### 4.4 PawnIO `RyzenSMU` 模块

官方模块（PawnIO.Modules 0.2.12）提供：

| ioctl | 参数 | 说明 |
|-------|------|------|
| `ioctl_get_code_name` | — | 返回 codename 枚举（本机 28 = DragonRange） |
| `ioctl_get_smu_version` | — | 本机返回 `0x005462A5` |
| `ioctl_send_smu_command` | `[cmd, a0..a5]` → `[a0..a5]` | 模块内完成 RSMU 握手，cmd 限 8 位 |
| `ioctl_read_smu_register` | `[addr]` → `[value]` | 地址白名单 `0x3B10000..0x3B10FF0` 等 |
| `ioctl_write_smu_register` | `[addr, value]` | 同上 |
| `ioctl_read_pm_table` / `ioctl_update_pm_table` / `ioctl_resolve_pm_table` | — | PM 表（未使用） |

模块内部用 `pci_config_write_dword(0,0,0,0xC4/0xC8)` 访问 SMU（Zen4 路径），
并对地址范围做校验。因此 `jlc-core`：

* RSMU 命令 → `ioctl_send_smu_command`；
* MP1 命令 → 用 `ioctl_read/write_smu_register` 在用户态实现 §4.3 的握手
  （地址正好落在模块白名单内）。

所有 SMU 调用前会获取命名互斥量 `\BaseNamedObjects\Access_PCI`（与
LibreHardwareMonitor/HWiNFO 的约定一致）。

---

## 5. CPU 传感器

社区版用 LibreHardwareMonitorLib 0.9.4（内嵌 WinRing0）读 CPU 温度/功耗。
`jlc-core` 用 PawnIO `AMDFamily17` 模块复刻：

* Tctl：SMN `0x00059800`（`THM_TCON_CUR_TMP`）
  `temp = ((raw >> 21) & 0x7FF) * 125`（毫摄氏度）；
  若 `raw & 0x80000` 或 `(raw & 0x30000) == 0x30000` 则再 `- 49 °C`。
* 封装功耗：MSR `0xC0010299`（`MSR_PWR_UNIT`，ESU=[12:8]）+
  `0xC001029B`（`MSR_PKG_ENERGY_STAT`，32 位累加能量），
  `W = Δenergy * 0.5^ESU / Δt`。
* 频率：Windows 性能计数器（`GetSystemInfo` 提供核数），未做逐核 APERF/MPERF。

实现：`crates/jlc-core/src/smu.rs`（`cpu_temperature`、`PackagePower`）、
`crates/jlc-core/src/device.rs`（核数、平台探测）。

---

## 6. 显卡

社区版三条路径：

1. `LibreHardwareMonitorLib`（内部 NVAPI/NVML）读传感器；
2. `NvAPIWrapper` 的 `GPUApi.SetPerformanceStates20` 设 P0 状态的
   core/mem 偏移（单位 kHz，`core*1000` / `mem*1000`），Pstate id =
   `P0_3DPerformance`；
3. `powershell nvidia-smi -lgc min,max` 锁频、`nvidia-smi -rgc` 解锁，
   `GetClockBoostLock` 读取当前锁。

`jlc-core` 统一用 `nvml.dll`（驱动自带）：

* 监控：`nvmlDeviceGetTemperature/ClockInfo/UtilizationRates/PowerUsage/
  FanSpeed_v2/FanSpeedRPM/MemoryInfo`
* 锁频：`nvmlDeviceSetGpuLockedClocks` / `ResetGpuLockedClocks`（等价 `-lgc`），
  显存同理
* 偏移：`nvmlDeviceSetClockOffsets` / `GetClockOffsets`
  （`nvmlClockOffset_v1_t`，`clockType = NVML_CLOCK_GRAPHICS(0) / MEM(2)`，
  `pstate = 0`）；旧驱动回退到 16 字节 v0 结构
* 未导出上述符号时返回明确错误，而不是静默失败

实现：`crates/jlc-core/src/gpu.rs`。

---

## 7. 电源与配置

### 7.1 Windows 电源设置（`NVIDIA/NvTuning.cs` 的 GUID）

| 设置 | GUID |
|------|------|
| 处理器子组 | `54533251-82be-4824-96c1-47b60b740d00` |
| PROCFREQMAX（最大频率 MHz） | `75b0ae3f-bce0-45a7-8c89-c9611c25e100` |
| PERFBOOSTMODE（睿频，0=关 2=开） | `be337238-0d82-4146-a960-4f3749d470c7` |
| PROCTHROTTLEMAX | `bc50-3e0d-38a9-4975-a2e7-e4b4-1f7f-3f5b` |
| CPMINCORES（核心停放下限，%） | `0cc5b647-c1df-4637-891a-dec35c318583` |
| CPMAXCORES（核心停放上限，%；社区版误标为「线程调度策略」） | `ea062031-0e34-4ff1-9b6d-eb1059334028` |
| 性能策略 | `36687f9e-e3a5-4dbf-b1dc-15eb381c6863` |

Windows 11 电源模式叠加（`PowerSetActiveOverlayScheme`）：
`961cc777-2547-4f9d-8174-7d86181b8a7a`（最佳能效）、
`ded574b5-45a0-4f42-8737-46345c09c238`（最佳性能）、全 0（平衡）。

社区版用 `powercfg.exe` 子进程实现；`jlc-core` 直接调用 `powrprof.dll`
（`PowerWriteACValueIndex` 等），Windows 11 overlay API 在头文件里缺失，
用 `libloading` 动态解析。

### 7.2 粒度：没有逐核心写入通道

`PowerWriteACValueIndex` / `PowerWriteDCValueIndex` 只接受「方案 + 子组 + 设置」一个
`DWORD`，不含处理器索引，所以一切写入都作用于整个处理器组。`powercfg -qh SCHEME_CURRENT
SUB_PROCESSOR` 的输出同样印证：每个设置只有「当前交流/直流设置索引」一个值，唯一带类别
后缀的是异构 CPU 的效率类设置（`CPMINCORES1`、`CPMAXCORES1`、`PROCFREQMAX1/2`、
`PROCTHROTTLEMAX1/2`、`PERFEPP1/2`）。本机 7940HX 全部 32 个逻辑处理器都是 class 0，
这些 `*1`/`*2` 设置存在但不会命中任何核心。

逐核**读**存在：`CallNtPowerInformation(ProcessorInformation)` 返回
`PROCESSOR_POWER_INFORMATION[]`（每逻辑处理器一条，含 `MaxMhz`/`CurrentMhz`/`MhzLimit`/
`MaxIdleState`/`CurrentIdleState`）。本机实测 32 条、`MaxMhz=2401`；但 `CurrentMhz` 在
CPPC 平台不跟随真实频率（只在 1984/2401 之间跳），真实每核频率要取
`Win32_PerfFormattedData_Counters_ProcessorInformation` 每实例的 `% Processor Performance`
× `MaxClockSpeed`（实测同一时刻各核 57%–186%）。

逐核**写**只能下沉到 MSR/CPPC 或 SMU。本机可用的入口是 SMU per-core Curve Optimizer
（RSMU `0x06`），全核为 `0x07`；MECHREVO 侧没有暴露任何逐核电源策略。

### 7.3 BIOS 风扇档位的模式窗口

`MaxFanSpeed`（方法 21）写入后按**当前性能模式**判断有效性，窗口为
安静 22–35 / 均衡 35–50 / 狂飙 50–58（单位 100 RPM）。绕过厂商控制台直写实测：

| 写入位置 | 固件行为 |
|---|---|
| 窗口内 | 按 `RPM ≈ 档位 × 100` 执行（70–100 °C 内不随温度变化） |
| 高于上限 | 压到上限（均衡写 51 → 实测 5002 RPM） |
| 低于下限 | **整条丢弃**，风扇回退到自动温度曲线（读回仍是 30，但实测 4278 RPM） |

所以"读回成功"不能当作生效判据；低于下限是唯一会变吵的方向。厂商的"自定义"模式没有
独立窗口，它的 50–58 来自 UI 分支（自定义页复用狂飙那组常量），不是固件模式。

“自定义”本身只是 `CPUPower`（方法 23）的打开标志：`Set_CustomMode` 同时写温度墙/SPL/SPPT，
但不修改 `SystemPerMode`，因此**不参与风扇窗口判定**。实测安静模式 + 自定义开/关，档位 50
（狂飙窗口内、安静窗口外）两种情况都跑 ≈3450–3530 RPM（安静自动曲线），没有变成 5000 RPM。

### 7.4 BIOS 自定义模式（`CPUPower`，方法 23）

> **本工具已不再暴露该功能**（2026-12-06 移除面板与全部子命令，理由见 `docs/GUI.md`）。
> 以下保留为协议记录：cmd 2/3 写的正是 SMU 的 STAPM + PPT slow / PPT fast，直接走
> SMU 邮箱更简单、范围也更宽。

| cmd | 含义 | 实测落点 |
|---|---|---|
| 0 | 自定义模式开关 | **开启时固件保存当前性能模式并强制切到狂飙；关闭时恢复保存的那个模式** |
| 2 | SPL | PM table 的 STAPM 限制 + PPT slow 限制 |
| 3 | SPPT | PM table 的 PPT fast 限制 |
| 4 | 温度墙 | 无读回接口，只能确认写入成功 |

只有 `cmd 0` 打开后 `2/3/4` 才被 BIOS 采用。开启时固件顺带切换性能模式，所以风扇窗口
（50–58）与 GPU 功率预算（enforced ≈115 W）都会跳到狂飙档。自定义期间切换性能模式，
SPL/SPPT 会被该模式预设覆盖——厂商控制台也踩这个坑，它不会自动重放自定义值。

### 7.4.1 SPL/SPPT 与 AMD 的 STAPM/PPT 是两套名字

| 厂商旋钮 | 写入的 SMU 限制 | AMD 机制 |
|---|---|---|
| SPL（长时功耗） | STAPM 限制 **和** PPT slow 限制，两处都写成 SPL | STAPM = Skin Temperature-Aware Power Management：按皮肤/外壳温度模型的**长时间窗**平均功率；PPT slow 是较短时间窗的包功率平均。二者是不同寄存器、不同窗口，同时生效时取更紧的那个，所以 OEM 把 SPL 同时写进两处 |
| SPPT（短时功耗） | PPT fast 限制 | PPT = Package Power Tracking，fast 为**秒级爆发**上限 |

实测（一次性探针，狂飙、自定义开）：预设 STAPM/PPT slow 为 101/105（两者
本来就不同，证明是两条寄存器）；写 SPL=95 → 95 / – / 95；再写 SPL=105 → 105 / – / 105
（slow 从 95 被**抬高**到 105，说明 SPL 是直接写值而不是"夹到 ≤SPL"）；写 SPPT=110 →
fast=110，slow 不变。

所以"SPL 和 STAPM 控制同一个配置"只是因为它们描述的是同一档**长时预算**：SPL 是 BIOS 的
一个旋钮，STAPM 是它写入的其中一个 AMD 限制；同一档预算还额外写了一条 PPT slow，用来在
较短窗口上再兜一层。时间窗（STAPM time / slow time，SMU 命令 `0x4E` / `0x60`）BIOS 没有
暴露，属于另一套参数。

GPU 释放功耗没有任何写入通道：NVML `nvmlDeviceSetPowerManagementLimit` 返回
`NVML_ERROR_NOT_SUPPORTED`；原版只把 NVAPI 用于温度/占用，社区版只做频率/显存偏移。

### 7.2 社区版设置文件

`AppSettings.json`（v0.3.10.0）：

```json
{
  "Version": "0.3.10.0",
  "FastestModeFanSpeedSaveValue": 58,
  "PlayingModeFanSpeedSaveValue": 42,
  "WorkModeFanSpeedSaveValue": 22,
  "IsInCustomMode": 0,
  "CpuTempWallData": 99, "SplData": 101, "SpptData": 105,
  "CoreClockOffsetData": 100, "CpuFrequency": "4800", "GpuFrequency": "2000",
  "TcListLocal": [2200,3000,3500,4000,4500,5800],
  "CpuTemperatureWall": "80", "CpuVoltage": "20",
  "GpuFreqOC": "0", "GpuMemoryOC": "0",
  "CPUPowerConsumptionValue": 55, "PLNumValue": 45,
  "TemperatureCurveAutoStart": false, "DisableTurboBoost": false,
  "TempWall": false, "VoltageStatus": true, "PLLStatus": false,
  "SLLStatus": false, "AutoModeStatus": false
}
```

原版另有 `AppMachineInfo`：每行一个 base64 值（行顺序即字段），
例如 `MC4zLjEyLjA=` = `0.3.12.0`。

`jlc-core` 的 `Config`（`crates/jlc-core/src/config.rs`）保留了语义对应的
字段（风扇档位/曲线/功耗/GPU/开关），但不追求文件格式兼容。

### 7.3 其它行为（供后续实现参考）

* 锁定/解锁（`SystemEvents.SessionSwitch`）：锁屏时风扇 22 档 + 安静模式 +
  关睿频；解锁恢复。
* 开机自启：计划任务 `JiaoLongPlus`，动作 `exe --minimize`，最高权限。
* OSD 服务：通过 `ServiceController` 启停 `BLDHotKeyService`。
* 全局键盘钩子（`WH_KEYBOARD_LL`）+ `HID_EVENT20` 事件处理 Fn 功能键。
* 自动模式（AutoMode）：60 秒窗口内 GPU 功耗 > 26 W 累计 10 次则切均衡，
  否则安静。
