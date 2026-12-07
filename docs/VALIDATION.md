# 真机验证记录

> 本文是历史验证记录：其中的 `jiaolong ...` 命令来自已移除的 `jlc-cli`。
> 那些能力现在只在 `jlc-core` 里、由 GUI 调用，命令本身不再可用。

环境：MECHREVO 蛟龙 MRID6 / Ryzen 9 7940HX / RTX 4070 Laptop / BIOS MRID6_23_V35 /
Windows 11 / PawnIO 2.2.0.0。所有命令以管理员身份执行（UAC 提权）。

## 1. 只读自检 `jiaolong diagnose`（移除 EC 模块前为 13/13；现为 10 项）

```
[ OK ] pawnio_device                 driver 2.2.0
[ OK ] AMDFamily17.read_msr(PWR_UNIT)  0x00000000000A1000
[ OK ] AMDFamily17.read_smn(Tctl)     0x8FBB0000 / 0x925B0000
[ OK ] RyzenSMU.module              DragonRange/FireRange / code_name=28 / smu_version=0x005462A5
[ OK ] smu_rsmu_test                RSMU TestMessage OK, arg0=0x48
[ OK ] smu_mp1_test                 MP1 TestMessage OK, arg0=0x48
[ OK ] cpu_temperature              94.1 C / 96.5 C
[ OK ] vendor_wmi                   mode=Some(Balance) fans=Some((4203, 4211)) fan_level=Some(42)
[ OK ] nvml                         RTX 4070 Laptop GPU 65C 2535MHz
```

要点：

* PawnIO 2.2 设备可以打开，所用官方模块全部加载成功（签名校验通过）；
* RSMU 与 MP1 两条 SMU 邮箱都能完成 TestMessage（`0x01`，arg0 回显 0x48），
  证明 `ioctl_send_smu_command` 与"用户态 MP1 握手"两条路径都可用；
* CPU 温度按 LHM 的 Zen4 公式解析：
  `temp = ((raw >> 21) * 125) / 1000`，当 `(raw & 0x80000) != 0` 或
  `(raw & 0x30000) == 0x30000` 时再减 49 °C（Zen4 的 TJ_SEL 修正）。空载读数
  73-99 °C 与 Windows/BIOS 传感器一致；

## 2. BIOS 风扇档位写入（WMI）

| 命令 | 档位 | 实测 CPU / GPU 转速 |
|------|------|---------------------|
| `fan set 22` | 22 | 4312 / 4312 RPM |
| `fan set 58` | 58 | 5037 / 5014 RPM |
| `fan set 42`（恢复） | 42 | 4211 / 4244 RPM |

写入立即生效（采样窗口 10 s，转速有惯性）。`fan get` 读回值与 WMI
`CPUGPUFanSpeed` 一致。

## 3. EC 风扇直控（已移除）

早期记录：`fan curve-step` 写 level 55 后回读 `0x37`、实测 5514 RPM。该结果**被温度曲线
误导**（当时 CPU 98 °C，固件曲线本身就在 5500 附近）。2026-12-06 prime95 满载复测：写
level 42/46/50/54/58，转速始终 5750–5780 RPM，与档位无关。结论是本机 EC 不把
`0xC83C/0xC83D/0x0B20` 当作手控输入，整条功能连同 `ec` 模块一起删除。

## 4. SMU 写入

* `jiaolong power smu-tctl 99` 返回成功（MP1 `0x3F`，arg0=99）；
* SMU 版本 `0x005462A5`（Dragon Range）；
* 未做 CO / PPT 实际下发（避免影响正在运行的游戏），协议编码由单元测试覆盖
  （`smu::tests::dragon_range_table_matches_ryzenadj`、`co_encoding_matches_ux_tu`）。

## 5. GPU（NVML）

```
jiaolong gpu offsets   -> 当前 GPU 偏移: core=100 MHz mem=0 MHz
jiaolong gpu lock 1200 -> 已锁定 GPU 频率 1200..1200 MHz
jiaolong gpu unlock    -> 已解除 GPU 频率锁
```

* `gpu offsets` 读到 `+100 MHz`，与社区版持久化的 `GPUFreqOC` 值一致，说明社区版
  确实通过 NVAPI/NVML 的 P0 偏移接口设置过核心频率，我们的读取路径正确；
* `lock/unlock` 与 `nvidia-smi -lgc/-rgc` 等价，调用返回成功。

## 6. 未验证项

* RGB/触摸板/Fn/氛围灯/MUX/温度墙：WMI 协议已按反编译结果实现，但会改变用户
  可见状态，未在自动化脚本中执行；可用 `jiaolong --dry-run` 演练，或手动执行。
* Curve Optimizer 实际下发：会改变 CPU 电压，未在本次验证中执行。
* `power freq-max / boost / cores / mode`：会修改 Windows 电源方案，未自动执行。

## 7. 复现方法

```powershell
# 只读
.\jiaolong.exe diagnose --json
# 写测试（会自动恢复）
.\jiaolong.exe fan set 58
.\jiaolong.exe fan get
.\jiaolong.exe fan auto
```

## 8. 证据文件

本目录的 `validation/` 保存了最近一次 release 构建（`cargo build --release`）在
管理员权限下运行的原始输出：

* `status-release.txt` - `jiaolong status` 完整输出（平台/CPU/SMU/风扇/GPU/驱动/警告）
* `diagnose-release.json` - `jiaolong diagnose --json`（13 项全部 ok）
* `fan-release.txt` - `jiaolong fan get`
