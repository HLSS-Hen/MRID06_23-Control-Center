# 蛟龙游戏控制中心（jiaolong-rs）

用 Rust 重写的 **MECHREVO 蛟龙 (JiaoLong / MRID6)** 控制工具，目标是在 **不依赖
WinRing0** 的前提下复刻已停止维护的社区版"第三方蛟龙游戏控制中心"（JiaoLong7.3，
v0.3.10.0）的全部硬件功能。

本项目是对以下两个已停止维护程序的**净室重实现**：

| 程序 | 状态 | 问题 |
|------|------|------|
| `C:\Program Files (x86)\蛟龙游戏控制中心`（官方原版，.NET 6） | 已停更 | 铭瑄/Insyde WMI + `KaronOC.dll`（NVAPI 原生库），无风扇曲线/功耗调参 |
| `C:\Program Files (x86)\JiaoLong7.3`（社区修改版，.NET 9） | 已停更 | **捆绑改名的 WinRing0 1.2.0.5 驱动**，任意进程可读写端口/MSR/物理内存 |

> 本机实测：社区版的服务 `R0第三方蛟龙游戏控制中心` 加载的
> `第三方蛟龙游戏控制中心.sys` 与 `WinRing0x64.sys` 完全相同
> （SHA1 `D25340AE8E92A6D29F599FEF426A2BC1B5217299`，签名证书 2008 年过期）。
> `jiaolong info` 会自动检出该驱动并给出警告。

## 安全模型：改用 PawnIO

社区版通过 WinRing0 直接操作硬件；本项目的所有硬件访问都经过
[PawnIO](https://pawnio.eu)（微软签名的驱动，只执行 PawnIO 项目签名的模块）：

| 硬件通道 | 社区版 | jiaolong-rs |
|---------|--------|-------------|
| BIOS 设置（性能模式/风扇表/RGB/触摸板/Fn/MUX） | ACPI-WMI `MICommonInterface` | 同左，直接 COM 调用（无需驱动） |
| SMU 调参（PPT/Tctl/Curve Optimizer） | WinRing0 PCI 配置空间 | PawnIO `RyzenSMU` 模块（仅允许 SMU 寄存器窗口，内核态完成握手） |
| CPU 温度/功耗 | LibreHardwareMonitor + 内嵌 WinRing0 | PawnIO `AMDFamily17` 模块（SMN/MSR 只读白名单） |
| GPU 监控/超频 | NVAPI + `nvidia-smi` 子进程 | `nvml.dll` 动态加载（`nvmlDeviceSetClockOffsets` / `SetGpuLockedClocks`） |
| Windows 电源设置 | `powercfg.exe` 子进程 | `powrprof.dll` 直接调用 |

技术细节（逆向结果、寄存器地址、命令 ID、WMI 报文格式）见
[docs/PROTOCOL.md](docs/PROTOCOL.md)，风险评估见 [docs/SAFETY.md](docs/SAFETY.md)。

## 环境要求

* Windows 10/11 x64
* **PawnIO 2.x**（<https://pawnio.eu>，安装后设备路径为 `\\?\GLOBALROOT\Device\PawnIO`）
* 以**管理员身份**运行（PawnIO 设备与 `root\WMI` 厂商接口都要求管理员）
* NVIDIA 驱动自带 `nvml.dll`（用于 GPU 监控/调频，非必需）

## 构建

```powershell
cd jiaolong-rs
cargo build --release
# 产物: target\release\jiaolong.exe
```

Rust 1.82+ / MSVC 工具链即可，无其他系统依赖。仓库内嵌了 4 个官方签名 PawnIO
模块（`modules/*.bin`，来自 PawnIO.Modules 0.2.12，LGPL-2.1+，见
[modules/PROVENANCE.md](modules/PROVENANCE.md)）。

图形界面是一个预生成的静态页面（`crates/jlc-gui/ui/index.html` 内联了编译好的
Tailwind CSS），所以构建 exe **不需要 Node.js**。改界面时：

```powershell
python tools\build-ui.py      # 重新生成 index.html
cargo build --release -p jlc-gui
```

样式/图标的重新生成方式见 [tools/README.md](tools/README.md)。

## 使用

先自检（只读，验证 PawnIO / EC / SMU / WMI / NVML 全部通道）：

```powershell
# 普通权限：查看平台与驱动状态
.\jiaolong.exe info

# 管理员权限：完整只读自检（13 项）
.\jiaolong.exe diagnose
```

日常控制：

```powershell
# 性能模式: balance | performance | quiet
.\jiaolong.exe mode performance
.\jiaolong.exe mode get

# 风扇: BIOS 风扇表档位 22..58 (单位 100 RPM)
.\jiaolong.exe fan set 42          # 约 4200 RPM
.\jiaolong.exe fan get             # 读取 CPU/GPU 实际转速
.\jiaolong.exe fan auto            # 恢复 BIOS 自动控制

# SMU 调参（对应社区版的 UXTU 集成）
.\jiaolong.exe power smu-slow 80   # PPT slow limit
.\jiaolong.exe power smu-fast 95   # PPT fast limit
.\jiaolong.exe power smu-tctl 99   # Tctl 温度墙
.\jiaolong.exe power co -20        # 全核 Curve Optimizer 降压（负值=降压，正值=升压）

# Windows 电源/CPU
.\jiaolong.exe power mode performance
.\jiaolong.exe power freq-max 4000
.\jiaolong.exe power boost off
.\jiaolong.exe power cores 12

# GPU
.\jiaolong.exe gpu status
.\jiaolong.exe gpu oc --core 100 --mem 500     # NVML 偏移（MHz）
.\jiaolong.exe gpu lock 1200                   # 锁定核心频率
.\jiaolong.exe gpu unlock

# Keyboard backlight (brightness 0..=3, 0 = off)
.\jiaolong.exe rgb set --color 3366ff --brightness 2
.\jiaolong.exe rgb brightness 0                # 关灯
.\jiaolong.exe rgb get
.\jiaolong.exe rgb raw                         # 原始 WMI 字节（排障）
.\jiaolong.exe misc tp off
.\jiaolong.exe misc fn-lock on
.\jiaolong.exe misc ambient on
.\jiaolong.exe misc mux discrete --reboot
```

任何写操作都可以先加 `--dry-run` 演练（只打印，不碰硬件、不需要管理员）：

```powershell
.\jiaolong.exe --dry-run power co 20
```

`jiaolong elevate` 会以 UAC 重新拉起自身；配置文件位于
`%ProgramData%\jiaolong-rs\config.json`。

## 图形界面（Tauri）

```powershell
cd jiaolong-rs
cargo build --release -p jlc-gui
# 产物: target\release\jlc-gui.exe
```

`jlc-gui.exe` 是一个 Tauri（WebView2）窗口，覆盖全部功能：

* **监控**：CPU 温度/当前频率/封装功耗/SMU、风扇转速与档位、
  GPU 温度/频率/功耗/显存/占用率、CPU 实时功耗墙（STAPM / PPT fast / PPT slow）、
  内存用量与频率/时序/模组规格。
* **控制**：性能模式、BIOS 风扇档位滑条、
  SMU slow/fast/Tctl/Curve Optimizer（**支持负值**，含“读取当前限制”）、
  Windows 电源模式（**可读回**）/频率上限/核心限制/睿频、GPU 偏移/锁频/解频、
  键盘灯（亮度 0–3 + 颜色）、触摸板/Fn/氛围灯/显卡直连、重启。
* **日志面板**：每次硬件调用的返回/错误都带时间戳记录，便于测试。
* **权限**：可执行文件内嵌 `requireAdministrator` 清单，启动时自动请求管理员权限，
  无需手动右键“以管理员身份运行”。

### 刷新与输入保护

界面分两条通道刷新：监控数值每 1.5 s 轮询一次（只更新数字，**不碰输入框**），
表单值只在启动和操作后取一次；写入表单统一走带焦点保护的 `setValue()`，
所以打字期间数值不会被刷掉，改完再点“应用”是安全的。

### 已实测的关键结论

* **性能模式联动 CPU 功耗墙**：切安静/均衡/狂飙时，CPU 的 STAPM/PPT 限制由 BIOS
  改写（实测 45/85/101 W）。厂商 BIOS 的 SPL/SPPT 只是把同样的 STAPM/PPT 限制再写一遍
  （SPL → STAPM + PPT slow，SPPT → PPT fast），所以 GUI 里那套 WMI 功耗面板已移除，
  限值统一走 SMU 卡片；协议记录见 `docs/PROTOCOL.md` §7.4.1。
  GPU 侧也有一套 enforced 上限随之变化，但工具已不再读取它。
* **GPU 功耗墙功能已移除**：本机 `nvmlDeviceSetPowerManagementLimit` 返回
  `NVML_NOT_SUPPORTED`，能读的 `nvmlDeviceGetEnforcedPowerLimit` 又是 NVIDIA 动态电源
  管理的实时值（空载也在 98–124 W 漂移），既不能写、也不能当设定值显示。相关读取/写入/
  显示已整体删除（CLI `gpu power-get` / `gpu power`、GUI 功耗墙滑条与两行显示），GPU
  卡片仍保留实测功耗（W）。
* **SMU 写入即时可回读**：写 slow/fast 后读 PM table 立刻反映新值。
* **键盘灯**：Fn 关闭快捷键后读到 `Mode=2 (Fixed)`、`Color=FFFFFF`、`Brightness=0`，
  说明官方“关闭”本质是**亮度归零，模式与颜色保留**。`Mode=Off` 写入会被固件忽略；
  `AutoCyclic` 虽可读回但 LED 不动，界面只保留亮度 + 颜色两个旋钮。
* **本机没有电池**：`BatteryFlag = 0x80`（无系统电池）、`Win32_Battery` 为 0。
  早期把"无电池"误读成"电池供电"从而错误解释了 CPU 功耗墙变化；现在
  `PowerStatus.battery_present` 区分两者，界面显示"外接电源（无电池）"。
* **功耗墙偶发被压低的真实原因**：曾观察到接电状态下安静/均衡/狂飙 CPU 功耗墙
  全为 55/75/55 W，而 GPU 实测功耗不受影响；已排除电池与热节流，
  **重启后自行恢复**为 45/85/101 W。属偶发硬件/固件状态，非本工具写入所致。
* **powrprof 没有逐核心控制**：`PowerWriteACValueIndex` 一个方案一个 `DWORD`，没有核心
  索引参数；唯一的「逐 X」维度是异构 CPU 的效率类（本机 32 个逻辑处理器全属 class 0）。
  所以所谓「核心限制」其实是核心停车（`CPMINCORES` 下限 / `CPMAXCORES` 上限，都是百分比），
  停车的核心仍被系统枚举——「可见 32 个逻辑处理器」不能当生效判据，界面已改为明确说明，
  不再误报「固件未强制执行」。
  真正的逐核入口在 SMU 侧：`set-coper`（`0x06`）已登记，但只暴露了全核 `coall`（`0x07`）。
* **社区版「安静性能模式」的风扇部分是 placebo**：它切到狂飙，再把 EC 档位写进
  `0xC83C/0xC83D` 并把 `0x0B20` 的 bit1 置位，代码上确实绕开 BIOS 档位窗口。但本机实测
  写入/回读都"成功"而转速完全不动：安静模式 18/40/58 档都是 ≈2170 RPM，狂飙下都是
  ≈3100 RPM；同一温度下 BIOS 档位 58 也只有 3152 RPM——**档位只是上限，实际转速由温度
  曲线决定**（80 °C≈3150，99 °C≈5800）。所以本机不存在「狂飙 + 低转速」的软件通道，
  想要低速只能切安静。
* **温度曲线 / EC 直控功能已整体移除（2026-12-06）**：prime95 满载下复测，写 EC level
  42/46/50/54/58 后转速始终 5750–5780 RPM，与档位无关。既然这条通道不驱动风扇，
  曲线模式、`fan curve-*`、`fan ec-level`、静音性能模式与 `config.json` 里的
  `curve/fan_mode` 字段全部删除；`ec` 模块与 `LpcIO`/`LpcACPIEC` 两个 PawnIO 模块也一并移除，
  本项目不再访问 EC。
* **BIOS 风扇档位受固件窗口限制**：安静 22–35 / 均衡 35–50 / 狂飙 50–58
  （绕过官方控制台直写实测，不是 UI 约定）。窗口内按 `RPM ≈ 档位 × 100` 执行；
  高于上限压到上限；**低于下限会被整体丢弃并退回自动曲线**——狂飙下写 30 会满转，
  而不是 3000 RPM，且读回仍是 30。工具现在按当前模式钳位并给出提示，滑杆范围随模式变化。
  官方控制台“自定义”页显示的 50–58 只是 UI 分支，在安静/均衡下写这些值会被固件丢弃
  （该 WMI 自定义模式已从本工具移除）。GPU 释放功耗没有写入通道（NVML 返回 NOT_SUPPORTED）。

界面预览：![蛟龙游戏控制中心](docs/images/gui-v5-light.png)

详细说明见 [docs/GUI.md](docs/GUI.md)（启动、界面结构、实测结论、测试流程、已知限制）。

无需 npm/Node：UI 是单个静态 `crates/jlc-gui/ui/index.html`，随二进制内嵌。
## 已验证

在本机（蛟龙 MRID6 / Ryzen 9 7940HX / RTX 4070 Laptop / BIOS MRID6_23_V35，
PawnIO 2.2.0.0）上实际跑通，详见 [docs/VALIDATION.md](docs/VALIDATION.md)：

* `diagnose`：10/10 通过（PawnIO 2.2.0、AMDFamily17 MSR/SMN、RyzenSMU、SMU 双邮箱
  TestMessage、Tctl 温度、厂商 WMI、NVML）
* 风扇档位写入 22/42/58 → 实测转速 4312 / 4211 / 5037 RPM
* SMU：读取版本 `0x005462A5`、MP1/RSMU 测试命令均返回 OK、Tctl 限制写入成功
* GPU：NVML 偏移读取（检测到社区版残留的 +100 MHz）、`lock 1200` / `unlock` 成功

未在真机上执行写操作的项目（代码已实现）：触摸板锁、Fn 锁、氛围灯、MUX 直连。
（键盘灯亮度/颜色、Fn 关灯原始字节、内存频率与时序、CPU 当前频率、Curve Optimizer 正负偏移、
Windows 电源模式读写均已真机验证；核心停放只验证了读回与提权要求，以及「停车不会改变可见
处理器数」这一事实，是否真的压住频率/停车仍需提权 + 带载对照。）

## 与社区版的功能对照

见 [docs/PARITY.md](docs/PARITY.md)。尚未实现的部分主要是 UI 层（WPF 风格的
GUI/托盘/全局热键/OSD 服务接管）与开机自启，核心硬件功能已全部覆盖。

## 许可证

* 本项目代码：MIT OR Apache-2.0
* `modules/*.bin`：PawnIO.Modules 官方签名模块，LGPL-2.1-or-later，见
  [modules/LICENSE-PawnIO.Modules.txt](modules/LICENSE-PawnIO.Modules.txt)
* 参考了 LibreHardwareMonitor（MPL-2.0）的 PawnIO 调用方式与 AMD 传感器算法，
  以及 RyzenAdj（LGPL-2.1）的 SMU 邮箱/命令表；均已在代码注释中标注出处。
