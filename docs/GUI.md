# 蛟龙控制中心（图形界面）使用与测试

`jlc-gui` 是 Tauri 2 + WebView2 的单窗口界面，覆盖 `jlc-core` 暴露的全部控制与监控能力，
用于替代已停更的 WPF 控制中心做日常测试。

## 启动

```powershell
cargo build --release -p jlc-gui
.\target\release\jlc-gui.exe
```

双击即可：可执行文件内嵌了 `requireAdministrator` 清单，Windows 会在启动时自动弹出
UAC 提权提示，确认后即以管理员身份运行，不需要手动"以管理员身份运行"。

之所以强制提权，是因为 EC/SMU（PawnIO）、厂商 ACPI-WMI 与 NVML 功耗管理全部需要管理员
令牌；不提权时界面上的控制项本来就无法工作。

关键依赖：系统需安装 **WebView2 Runtime**（Win11 自带；Win10 一般随 Edge 安装）。

### 自定义 manifest 必须保留 Common-Controls v6 依赖

`crates/jlc-gui/app.manifest` 里除了 `requireAdministrator`，还有一段不能删的依赖声明：

```xml
<dependency>
  <dependentAssembly>
    <assemblyIdentity type="win32"
        name="Microsoft.Windows.Common-Controls"
        version="6.0.0.0" processorArchitecture="*"
        publicKeyToken="6595b64144ccf1df" language="*"/>
  </dependentAssembly>
</dependency>
```

原因：项目启用了 Tauri 的 `common-controls-v6` 特性，二进制因此导入
`TaskDialogIndirect` —— 这个入口点**只存在于 comctl32 v6**。当我们用
`WindowsAttributes::app_manifest()` 提供自己的 manifest 时，会**整份替换**掉
tauri-build 本该生成的那一份（其中包含上述依赖），于是 Windows 加载 comctl32 v5，
启动即报：

```
无法定位程序输入点 TaskDialogIndirect 于动态链接库 jlc-gui.exe 上
```

若将来要改动 manifest，务必保留这段 dependency。


## 界面结构

单页静态表格布局（12 栏栅格，`max-w 1132px`），**没有标题行、没有日志面板、没有
刷新/应用按钮**——改动即时生效。窗口大小由页面自己量出来再回传给后端
（`fit_window`），所以四周既没有滚动条也没有多余留白。

标题栏用 DWM 的 `DWMWA_USE_IMMERSIVE_DARK_MODE` 单独涂黑（白字 + 白色 logo），
**不影响页面配色**——页面仍跟随系统深浅色。刻意没用 `Window::set_theme`，因为它
会同时翻转 WebView 的 `prefers-color-scheme`，把整个界面一起变深。

| 区域 | 内容 | 数据来源 |
|------|------|----------|
| CPU 卡（左上，跨两行） | 温度大字、Usage/Power/Clock、RAM 用量与频率时序 | SMU/计数器 + CIM/SMBIOS |
| CPU 调参 | 长时功耗、短时功耗、温度墙、电压调节；频率上限（带开关）、核心停放、默频/睿频、Windows 电源模式 | SMU PM table + powrprof |
| GPU 卡（右上） | 温度大字、Usage/Power/Clock、VRAM 用量与频率 | NVML |
| GPU 调参 | 核心/显存偏移、锁定核心频率（单个上下限输入框 + 开关） | NVML |
| 性能模式 | 安静 / 均衡 / 狂飙（裸按钮组，显示固件设计功耗） | WMI `SystemPerMode` |
| 电池养护 | 电源（含接口类型）、电量、充电上限滑条 | EC 邮箱 + `GetSystemPowerStatus` |
| 风扇 | CPU/GPU 转速、BIOS 档位滑条（窗口随模式变化） | 厂商 WMI |
| 灯光与设备 | 键盘背光亮度与取色器、触摸板锁、显卡直连、氛围灯、Fn 锁 | WMI |

两处「开关 + 数值」的交互约定：开关只决定**是否下发**，数值框始终可编辑；
关闭开关即写入「不限制」（频率上限 0 / 解锁）。

## 轮询、输入保护与刷新时机

界面用两条独立通道刷新：

* `get_live()` — 每 **1 s** 轮询，只更新监控数字，**完全不触碰输入框**。
* `get_state()` — 只在启动和操作后取一次，负责表单与能力信息（较慢，要探测
  平台/驱动/PawnIO）。

表单写入统一走 `setValue()`，控件处于焦点（正在输入）时跳过赋值，所以可以在
轮询期间安心打字。

**窗口收入托盘后不再采集**：关闭按钮只隐藏窗口（进程与 EC/SMU 状态保留），
`ACTIVE` 标志置位，`get_live()` 直接返回 `paused: true` 且**不发起任何 SMU /
PawnIO / WMI / NVML / EC 调用**；页面侧同时用 `visibilityState` 跳过轮询。
从托盘唤回或再次启动 exe（单实例插件会把已有窗口提到前台）时恢复。

**切换性能模式后的收敛**：BIOS 改写功耗墙有数百毫秒到数秒的延迟，而
`get_state()` 本身较慢。因此对会影响硬件的命令（`set_mode`、`set_cpu_power`、
`smu_apply`、风扇类、`windows_power`）采用**分段刷新**：立即刷新一次 live
指标，再在 0.3/0.9/1.8/3.2 s 等多个时间点补刷，最后再取一次 state。
这解决了“改了性能模式，多个面板要等很久才更新”的问题。

## 没有「设置」，只有读数

界面里每个字段都是**当场读回来的**，程序本身不保存任何设置：没有 `config.json`，
没有注册表项，启动时也不重放上次的值。重启后打开窗口，看到的要么是固件 / OS 的
真值，要么是 `—`（表示"读不到"）。

| 字段 | 来源 | 读不到 / 未启用时 |
|------|------|----------|
| 长时 / 短时功耗 | SMU PM table（固件当前生效值） | `—` |
| 温度墙、电压调节（CO） | 只有写命令，SMU 不提供读回 | `—`；本次会话写过才显示 |
| 核心停放、睿频、电源模式 | `powrprof` / 注册表 | `—` |
| GPU / VRAM 超频 | 只有写命令（`nvmlDeviceGetClockOffsets` 在本机返回 `NVML_ERROR_UNSUPPORTED`） | `—`；本次会话写过才显示 |
| 风扇档位 / 转速、键盘背光、四个开关、性能模式 | 厂商 WMI 读回 | `—` |

### 带开关的两项：开关记状态，框里放内置默认值

**CPU 频率上限**和**锁定核心频率**各有一个开关。开关本身就是状态（开 = 正在生效），
所以框里不必再显示 `—`，而是放一个**编译进页面的默认值**，翻开开关时就直接生效：

| 控件 | 开关状态来源 | 开关关着时框里显示 | 开关开着时框里显示 |
|------|-------------|-------------------|-------------------|
| CPU 频率上限 | `PROCFREQMAX`（powrprof 真读，>0 即开） | `5000` MHz | 读回的实际值 |
| 锁定核心频率 | 本次会话是否写过（NVML 读不回） | `0` / `2000` MHz | 本次会话写入的范围 |

默认值只存在于页面里，不是"上次用的值"，也不写进任何文件；重启后翻开开关，
用的就是 5000 MHz 和 0–2000 MHz。

配套规则：

* 显示 `—` 的格子点 ± **不发任何命令**（不替用户猜一个起点），要改就直接输入数字；
* 输入框获得焦点时会把 `—` 全选，键入即替换；`—` 不会被当成负号解析；
* 开关关着时改框里的数字只是"预置"，要等开关打开（或已开着时失焦 / 回车）才下发。

会话内的"刚才写过什么"只存在进程内存里（`APPLIED`），退出即丢。因此这两个
只能写的项在重启后**不会**再显示上一次的值 —— 因为那已经不能代表硬件现状。

## 实测结论（重要）

以下都是在 `MECHREVO MRID6 / R9 7940HX / RTX 4070 Laptop` 上用本工具验证过的。

### 性能模式确实联动 CPU 功耗墙与 GPU 的 enforced 上限

| 性能模式 | CPU STAPM 限制 | CPU PPT fast | CPU PPT slow | GPU enforced 上限（记录） |
|----------|----------------|--------------|--------------|------------|
| 安静     | 45 W           | 55 W         | 45 W         | ≈80 W      |
| 均衡     | 85 W           | 120 W        | 90 W         | ≈100–120 W |
| 狂飙     | 101 W          | 120 W        | 105 W        | ≈130–140 W |

这是 **BIOS 的官方联动**，不是本工具写入的。

### 功耗墙为什么偶尔会"变低"（已定位：偶发的硬件/固件级状态）

**这台机器没有电池。** `GetSystemPowerStatus` 返回 `BatteryFlag = 0x80`
（Windows 约定的"无系统电池"）与 `BatteryLifePercent = 255`（未知），
`Win32_Battery` 设备数为 0。所以任何"电池供电导致降频"的解释都是错的。

早期确实观察到一次异常：接电状态下，安静/均衡/狂飙的 CPU 功耗墙全部被压在
`55 / 75 / 55 W`，而 GPU enforced 上限仍随模式正常变化（95 → 119 → 124 W）。
已排除的可能原因：

* **不是电池供电** —— 无电池，且 `ACLineStatus = 1`。
* **不是热节流** —— 空载降温后仍是 55/75/55。

**重启后自行恢复正常**，数值回到预期的：

| 性能模式 | STAPM | PPT fast | PPT slow | GPU enforced 上限（记录） |
|----------|-------|----------|----------|------------|
| 安静     | 45 W  | 55 W     | 45 W     | ≈80 W      |
| 均衡     | 85 W  | 120 W    | 90 W     | ≈95–120 W  |
| 狂飙     | 101 W | 120 W    | 105 W    | ≈120–140 W |

结论：这是**偶发的硬件/固件状态**（BIOS 或 EC 在某个时刻把 SMU 的
STAPM/PPT 限制钉在低档位），不是本工具的写入导致的，重启即可恢复。
遇到时先对照上表，若数值明显偏低且重启后恢复，即属此情形。

> 一个相关教训：`jlc-core` 曾把"无电池"误读成"电池供电"，因为只看了
> `ACLineStatus`。现在 `PowerStatus` 增加了 `battery_present` 字段，
> 无电池时明确输出"外接电源（无电池）"，并有 4 个单元测试锁住该行为。

### 键盘灯：只有亮度和颜色两个真实可用的旋钮

`Mode=Off` 会被固件静默忽略，所以界面上不再提供"开关"——**亮度 0 就是关灯**。

按下机身 Fn 关闭快捷键后读到的原始 WMI 字节，正好印证了这一点：

```text
Mode(16)       [2, 0, 0, 0]        # Fixed
Color(17)      [255, 255, 255, 0]  # 白色保留
Brightness(18) [0, 0, 0, 0]        # 亮度归零
```

也就是说厂商自己关灯时，也只是把亮度写成 0，模式和颜色都保留着。

颜色写入会强制把灯效切到 `Fixed`，先切模式、等 350 ms 再写色，顺序已在后端固化。
亮度实际只有 0–3 档。改亮度立即生效（250 ms 去抖），不需要点"应用"。

`AutoCyclic` 虽然能写入并读回，但本机 LED 不会动，因此不提供。

### 内存时序：固件只给了一半数据

容量和频率来自 CIM（`Win32_PhysicalMemory`），时序来自 SMBIOS Type 17
（`GetSystemFirmwareTable('RSMB')`）。

实测本机 DDR5-5200、结构长度 0x5C 时的字段：

```
0x20 = 0x1450 (5200 MT/s)   配置频率
0x22 = 0x044C (1100 ps)     tCK
0x24 = 0x044C               tRCD
0x26 = 0x044C               tRP
```

**tCK/tRCD/tRP 被写成了同一个"最小值"**，无法反算成真实周期，所以只显示由频率推导的
CAS（DDR5-5200 → CL42，标为推算值）。宁可少显示，也不给出错误时序。

### 一个值得记住的坑：Rust 方法不会出现在 JSON 里

`used_percent` 和 `timing_summary` 最初写成 `MemoryInfo` 的**方法**。serde 只序列化
字段，方法不会出现在 JSON 中，于是前端 `m.used_percent()` 直接抛
`TypeError: used_percent is not a function`。

更麻烦的是它发生在 `renderLive` 中途，导致**后面所有面板（风扇、GPU、功耗墙、性能模式）
全部跳过渲染**，看起来像"大量数据无法获取"，实际只有一个根因。

两条防线已经加上：

1. 这两个值改成**真正的字段**，在 `collect()` 里算好；
2. 新增单元测试 `derived_fields_are_serialized`，断言它们能在
   `serde_json::to_value` 之后被读到——同类 bug 再犯会直接被测试拦下。

另外前端给内存、GPU 两个渲染块各加了 `try/catch`，任何一块出错都不会再连带清空整页；
`refreshLive` 的异常同时也写入操作日志，不再是只闪一下状态栏。

### 核心停放与频率上限：powrprof 没有「逐核心」这个粒度

`PowerWriteACValueIndex` 的签名是
`(RootPowerKey, SchemeGuid, SubGroup, PowerSetting, NewValueIndex)`——整个电源方案一个
`DWORD`，**没有任何 processor / core 索引参数**。所以频率上限和核心停放永远一次性作用于
处理器组里的所有核心，无法「只给第 3 核降压/限频」。

powrprof 里唯一的「逐 X」维度是**效率类（efficiency class 0/1/2）**，为异构 CPU 而设：
`CPMINCORES1`、`PROCFREQMAX1`、`PROCTHROTTLEMAX1`、`PERFEPP1` 是第 1 类核心的独立设置。
Windows 按 ACPI CPPC 上报的 `EfficiencyClass` 分类。本机 7940HX 是同类 Zen 4，32 个逻辑
处理器全属 class 0，`*1`/`*2` 设置存在但永远不会命中任何核心。

由此纠正此前的一条错误结论：

* `CPMINCORES` 是**停放下限**（最少多少比例的物理核心必须保持非停车），单位 `%`；
  真正能「限制」的是 `CPMAXCORES`（`ea062031-0e34-4ff1-9b6d-eb1059334028`，单位同为 `%`）。
  社区版把这个 GUID 标成「线程调度策略」，标签是错的；但因为写法是上下限同时写同一个
  百分比，结果等价于「钉死停车比例」，行为上恰好成立。
* 停车不是断电：被停车的核心仍然存在，Windows 依旧枚举全部 32 个逻辑处理器。
  所以**「写 50% 后仍暴露 32 个逻辑处理器」不是失败证据**——停车在设计上就改变不了这个
  数字。旧版本拿这个数字判断「固件未强制执行」，属于测量对象错误，界面提示已改掉。
* 是否真的停车，用户态没有 documented API 可观测：只能确认写入成功并读回。

「逐个核心」真正可行的三条路都不在 powrprof 里：

| 手段 | 粒度 | 代价 |
|---|---|---|
| `bcdedit /numproc=N` | 开机时限制处理器数量（只管个数，不能选哪些核） | 需重启 |
| `SetProcessAffinityMask` | 调度到哪些核 | 只影响该进程，不改供电/频率 |
| MSR / CPPC 直写（Intel `PERF_CTL`/`HWP_REQUEST`、AMD 每核 P-State/CPPC） | 真正的逐核 | 处理器驱动会持续覆盖，需要抢写，稳定性风险高 |

本工具里已经具备的**逐核**能力在 SMU 侧：`set-coper`（RSMU 命令 `0x06`，Dragon Range
已在 `SmuPlatform` 登记）可以按核写 Curve Optimizer 偏移；每核电压不同，boost 频率就不同，
这才是「逐核心调节」的正确入口。目前只暴露了全核 `coall`（`0x07`）。

**逐核读**是可以的（写不行）：`CallNtPowerInformation(ProcessorInformation)` 返回每个
逻辑处理器的 `PROCESSOR_POWER_INFORMATION`，本机实测 32 条、`MaxMhz=2401`；但
`CurrentMhz` 在 CPPC 平台上是死值（只在 1984/2401 之间跳），真实每核频率要取性能计数器
`Win32_PerfFormattedData_Counters_ProcessorInformation` 的每实例 `% Processor Performance`
（× `MaxClockSpeed`），本机实测同一时刻各核 57%–186%，确实逐核不同。

另外 `CPMINCORES` / `CPMAXCORES` / `PROCFREQMAX` 都是**隐藏设置**：`powercfg /query`
不显示，但注册表里确实存在。本机当前值（读取不需要提权）：

```text
HKLM\SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes\<方案>\54533251-...
  0cc5b647-...-8583  CPMINCORES    AC=100 DC=100    # 未启用停车
  ea062031-...-4028  CPMAXCORES    AC=100 DC=100
  75b0ae3f-...-e100  PROCFREQMAX   AC=0   DC=0      # 不限频
  be337238-...-70c7  PERFBOOSTMODE AC=2   DC=2      # 睿频开
```

**写入需要管理员**：未提权时 `powercfg /setacvalueindex` 直接报「不允许所请求的注册表
访问权」，`PowerWriteACValueIndex` 同样失败（本机日志见过此错误）。GUI/CLI 靠 manifest
提权后才有写权限。`PROCFREQMAX` 是否真的压得住频率，本机还没做「提权写入 + 带载对照」，
因此生效性记为**未验证**，不写成结论。

### BIOS 风扇档位的每模式窗口：固件限制，不是控制台限制

官方控制台把 BIOS 风扇档位限制在：狂飙 50–58、游戏 35–50、办公 22–35、自定义 50–58。
这些数字在厂商 C# 里只是 UI 常量（`fastestMode_FanSpeed_MinValue` 等），写入口
`Set_FanSpeed()` 不做任何钳制。所以要判断"固件是否也这么限制"，必须绕过控制台直接写。

实测方式：直接调用厂商 WMI 方法 21（`MaxFanSpeed`）写越界值，读回后再采样转速
（一次性探针脚本，测完即弃，结论记录在本节）；每次写入都读回原值，确认固件没有改写它。
本机结果（RPM ≈ 档位 × 100）：

| 模式（窗口） | 写入 | 温度 | 实测 RPM | 结论 |
|---|---|---|---|---|
| 狂飙 50–58 | 51 | 99.5 °C | 5109 | 窗口内，照单执行 |
| 狂飙 | 49 | 99.2 °C | 5780 | 低于下限 → 被丢弃，退回自动曲线（≈58 档） |
| 狂飙 | 40 | 99.4 °C | 5780 | 同上 |
| 均衡 35–50 | 49 | 91.2 °C | 4878 | 窗口内 |
| 均衡 | 51 | 90.0 °C | 5002 | 高于上限 → 抬到上限 50 |
| 均衡 | 34 | 87.0 °C | 4261 | 低于下限 → 丢弃，自动曲线（≈42 档） |
| 均衡 | 36 | 86.5 °C | 3569 | 窗口内 |
| 安静 22–35 | 34 | 72.9 °C | 3438 | 窗口内 |
| 安静 | 36 / 40 / 58 | 71–77 °C | 3461–3552 | 高于上限，实际落在 35 档附近 |

结论：

* **窗口由固件执行**，官方控制台只是照抄；窗口内写入按 `RPM ≈ 档位 × 100` 执行，
  实测 70–100 °C 区间内基本不随温度变化（是固定目标，不是"上限"）。
* 高于上限会被压到上限；**低于下限则整条写入被丢弃，风扇退回固件的自动曲线**——
  这是唯一"写了反而更吵"的方向：狂飙下 `fan set 30` 会变成满转，而不是 3000 RPM。
  读回值仍然是 30，所以**读回成功不代表生效**。
* 因此工具改为按当前模式把档位钳进窗口并明确提示（`PerformanceMode::fan_window` /
  `fan::clamp_bios_level`）；界面滑杆范围随模式变化，当前档位越界时红字提示。

**WMI 自定义模式对风扇窗口没有影响**（该功能已移除，见下节）。官方控制台“自定义”页
显示的 50–58 只是 UI 分支：自定义页可见时复用狂飙那组常量，系统模式是安静/均衡时
从该页写 50–58 会被固件丢弃——那是厂商 UI 的 bug，不是固件有第四个窗口。

### BIOS 功耗/温度墙（WMI `CPUPower`）功能已移除

原实现通过 WMI 方法 23 的 cmd 0/2/3/4 控制“自定义模式 + SPL/SPPT/温度墙”。实测发现这些
命令**只是把同样的三个 SMU 限制再写一遍**：

| WMI 命令 | 实际落点 | SMU 卡片里的等价操作 |
|---|---|---|
| cmd 2 `SPL` | STAPM 限制 + PPT slow 限制 | `SMU slow`（同一对寄存器） |
| cmd 3 `SPPT` | PPT fast 限制 | `SMU fast` |
| cmd 4 温度墙 | SMU Tctl 限制 | `SMU Tctl` |

而这条通道比直接走 SMU 更差：必须先开自定义模式，固件一开就**强制切到狂飙**、关闭才恢复
原模式；自定义期间一切换性能模式，SPL/SPPT 又会被该模式预设重置；范围也更窄
（95–105 / 105–120 / 89–100，SMU 侧是 15–200 / 60–105）。等于一条更绕、限制更多的重复通道。

因此整条功能已移除（2026-12-06）：GUI 的“BIOS 功耗 / 温度墙”卡片、`set_cpu_power` 命令、
CLI 的 `power spl/sppt/temp-wall/custom-on/custom-off`、核心的 `Wmi::set_spl/set_sppt/
set_temp_wall/set_custom_mode` 与 `WmiSnapshot::custom_mode`。功耗/温度限制统一在
「SMU 调参」卡片设置（RyzenSMU 邮箱直接写 PM table 的三个限制）。协议细节保留在
`docs/PROTOCOL.md` §7.4 / §7.4.1，仅作记录。

### EC 风扇直控实测无效：社区版「安静性能模式」的风扇部分是 placebo

社区版 `QuietPerformancePage` 做两件事：`SystemPerMode = PerformanceMode`（狂飙，功耗/GPU
预算拉满），再用 `ECRW_Tool.Fan_Speed(level)` 写 `0xC83C/0xC83D` 档位并把 `0x0B20` 的 bit1
置位（"EC 接管风扇"），输入框 1800–5800 取前两位。代码上确实绕开了 BIOS 档位窗口，看起来
能在狂飙下强制低转速。**本机实测不成立**：

| 写入 | EC 回读 | 实测 RPM（安静模式，CPU 67–75 °C） |
|---|---|---|
| EC 关闭（基线） | mode=0x00, level=0 | 2175 |
| level 18 | mode=0x02, CPU/GPU=18 | 2171 |
| level 40 | mode=0x02, CPU/GPU=40 | 2169 |
| level 58 | mode=0x02, CPU/GPU=58 | 2173 |

写入与回读都"成功"，转速完全不动。狂飙下也一样：level 18/50/58 全是 ≈3050–3160 RPM；
**满载复测（2026-12-06，prime95，狂飙，CPU ≈100 °C）**：先关 BIOS 表并让 EC 接管，再依次写
level 42/46/50/54/58，每次稳定 6 s。RPM 始终 **5750–5780**（±30 抖动），温度 97–100 °C：

| EC 档位 | 期望 RPM | 实测 RPM | 温度 |
|---|---|---|---|
| 42 | 4200 | 5780 | 97.8 °C |
| 46 | 4600 | 5765 | 96.9 °C |
| 50 | 5000 | 5750 | 99.6 °C |
| 54 | 5400 | 5765 | 99.9 °C |
| 58 | 5800 | 5750 | 100 °C |

连落在狂飙窗口内（50–58）的 54/58 也毫无差别，说明不是"被模式窗口挡住"，而是这条 EC 通道
在本机根本不驱动风扇（用一次性 EC 加压脚本验证）。

而 BIOS 档位 58 在同一温度下也只有 3152 RPM——因为**档位只是上限**，实际转速由固件温度曲线
决定（80 °C ≈ 3150，99 °C ≈ 5800）。

由此修正两条早期结论：

* "EC 曲线直控"（写 level 55 → 5514 RPM）那次验证被温度曲线误导了：同一时刻 CPU 99 °C，
  就算什么都不写，BIOS 曲线本身也在 5500 RPM 附近。EC 通道不能当"强制低速"用。
* 本机不存在"狂飙 + 低转速"的软件通道：BIOS 表被模式窗口锁死（50–58），EC 通道写进去不生效。
  想要低转速只能切安静模式（22–35）。社区版自己的提示里也写着"该功能未经充分测试"。

2026-12-06 起**整条通道连同温度曲线一起移除**：`fan curve-show/step/run`、`fan ec-level`、
`quiet-perf` 子命令，GUI 的「温度曲线」卡片与「按曲线写一次 EC」按钮，核心的
`CurveEngine/FanCurve/enter_quiet_perf`，以及 `config.json` 的 `curve/fan_mode` 字段。
`ec` 模块与 `LpcIO`/`LpcACPIEC` 两个 PawnIO 模块一并移除，本项目不再访问 EC。


界面只暴露「关闭 / 白光恒亮」加亮度 0–3。用户按下机身 Fn 关闭快捷键后，本工具读取到：

```text
Mode(16)       bytes[4..8] = [2, 0, 0, 0]   # Fixed
Color(17)      bytes[4..8] = [255, 255, 255, 0] # White
Brightness(18) bytes[4..8] = [0, 0, 0, 0] # Off
```

所以厂商 Fn 关灯的本质已确认：**只把亮度写成 0，模式仍是 Fixed、颜色仍保留白色**。
“关闭”按钮因此只写 `RGBKeyboardBrightness=0`；“白光恒亮”再写回 Fixed + 白色 + 亮度。

`Mode=Off`(0) 仍会被固件静默忽略：写入返回成功，但读回保持 `Fixed`。
`AutoCyclic`(1) 可以写入并读回，但实测键盘没有动画；社区版的彩虹效果其实是
软件循环写色，不是硬件循环。按用户要求，自动变色按钮和 CLI 预设已**完全删除**。

另一个重要语义：写 `RGBKeyboardColor` 会强制切换到 Fixed，所以关闭/恢复状态时不要
无条件写颜色。亮度实际只有 **0–3** 档；越界写入被忽略、原值不变。

`Mode_CustomColors`(3) 在社区版中定义但从未使用，本工具不暴露。

### Curve Optimizer 是**有符号**偏移

以前只能输入正值（`u32` + HTML `min=0`），负值在三个环节都会被挡掉。现在全链路
改为 `i32`：

* 界面：CPU 卡片「电压调节」输入框填 `-20`
* GUI：输入框 `-50..50`
* 编码：`value = 0x100000 + offset`，负数即 `0x100000 - |offset|`，与 UX TU / RyzenAdj 一致

显示用 `{:+}`，因此 `-20` 和 `+15` 都能正确区分。

### GPU 功耗墙功能已移除

NVML 的三个功耗墙相关字段在本机都没有界面价值：

| 字段 | 本机表现 |
|------|----------|
| `nvmlDeviceGetPowerManagementLimit`（配置值） | 驱动报 `N/A` |
| `nvmlDeviceSetPowerManagementLimit`（写入） | 返回 `NVML_NOT_SUPPORTED`，`nvidia-smi -pl` 同样被拒 |
| `nvmlDeviceGetEnforcedPowerLimit`（实时执行值） | 98–124 W 持续漂移，空载也如此 |

唯一能读到的是 NVIDIA 动态电源管理（Dynamic Boost / Power Smoothing）的控制环输出，
既不能当设定值显示、也不能写。因此功耗墙相关的读取/写入/显示已**整体删除**：

* CLI：`gpu power-get`、`gpu power <W>` / `--reset` 两个子命令；
* GUI：`gpu_power` / `gpu_power_info` 命令、GPU 卡片的两行（功耗墙/实时上限）、
  「GPU 调参」卡片里的功耗墙输入与按钮、`gpw-*` 那段轮询；
* 核心：`GpuSnapshot` 的 5 个功率墙字段，以及 `set_power_limit_watts` /
  `reset_power_limit`。

GPU 卡片仍显示**实测功耗（W）**。性能模式对 enforced 上限的影响保留为硬件行为记录
（见上文「性能模式确实联动」的表），但工具不再展示这个数值。

### Windows 电源模式：API 可能不存在

`PowerGetActiveOverlayScheme` 在部分 Windows 版本上**未导出到 powrprof.dll**
（本机即如此，`GetProcAddress failed`）。因此读取做了两级回退：

1. 优先调 `PowerGetActiveOverlayScheme`；
2. 失败则读注册表
   `HKLM\SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes` 下的
   `ActiveOverlayAcPowerScheme` / `ActiveOverlayDcPowerScheme`。

设置后一律**回读实际值**再报告，避免“以为设了其实没生效”。

## 测试建议流程

1. 管理员启动，确认徽标为 `管理员` + `PawnIO 2.2.0`。
2. `性能模式` 依次点安静/均衡/狂飙，观察 **CPU 功耗墙** 应在 1–3 秒内落到上表
   （分段刷新）；GPU 卡片里的实测功耗会随负载变化。
3. `键盘背光`点“关闭”→ 亮度 0；点“白光恒亮”→ Fixed + 白色 + 亮度 3。
   按机身 Fn 关闭快捷键后，`jlc_core::wmi::Wmi::rgb_state()` 应读到 Mode=2、Color=FF FF FF、Brightness=0。
4. `SMU 调参` 的 Curve Optimizer 输入 `-20` → 写 CO，日志应显示 `-20`。
5. `Windows 电源` 观察“实际状态”里的电源模式；点三个按钮后应同步。
6. 在任何输入框改数字后**先别点应用**，等 5–10 秒确认没有被刷新掉。
7. 展开 `操作日志`，确认没有红色错误。

## 与 CLI 的关系

GUI 与 CLI 共享 `jlc-core`，安全范围、协议实现、错误语义完全一致：

* 同样的 clamp（风扇 18–58、CO ±50、GPU 偏移 −200..250 / −500..1000、锁频 0–3000）；
* 同样的命名互斥量（`Access_PCI` / `Access_ISABUS.HTP.Method`）；
* 手动风扇与自动风扇的互斥由固件的 `MaxFanSpeedSwitch` 决定，两者都只写这一处。

想先演练而不动硬件，用 CLI：`jiaolong --dry-run <命令>`。

## 已知限制

* 窗口为固定布局：不可缩放，尺寸随内容自适应（本机 200% 缩放下约 1145×605 逻辑像素）。
* 没有开机自启/全局热键（社区版有），见 `docs/PARITY.md`。启动项不做持久化，
  除托盘与窗口外不往系统里写任何东西。
* 托盘：右键菜单「打开主界面 / 性能模式（安静/均衡/狂飙）/ 退出」，
  左键唤回窗口；关闭按钮只收起窗口。
* GPU 功耗墙相关功能已移除（本机 vBIOS 不支持写入，且读到的 enforced 是动态值）。
* 固件 `AutoCyclic` 虽可读回，但本机 LED 不执行动画；当前版本不提供自动变色功能。
