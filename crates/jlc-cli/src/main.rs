use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};

use jlc_core::config::Config;
use jlc_core::device::{Platform, PowerStatus};
use jlc_core::error::Error;
use jlc_core::gpu::Nvml;
use jlc_core::pawnio::{PawnIo, PawnIoProvider, AMD_FAMILY17};
use jlc_core::smu::Smu;
use jlc_core::wmi::{AcType, GpuMode, PerformanceMode, SwitchState, Wmi};

#[derive(Parser)]
#[command(
    name = "jiaolong",
    about = "蛟龙 (MECHREVO MRID6) 控制工具 - 用 PawnIO 替代 WinRing0 的社区版重实现",
    version,
    propagate_version = true
)]
struct Cli {
    /// 仅打印将要执行的操作，不写入任何硬件
    #[arg(long, global = true)]
    dry_run: bool,

    /// 配置文件路径（默认 %ProgramData%\jiaolong-rs\config.json）
    #[arg(long, global = true)]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// 显示平台、驱动、安全状态摘要
    Info,
    /// 显示完整实时状态（需要管理员）
    Status {
        /// 跳过 NVIDIA 查询
        #[arg(long)]
        no_gpu: bool,
        /// 输出 JSON
        #[arg(long)]
        json: bool,
    },
    /// 只读自检：PawnIO 模块、SMU、WMI、NVML
    Diagnose {
        /// 输出 JSON
        #[arg(long)]
        json: bool,
    },
    /// 以管理员身份重新启动
    Elevate,
    /// 风扇控制
    Fan {
        #[command(subcommand)]
        action: FanAction,
    },
    /// 性能模式
    Mode {
        #[command(subcommand)]
        action: ModeAction,
    },
    /// CPU 功耗 / 频率
    Power {
        #[command(subcommand)]
        action: PowerAction,
    },
    /// 显卡
    Gpu {
        #[command(subcommand)]
        action: GpuAction,
    },
    /// 键盘 RGB
    Rgb {
        #[command(subcommand)]
        action: RgbAction,
    },
    /// 其它开关
    Misc {
        #[command(subcommand)]
        action: MiscAction,
    },
    /// 电池养护（充电上限，走 EC 邮箱）
    Battery {
        #[command(subcommand)]
        action: BatteryAction,
    },
    /// 查看保存的配置
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },
}

#[derive(Subcommand)]
enum FanAction {
    /// 读取当前风扇转速
    Get,
    /// 通过 BIOS 风扇表设置档位（22..=58，单位 100 RPM）
    Set { level: u8 },
    /// 恢复 BIOS 自动风扇控制
    Auto,
}

#[derive(Subcommand)]
enum ModeAction {
    Balance,
    Performance,
    Quiet,
    Get,
}

#[derive(Subcommand)]
enum PowerAction {
    /// SMU 慢速 PPT 限制（W）
    SmuSlow { watts: u32 },
    /// SMU 快速 PPT 限制（W）
    SmuFast { watts: u32 },
    /// SMU Tctl 温度限制（°C）
    SmuTctl { celsius: u32 },
    /// 全核 Curve Optimizer 偏移（负值=降压，正值=升压，范围 -50..=50）
    Co {
        /// 负值用等号写法更稳妥：`power co --offset=-20`，也可直接 `power co -20`
        #[arg(allow_hyphen_values = true)]
        offset: i32,
    },
    /// 读取当前功耗/温度配置
    Get,
    /// 读取 SMU PM table 中的实时功耗墙
    SmuLimits,
    /// Windows 电源模式
    Mode {
        #[command(subcommand)]
        action: PowerModeAction,
    },
    /// CPU 最高频率（MHz，0 = 不限制）
    FreqMax { mhz: u32 },
    /// 关闭/恢复睿频
    Boost {
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },
    /// 核心停放：最多允许 N 个物理核心常驻（0 = 不限制，停车不是断电，可见处理器数不变）
    Cores { count: u32 },
}

#[derive(Subcommand)]
enum PowerModeAction {
    Efficiency,
    Balanced,
    Performance,
    /// 读取当前 Windows 电源模式
    Get,
}

#[derive(Subcommand)]
enum GpuAction {
    /// GPU 传感器快照
    Status,
    /// 通过 NVML 设置核心/显存偏移（MHz）
    Oc {
        #[arg(long, default_value_t = 0)]
        core: i32,
        #[arg(long, default_value_t = 0)]
        mem: i32,
    },
    /// 锁定图形时钟（nvidia-smi -lgc 等效）
    Lock {
        /// 最小频率（默认等于 max）
        #[arg(long)]
        min: Option<u32>,
        /// 最大频率
        max: u32,
    },
    /// 解除频率锁
    Unlock,
    /// 读取当前偏移
    Offsets,
}

#[derive(Subcommand)]
enum RgbAction {
    /// 设置亮度 0..=3（0 即关灯；固件只接受 0-3 档）
    Brightness { level: u8 },
    /// 设置颜色，例如 ff8800（会把灯效切到“固定”）
    Color { hex: String },
    /// 同时设置颜色与亮度，例如 `rgb set --color 3366ff --brightness 2`
    Set {
        #[arg(long)]
        color: Option<String>,
        #[arg(long)]
        brightness: Option<u8>,
    },
    /// 读取当前亮度与颜色
    Get,
    /// 读取三个 WMI 方法的原始字节（排障用，不做任何解释）
    Raw,
}

#[derive(Subcommand)]
enum MiscAction {
    /// 触摸板锁定
    Tp {
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },
    /// Fn 锁
    FnLock {
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },
    /// 氛围灯 / Logo 灯
    Ambient {
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },
    /// 显卡直连（需要重启生效）
    Mux {
        #[arg(value_parser = ["hybrid", "discrete"])]
        mode: String,
        /// 设置后立即重启
        #[arg(long)]
        reboot: bool,
    },
    /// 读取所有开关状态
    Get,
}

#[derive(Subcommand)]
enum BatteryAction {
    /// 读取电源与充电阈值状态（只读）
    Get,
    /// 设置充电上限（50..=100 %），恢复阈值 = 上限 − 5
    Set {
        #[arg(value_parser = clap::value_parser!(u8).range(50..=100))]
        percent: u8,
    },
    /// 清除阈值，恢复默认充电策略
    Clear,
}

#[derive(Subcommand)]
enum ConfigAction {
    /// 显示配置路径
    Path,
    /// 打印当前配置
    Show,
}

fn main() {
    setup_console_utf8();
    let cli = Cli::parse();
    if let Err(err) = run(cli) {
        eprintln!("错误: {err}");
        if err.is_elevation_problem() {
            eprintln!(
                "提示: 该操作需要管理员权限，请使用 `jiaolong elevate` 或右键以管理员身份运行。"
            );
        }
        std::process::exit(1);
    }
}

fn config_path(over: Option<&Path>) -> PathBuf {
    over.map(Path::to_path_buf)
        .unwrap_or_else(Config::default_path)
}

fn run(cli: Cli) -> jlc_core::Result<()> {
    let dry = cli.dry_run;
    let cfg_over: Option<PathBuf> = cli.config.clone();
    let cfg_over = cfg_over.as_deref();
    match cli.command {
        Command::Info => cmd_info(),
        Command::Status { no_gpu, json } => cmd_status(no_gpu, json),
        Command::Diagnose { json } => cmd_diagnose(json),
        Command::Elevate => jlc_core::elevate(),
        Command::Fan { action } => cmd_fan(action, dry, cfg_over),
        Command::Mode { action } => cmd_mode(action, dry),
        Command::Power { action } => cmd_power(action, dry, cfg_over),
        Command::Gpu { action } => cmd_gpu(action, dry),
        Command::Rgb { action } => cmd_rgb(action, dry),
        Command::Misc { action } => cmd_misc(action, dry),
        Command::Battery { action } => cmd_battery(action, dry),
        Command::Config { action } => cmd_config(action, cfg_over),
    }
}

fn cmd_info() -> jlc_core::Result<()> {
    let platform = Platform::detect().unwrap_or_default();
    let power = PowerStatus::read().unwrap_or_default();
    println!("jiaolong-rs {}", jlc_core::VERSION);
    println!("目标社区版: {}", jlc_core::TARGET_COMMUNITY_VERSION);
    println!("平台      : {}", platform.summary());
    println!("供电      : {}", power.summary());
    println!(
        "管理员    : {}",
        if jlc_core::is_elevated() {
            "是"
        } else {
            "否"
        }
    );
    println!(
        "PawnIO    : {}",
        if jlc_core::status::pawnio_installed() {
            "已安装"
        } else {
            "未安装（https://pawnio.eu）"
        }
    );
    if jlc_core::is_elevated() {
        match jlc_core::pawnio::probe() {
            Ok(v) => println!(
                "PawnIO 设备: 可访问 (driver {}.{}.{})",
                (v >> 16) & 0xFF,
                (v >> 8) & 0xFF,
                v & 0xFF
            ),
            Err(e) => println!("PawnIO 设备: 不可用 ({e})"),
        }
    }

    Ok(())
}

fn cmd_status(no_gpu: bool, json: bool) -> jlc_core::Result<()> {
    let status = jlc_core::status::Status::collect(!no_gpu)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&status).unwrap());
    } else {
        print!("{status}");
    }
    Ok(())
}

/// Read-only self test of every backend. Never writes to hardware.
fn cmd_diagnose(json: bool) -> jlc_core::Result<()> {
    let mut report = serde_json::json!({
        "version": jlc_core::VERSION,
        "elevated": jlc_core::is_elevated(),
        "pawnio_installed": jlc_core::status::pawnio_installed(),
        "platform": Platform::detect().unwrap_or_default(),
    });
    let mut lines: Vec<String> = Vec::new();
    let mut ok_count = 0usize;
    let mut fail_count = 0usize;

    macro_rules! check {
        ($name:literal, $body:expr) => {{
            match $body {
                Ok(v) => {
                    ok_count += 1;
                    lines.push(format!("[ OK ] {}: {}", $name, v));
                    report[$name] = serde_json::json!({"ok": true, "value": v});
                }
                Err(e) => {
                    fail_count += 1;
                    lines.push(format!("[FAIL] {}: {}", $name, e));
                    report[$name] = serde_json::json!({"ok": false, "error": e.to_string()});
                }
            }
        }};
    }

    // PawnIO device.
    check!(
        "pawnio_device",
        jlc_core::pawnio::probe().map(|v| format!(
            "driver {}.{}.{}",
            (v >> 16) & 0xFF,
            (v >> 8) & 0xFF,
            v & 0xFF
        ))
    );

    if jlc_core::is_elevated() {
        // AMD SMN / MSR module: PWR_UNIT MSR and Tctl SMN register.
        check!(
            "AMDFamily17.read_msr(PWR_UNIT)",
            (|| -> jlc_core::Result<String> {
                let dev = PawnIo::load(AMD_FAMILY17)?;
                let v = dev.execute1("ioctl_read_msr", &[0xC001_0299])?;
                Ok(format!("0x{v:016X}"))
            })()
        );
        check!(
            "AMDFamily17.read_smn(Tctl)",
            (|| -> jlc_core::Result<String> {
                let dev = PawnIo::load(AMD_FAMILY17)?;
                let v = dev.execute1("ioctl_read_smn", &[0x0005_9800])?;
                Ok(format!("0x{v:08X}"))
            })()
        );

        // RyzenSMU module.
        let smu_probe = (|| -> jlc_core::Result<String> {
            let mut provider = PawnIoProvider::new();
            let smu = Smu::new(&mut provider)?;
            let version = smu.version()?;
            let codename = provider.ryzen_smu()?.execute1("ioctl_get_code_name", &[])?;
            Ok(format!(
                "{} / code_name={} / smu_version=0x{:08X}",
                smu.platform.name, codename, version
            ))
        })();
        check!("RyzenSMU.module", smu_probe);

        // LpcACPIEC module (battery charge threshold). Load-only probe: no port
        // I/O is issued here, so this is safe on every machine.
        check!(
            "LpcACPIEC.module",
            (|| -> jlc_core::Result<String> {
                let mut provider = PawnIoProvider::new();
                provider.lpc_acpi_ec()?;
                Ok("loaded (ports 0x62/0x66)".to_string())
            })()
        );

        // SMU mailbox round-trip with the universal TestMessage (0x01).
        // This exercises the write path without changing any limit.
        check!(
            "smu_rsmu_test",
            (|| -> jlc_core::Result<String> {
                let mut provider = PawnIoProvider::new();
                let smu = Smu::new(&mut provider)?;
                let out = smu.send_rsmu(0x01, [0x47, 0, 0, 0, 0, 0])?;
                Ok(format!("RSMU TestMessage OK, arg0=0x{:X}", out[0]))
            })()
        );
        check!(
            "smu_mp1_test",
            (|| -> jlc_core::Result<String> {
                let mut provider = PawnIoProvider::new();
                let smu = Smu::new(&mut provider)?;
                let out = smu.send_mp1(0x01, [0x47, 0, 0, 0, 0, 0])?;
                Ok(format!("MP1 TestMessage OK, arg0=0x{:X}", out[0]))
            })()
        );

        // CPU temperature through SMN.
        let temp_probe = || -> jlc_core::Result<String> {
            let mut provider = PawnIoProvider::new();
            jlc_core::smu::cpu_temperature(&mut provider).map(|t| format!("{t:.1} C"))
        };
        check!("cpu_temperature", temp_probe());

        // Vendor WMI snapshot.
        check!(
            "vendor_wmi",
            (|| -> jlc_core::Result<String> {
                let wmi = Wmi::open()?;
                let snap = wmi.snapshot()?;
                Ok(format!(
                    "mode={:?} fans={:?} fan_level={:?}",
                    snap.performance_mode, snap.fan_rpms, snap.max_fan_level
                ))
            })()
        );
    } else {
        lines.push("[SKIP] PawnIO 模块 / SMU / WMI: 需要管理员权限".into());
    }

    // NVML works unelevated.
    check!(
        "nvml",
        (|| -> jlc_core::Result<String> {
            let nvml = Nvml::load()?;
            let snap = nvml.snapshot()?;
            Ok(format!(
                "{} {}C {}MHz",
                snap.name,
                snap.temperature_c.unwrap_or(0),
                snap.core_clock_mhz.unwrap_or(0)
            ))
        })()
    );

    report["ok_count"] = serde_json::json!(ok_count);
    report["fail_count"] = serde_json::json!(fail_count);

    if json {
        println!("{}", serde_json::to_string_pretty(&report).unwrap());
    } else {
        println!("jiaolong-rs {} 自检（只读）", jlc_core::VERSION);
        for line in &lines {
            println!("{line}");
        }
        println!("\n通过 {ok_count} 项，失败 {fail_count} 项");
        if fail_count > 0 {
            println!("提示: 失败项通常是因为未以管理员身份运行，或硬件/固件与预期不符。");
        }
    }
    Ok(())
}

fn require_elevated() -> jlc_core::Result<()> {
    if jlc_core::is_elevated() {
        Ok(())
    } else {
        Err(Error::AccessDenied(5))
    }
}

fn switch(state: &str) -> SwitchState {
    if state == "on" {
        SwitchState::On
    } else {
        SwitchState::Off
    }
}

fn cmd_fan(action: FanAction, dry: bool, _cfg_over: Option<&Path>) -> jlc_core::Result<()> {
    match action {
        FanAction::Get => {
            if dry {
                println!("[dry-run] 只读命令：将读取 CPU/GPU 风扇转速");
                return Ok(());
            }
            require_elevated()?;
            let wmi = Wmi::open()?;
            let (cpu, gpu) = wmi.fan_rpms()?;
            println!("CPU 风扇: {cpu} RPM\nGPU 风扇: {gpu} RPM");
            Ok(())
        }
        FanAction::Set { level } => {
            let requested = jlc_core::safety::check_wmi_fan_level(level)?;
            if dry {
                println!(
                    "[dry-run] 将设置 BIOS 风扇档位 {requested} (约 {} RPM)",
                    requested as u32 * 100
                );
                return Ok(());
            }
            require_elevated()?;
            let wmi = Wmi::open()?;
            // The firmware only honours levels inside the active mode's window;
            // anything outside is dropped (below the floor it silently reverts
            // to the automatic curve), so clamp and say so instead of writing a
            // value the firmware will ignore.
            let mode = wmi.performance_mode()?;
            let (level, adjusted) = jlc_core::fan::clamp_bios_level(mode, requested);
            if adjusted {
                let (lo, hi) = mode.fan_window();
                println!(
                    "注意: {} 模式固件只接受 {lo}..={hi}，已把 {requested} 调整为 {level}；\
                     窗口外档位会被固件丢弃（低于下限会退回自动曲线，反而更响）",
                    mode_label(mode)
                );
            }
            wmi.set_max_fan_switch(SwitchState::On)?;
            wmi.set_max_fan_level(level)?;
            println!(
                "已设置 BIOS 风扇档位为 {level} (约 {} RPM)",
                level as u32 * 100
            );
            Ok(())
        }
        FanAction::Auto => {
            if dry {
                println!("[dry-run] 将关闭手动风扇并恢复 BIOS 自动控制");
                return Ok(());
            }
            require_elevated()?;
            let wmi = Wmi::open()?;
            wmi.set_max_fan_switch(SwitchState::Off)?;
            println!("已恢复 BIOS 自动风扇控制");
            Ok(())
        }
    }
}

fn cmd_mode(action: ModeAction, dry: bool) -> jlc_core::Result<()> {
    match action {
        ModeAction::Get => {
            if dry {
                println!("[dry-run] 只读命令：将读取当前性能模式");
                return Ok(());
            }
            require_elevated()?;
            let wmi = Wmi::open()?;
            println!("当前性能模式: {:?}", wmi.performance_mode()?);
            Ok(())
        }
        ModeAction::Balance => set_mode(PerformanceMode::Balance, dry),
        ModeAction::Performance => set_mode(PerformanceMode::Performance, dry),
        ModeAction::Quiet => set_mode(PerformanceMode::Quiet, dry),
    }
}

/// Chinese label for a performance mode (the vendor's marketing names).
fn mode_label(mode: PerformanceMode) -> &'static str {
    match mode {
        PerformanceMode::Quiet => "安静",
        PerformanceMode::Balance => "均衡",
        PerformanceMode::Performance => "狂飙",
        PerformanceMode::Unknown => "未知",
    }
}

fn set_mode(mode: PerformanceMode, dry: bool) -> jlc_core::Result<()> {
    if dry {
        println!("[dry-run] 将切换性能模式到 {mode:?}");
        return Ok(());
    }
    require_elevated()?;
    let wmi = Wmi::open()?;
    if matches!(mode, PerformanceMode::Performance) && wmi.ac_type()? == AcType::TypeC {
        return Err(Error::Unsupported(
            "Type-C 供电时不支持狂飙模式（与官方控制中心一致）".into(),
        ));
    }
    wmi.set_performance_mode(mode)?;
    println!("已切换性能模式到 {mode:?}");
    Ok(())
}

fn cmd_power(action: PowerAction, dry: bool, cfg_over: Option<&Path>) -> jlc_core::Result<()> {
    let path = config_path(cfg_over);
    let mut cfg = Config::load_or_default(&path)?;
    match action {
        PowerAction::SmuSlow { watts } => {
            let watts = jlc_core::safety::check_smu_ppt(watts)?;
            if dry {
                println!("[dry-run] 将发送 SMU slow-limit={watts}W");
                return Ok(());
            }
            require_elevated()?;
            let mut provider = PawnIoProvider::new();
            let smu = Smu::new(&mut provider)?;
            jlc_core::smu::set_slow_limit(&smu, watts)?;
            cfg.smu_slow_limit_w = watts;
            cfg.save(&path)?;
            println!("已设置 SMU slow-limit = {watts} W");
            Ok(())
        }
        PowerAction::SmuFast { watts } => {
            let watts = jlc_core::safety::check_smu_ppt(watts)?;
            if dry {
                println!("[dry-run] 将发送 SMU fast-limit={watts}W");
                return Ok(());
            }
            require_elevated()?;
            let mut provider = PawnIoProvider::new();
            let smu = Smu::new(&mut provider)?;
            jlc_core::smu::set_fast_limit(&smu, watts)?;
            cfg.smu_fast_limit_w = watts;
            cfg.save(&path)?;
            println!("已设置 SMU fast-limit = {watts} W");
            Ok(())
        }
        PowerAction::SmuTctl { celsius } => {
            let celsius = jlc_core::safety::check_smu_tctl(celsius)?;
            if dry {
                println!("[dry-run] 将发送 SMU tctl-temp={celsius}");
                return Ok(());
            }
            require_elevated()?;
            let mut provider = PawnIoProvider::new();
            let smu = Smu::new(&mut provider)?;
            jlc_core::smu::set_tctl_temp(&smu, celsius)?;
            println!("已设置 SMU Tctl 温度限制 = {celsius} °C");
            Ok(())
        }
        PowerAction::Co { offset } => {
            let offset = jlc_core::safety::check_co(offset)?;
            if dry {
                println!("[dry-run] 将设置 Curve Optimizer = {offset:+}");
                return Ok(());
            }
            require_elevated()?;
            let mut provider = PawnIoProvider::new();
            let smu = Smu::new(&mut provider)?;
            jlc_core::smu::set_curve_optimizer(&smu, offset)?;
            cfg.smu_co_magnitude = offset;
            cfg.save(&path)?;
            println!("已设置全核 Curve Optimizer = {offset:+}（0 表示恢复默认）");
            Ok(())
        }
        PowerAction::Mode { action } => {
            use jlc_core::power::{self, PowerMode};
            if matches!(action, PowerModeAction::Get) {
                if dry {
                    println!("[dry-run] 只读命令：将读取当前 Windows 电源模式");
                    return Ok(());
                }
                let current = power::active_power_mode()?;
                let label = match current {
                    PowerMode::BestEfficiency => "最佳能效",
                    PowerMode::Balanced => "平衡",
                    PowerMode::BestPerformance => "最佳性能",
                };
                println!("当前 Windows 电源模式: {label}");
                return Ok(());
            }
            let mode = match action {
                PowerModeAction::Efficiency => PowerMode::BestEfficiency,
                PowerModeAction::Balanced => PowerMode::Balanced,
                PowerModeAction::Performance => PowerMode::BestPerformance,
                PowerModeAction::Get => unreachable!(),
            };
            if dry {
                println!("[dry-run] 将设置 Windows 电源模式 {mode:?}");
                return Ok(());
            }
            require_elevated()?;
            power::set_power_mode(mode)?;
            // Report what Windows actually applied, not just what we asked for.
            let actual = power::active_power_mode().unwrap_or(mode);
            let label = match actual {
                PowerMode::BestEfficiency => "最佳能效",
                PowerMode::Balanced => "平衡",
                PowerMode::BestPerformance => "最佳性能",
            };
            println!("已设置 Windows 电源模式: {label}");
            Ok(())
        }
        PowerAction::FreqMax { mhz } => {
            if mhz != 0 {
                jlc_core::safety::check_cpu_freq(mhz)?;
            }
            if dry {
                println!("[dry-run] 将设置 CPU 频率上限为 {mhz} MHz (0 = 取消)");
                return Ok(());
            }
            require_elevated()?;
            jlc_core::power::set_max_cpu_freq(mhz)?;
            cfg.cpu_freq_max_mhz = mhz;
            cfg.save(&path)?;
            if mhz == 0 {
                println!("已取消 CPU 频率上限");
            } else {
                println!("已设置 CPU 频率上限 = {mhz} MHz");
            }
            Ok(())
        }
        PowerAction::Boost { state } => {
            let enabled = state == "on";
            if dry {
                println!("[dry-run] 将{}睿频", if enabled { "开启" } else { "关闭" });
                return Ok(());
            }
            require_elevated()?;
            jlc_core::power::set_boost_mode(enabled)?;
            cfg.boost_enabled = enabled;
            cfg.save(&path)?;
            println!("已{}睿频", if enabled { "开启" } else { "关闭" });
            Ok(())
        }
        PowerAction::Cores { count } => {
            let physical = jlc_core::device::physical_cores();
            if count > 0 && count > physical {
                return Err(Error::Unsupported(format!(
                    "请求的核心数 {count} 超过物理核心数 {physical}"
                )));
            }
            if dry {
                println!(
                    "[dry-run] 将把核心停放上限设为 {count}/{physical} 个物理核心 (0 = 不限制)"
                );
                return Ok(());
            }
            require_elevated()?;
            if count == 0 {
                jlc_core::power::restore_active_cores()?;
                cfg.active_cores = 0;
                cfg.save(&path)?;
                println!("已恢复核心停放默认值(不再限制)");
            } else {
                jlc_core::power::set_active_cores(count, physical)?;
                cfg.active_cores = count;
                cfg.save(&path)?;
                println!(
                    "已把核心停放上限设为 {count}/{physical} 个物理核心（其余核心只是空闲，\
                     仍存在于系统中，可见处理器数不会变化）"
                );
            }
            Ok(())
        }
        PowerAction::SmuLimits => {
            require_elevated()?;
            let mut provider = PawnIoProvider::new();
            let smu = Smu::new(&mut provider)?;
            let limits = jlc_core::smu::read_power_limits(&smu)?;
            println!(
                "STAPM: {:.1} W (限制 {:.1} W)\nPPT fast: {:.1} W (限制 {:.1} W)\nPPT slow: {:.1} W (限制 {:.1} W)",
                limits.stapm_value_w,
                limits.stapm_limit_w,
                limits.fast_value_w,
                limits.fast_limit_w,
                limits.slow_value_w,
                limits.slow_limit_w
            );
            Ok(())
        }
        PowerAction::Get => {
            let mut provider = PawnIoProvider::new();
            if jlc_core::is_elevated() {
                if let Ok(smu) = Smu::new(&mut provider) {
                    println!(
                        "SMU 平台  : {} (version 0x{:08X})",
                        smu.platform.name,
                        smu.version().unwrap_or(0)
                    );
                }
                if let Ok(t) = jlc_core::smu::cpu_temperature(&mut provider) {
                    println!("CPU 温度  : {t:.1} °C");
                }
            }

            println!(
                "已保存配置: CO={:+} SMU slow={} W fast={} W",
                cfg.smu_co_magnitude, cfg.smu_slow_limit_w, cfg.smu_fast_limit_w
            );
            Ok(())
        }
    }
}

fn cmd_gpu(action: GpuAction, dry: bool) -> jlc_core::Result<()> {
    let nvml = Nvml::load()?;
    match action {
        GpuAction::Status => {
            let snap = nvml.snapshot()?;
            println!(
                "{} / {}°C / 核心 {} MHz / 显存 {} MHz / {}/{} MiB / {:.1} W / 风扇 {}%",
                snap.name,
                snap.temperature_c.unwrap_or(0),
                snap.core_clock_mhz.unwrap_or(0),
                snap.memory_clock_mhz.unwrap_or(0),
                snap.memory_used_mib.unwrap_or(0),
                snap.memory_total_mib.unwrap_or(0),
                snap.power_watts.unwrap_or(0.0),
                snap.fan_percent.unwrap_or(0)
            );
            Ok(())
        }
        GpuAction::Oc { core, mem } => {
            let core = jlc_core::safety::check_gpu_core_offset(core)?;
            let mem = jlc_core::safety::check_gpu_mem_offset(mem)?;
            if dry {
                println!("[dry-run] 将设置 GPU 偏移 core={core} MHz mem={mem} MHz");
                return Ok(());
            }
            nvml.set_clock_offsets(core, mem)?;
            println!("已设置 GPU 偏移 core={core} MHz mem={mem} MHz");
            Ok(())
        }
        GpuAction::Lock { min, max } => {
            let max = jlc_core::safety::check_gpu_lock(max)?;
            let min = jlc_core::safety::check_gpu_lock(min.unwrap_or(max))?;
            if min > max {
                return Err(Error::Unsupported("最小频率不能大于最大频率".into()));
            }
            if dry {
                println!("[dry-run] 将锁定 GPU 频率 {min}..{max} MHz");
                return Ok(());
            }
            nvml.lock_graphics_clock(min, max)?;
            println!("已锁定 GPU 频率 {min}..{max} MHz");
            Ok(())
        }
        GpuAction::Unlock => {
            if dry {
                println!("[dry-run] 将解除 GPU 频率锁");
                return Ok(());
            }
            nvml.reset_graphics_clock()?;
            nvml.reset_memory_clock()?;
            println!("已解除 GPU 频率锁");
            Ok(())
        }
        GpuAction::Offsets => {
            let (core, mem) = nvml.clock_offsets()?;
            println!("当前 GPU 偏移: core={core} MHz mem={mem} MHz");
            Ok(())
        }
    }
}

fn cmd_rgb(action: RgbAction, dry: bool) -> jlc_core::Result<()> {
    /// Parses `RGB` / `RRGGBB` (with or without a leading `#`).
    fn parse_hex(hex: &str) -> jlc_core::Result<(u8, u8, u8)> {
        let hex = hex.trim_start_matches('#');
        if hex.len() != 6 {
            return Err(Error::Unsupported("颜色格式应为 RRGGBB".into()));
        }
        let r = u8::from_str_radix(&hex[0..2], 16)
            .map_err(|_| Error::Unsupported("无效颜色".into()))?;
        let g = u8::from_str_radix(&hex[2..4], 16)
            .map_err(|_| Error::Unsupported("无效颜色".into()))?;
        let b = u8::from_str_radix(&hex[4..6], 16)
            .map_err(|_| Error::Unsupported("无效颜色".into()))?;
        Ok((r, g, b))
    }

    match action {
        RgbAction::Brightness { level } => {
            if dry {
                println!("[dry-run] 将设置键盘亮度 {level}");
                return Ok(());
            }
            require_elevated()?;
            let wmi = Wmi::open()?;
            wmi.set_rgb_brightness(level)?;
            let actual = wmi.rgb_brightness().unwrap_or(level);
            println!("已设置键盘亮度 {actual}");
            Ok(())
        }
        RgbAction::Color { hex } => {
            let (r, g, b) = parse_hex(&hex)?;
            if dry {
                println!("[dry-run] 将设置键盘颜色 #{hex}");
                return Ok(());
            }
            require_elevated()?;
            let wmi = Wmi::open()?;
            let brightness = wmi.rgb_brightness()?;
            wmi.rgb_set_state(brightness, Some((r, g, b)))?;
            println!("已设置键盘颜色 #{hex}");
            Ok(())
        }
        RgbAction::Set { color, brightness } => {
            let parsed = match color.as_deref() {
                Some(hex) => Some(parse_hex(hex)?),
                None => None,
            };
            if dry {
                println!(
                    "[dry-run] 将设置键盘 color={:?} brightness={:?}",
                    color, brightness
                );
                return Ok(());
            }
            require_elevated()?;
            let wmi = Wmi::open()?;
            let level = match brightness {
                Some(v) => v,
                None => wmi.rgb_brightness()?,
            };
            wmi.rgb_set_state(level, parsed)?;
            let (actual_level, (ar, ag, ab)) = wmi.rgb_state()?;
            println!("已设置键盘 亮度 {actual_level} 颜色 {ar:02X}{ag:02X}{ab:02X}");
            Ok(())
        }
        RgbAction::Get => {
            if dry {
                println!("[dry-run] 只读命令：将读取键盘亮度与颜色");
                return Ok(());
            }
            require_elevated()?;
            let wmi = Wmi::open()?;
            let (level, (r, g, b)) = wmi.rgb_state()?;
            println!("亮度 {level} 颜色 {r:02X}{g:02X}{b:02X}");
            Ok(())
        }
        RgbAction::Raw => {
            if dry {
                println!("[dry-run] 只读命令：将读取 RGB 原始字节");
                return Ok(());
            }
            require_elevated()?;
            let wmi = Wmi::open()?;
            let mode = wmi.rgb_raw(16)?;
            let color = wmi.rgb_raw(17)?;
            let bright = wmi.rgb_raw(18)?;
            println!("Mode(16)       bytes[4..8] = {mode:?}");
            println!("Color(17)      bytes[4..8] = {color:?}");
            println!("Brightness(18) bytes[4..8] = {bright:?}");
            Ok(())
        }
    }
}

fn cmd_battery(action: BatteryAction, dry: bool) -> jlc_core::Result<()> {
    match action {
        BatteryAction::Get => {
            let st = jlc_core::battery::status();
            println!("{}", serde_json::to_string_pretty(&st).unwrap());
            Ok(())
        }
        BatteryAction::Set { percent } => {
            if dry {
                println!(
                    "[dry-run] 将设置充电上限 {percent}%（恢复阈值 {}%）",
                    percent.saturating_sub(5).max(50).min(percent - 1)
                );
                return Ok(());
            }
            require_elevated()?;
            println!("{}", jlc_core::battery::set_charge_limit(percent)?);
            Ok(())
        }
        BatteryAction::Clear => {
            if dry {
                println!("[dry-run] 将清除充电阈值");
                return Ok(());
            }
            require_elevated()?;
            println!("{}", jlc_core::battery::clear_charge_limit()?);
            Ok(())
        }
    }
}

fn cmd_misc(action: MiscAction, dry: bool) -> jlc_core::Result<()> {
    match action {
        MiscAction::Tp { state } => {
            if dry {
                println!("[dry-run] 将设置触摸板锁 {state}");
                return Ok(());
            }
            require_elevated()?;
            Wmi::open()?.set_touchpad_lock(switch(&state))?;
            println!("已设置触摸板锁 {state}");
            Ok(())
        }
        MiscAction::FnLock { state } => {
            if dry {
                println!("[dry-run] 将设置 Fn 锁 {state}");
                return Ok(());
            }
            require_elevated()?;
            Wmi::open()?.set_fn_lock(switch(&state))?;
            println!("已设置 Fn 锁 {state}");
            Ok(())
        }
        MiscAction::Ambient { state } => {
            if dry {
                println!("[dry-run] 将设置氛围灯 {state}");
                return Ok(());
            }
            require_elevated()?;
            Wmi::open()?.set_ambient_light(switch(&state))?;
            println!("已设置氛围灯 {state}");
            Ok(())
        }
        MiscAction::Mux { mode, reboot } => {
            let mode = if mode == "discrete" {
                GpuMode::Discrete
            } else {
                GpuMode::Hybrid
            };
            if dry {
                println!("[dry-run] 将设置显卡直连 {mode:?}");
                return Ok(());
            }
            require_elevated()?;
            Wmi::open()?.set_gpu_mode(mode)?;
            println!("已设置显卡模式 {mode:?}（需要重启生效）");
            if reboot {
                println!("正在重启...");
                let _ = std::process::Command::new("shutdown.exe")
                    .args(["-r", "-t", "2"])
                    .spawn();
            }
            Ok(())
        }
        MiscAction::Get => {
            if dry {
                println!("[dry-run] 只读命令：将读取所有开关状态");
                return Ok(());
            }
            require_elevated()?;
            let wmi = Wmi::open()?;
            println!("性能模式 : {:?}", wmi.performance_mode()?);
            println!("显卡模式 : {:?}", wmi.gpu_mode()?);
            println!("触摸板锁 : {:?}", wmi.touchpad_lock()?);
            println!("Fn 锁    : {:?}", wmi.fn_lock()?);
            println!("氛围灯   : {:?}", wmi.ambient_light()?);
            println!("AC 类型  : {:?}", wmi.ac_type()?);
            println!("BIOS 风扇: level {}", wmi.max_fan_level()?);
            Ok(())
        }
    }
}

fn cmd_config(action: ConfigAction, cfg_over: Option<&Path>) -> jlc_core::Result<()> {
    let path = config_path(cfg_over);
    match action {
        ConfigAction::Path => {
            println!("{}", path.display());
            Ok(())
        }
        ConfigAction::Show => {
            let cfg = Config::load_or_default(&path)?;
            println!("{}", serde_json::to_string_pretty(&cfg).unwrap());
            Ok(())
        }
    }
}

#[cfg(windows)]
fn setup_console_utf8() {
    use windows::Win32::System::Console::{SetConsoleCP, SetConsoleOutputCP};
    unsafe {
        let _ = SetConsoleOutputCP(65001);
        let _ = SetConsoleCP(65001);
    }
}

#[cfg(not(windows))]
fn setup_console_utf8() {}
