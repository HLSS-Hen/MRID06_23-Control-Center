//! jiaolong-gui — a small Tauri (WebView2) front-end for [`jlc_core`].
//!
//! Design goals:
//!
//! * **No frontend toolchain**: the UI is a single static `index.html`
//!   (vanilla JS + CSS) shipped via `frontendDist`. No npm/node dependency.
//! * **Thin wrapper**: every command maps one-to-one to a `jlc-core` API, so the
//!   GUI can never bypass the safety clamps or the PawnIO backend.
//! * **Two polling surfaces**: [`LiveSnapshot`] (fast, read-only metrics) and
//!   [`StateSnapshot`] (settings/forms). The frontend only re-renders form
//!   fields on load/after an action, so a 1-2 s poll never wipes user input.
//!   both drive the same fans; enabling one always disables the other, in the
//!   backend (not only in the UI).

#![windows_subsystem = "windows"]

use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use jlc_core::config::Config;
use jlc_core::gpu::Nvml;
use jlc_core::pawnio::PawnIoProvider;
use jlc_core::smu::Smu;
use jlc_core::wmi::{AcType, GpuMode, PerformanceMode, SwitchState, Wmi};

/// Human label for a Windows power slider position.
fn power_mode_label(mode: jlc_core::power::PowerMode) -> &'static str {
    use jlc_core::power::PowerMode;
    match mode {
        PowerMode::BestEfficiency => "最佳能效",
        PowerMode::Balanced => "平衡",
        PowerMode::BestPerformance => "最佳性能",
    }
}

// ---------------------------------------------------------------------------
// Shared state
// ---------------------------------------------------------------------------

struct AppState {
    log: Mutex<Vec<LogLine>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct LogLine {
    time: String,
    level: String,
    message: String,
}

static STATE: Mutex<Option<AppState>> = Mutex::new(None);

/// False while the window is parked in the tray. Every hardware read is
/// skipped then, so an idle tray icon costs nothing beyond the 1 s IPC ping.
static ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

fn set_active(active: bool) {
    ACTIVE.store(active, std::sync::atomic::Ordering::Relaxed);
}

fn is_active() -> bool {
    ACTIVE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Loaded PawnIO modules are expensive to (re)verify: keep one provider alive for
/// the whole GUI session. `Arc<PawnIo>` handles are Send+Sync, so a global mutex
/// is enough (the hardware mutexes serialize access anyway).
static PROVIDER: Mutex<Option<PawnIoProvider>> = Mutex::new(None);
/// SMU version never changes at runtime: query it once.
static SMU_VERSION: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();

fn with_provider<T>(f: impl FnOnce(&mut PawnIoProvider) -> T) -> T {
    let mut guard = PROVIDER.lock().unwrap();
    let provider = guard.get_or_insert_with(PawnIoProvider::new);
    f(provider)
}

fn log(level: &str, message: impl Into<String>) {
    let line = LogLine {
        time: now_hms(),
        level: level.to_string(),
        message: message.into(),
    };
    let guard = STATE.lock().unwrap();
    if let Some(state) = guard.as_ref() {
        if let Ok(mut log) = state.log.lock() {
            log.push(line);
            let len = log.len();
            if len > 500 {
                log.drain(0..len - 500);
            }
        }
    }
}

fn now_hms() -> String {
    #[cfg(windows)]
    {
        use windows::Win32::System::SystemInformation::GetLocalTime;
        let t = unsafe { GetLocalTime() };
        format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond)
    }
    #[cfg(not(windows))]
    {
        String::from("--:--:--")
    }
}

// ---------------------------------------------------------------------------
// Snapshots
// ---------------------------------------------------------------------------

/// Fast-changing, read-only metrics. Polled every second by the UI.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct LiveSnapshot {
    cpu_temperature_c: Option<f32>,
    cpu_power_w: Option<f32>,
    /// Effective CPU clock in MHz.
    cpu_frequency_mhz: Option<u32>,
    /// Whole-system CPU utilization 0..=100 (delta since the previous poll).
    cpu_utilization: Option<u32>,
    cpu_fan_rpm: Option<u16>,
    gpu_fan_rpm: Option<u16>,
    bios_fan_level: Option<u8>,
    /// BIOS fan-level window the firmware accepts in the active mode, in units
    /// of 100 RPM. Out-of-window writes are dropped by the firmware.
    fan_level_min: Option<u8>,
    fan_level_max: Option<u8>,
    performance_mode: Option<u8>,
    /// 1 = Type-C, 2 = barrel (圆口), 0 = unknown. Read every poll so the
    /// card follows a live adapter swap.
    ac_type: Option<u8>,
    gpu: Option<jlc_core::gpu::GpuSnapshot>,
    /// Live CPU power limits as tracked by the SMU firmware (PM table).
    smu_limits: Option<SmuLimitsInfo>,
    /// Memory inventory and current usage.
    memory: Option<jlc_core::memory::MemoryInfo>,
    /// Battery / charge-threshold state. `battery_present == false` on this
    /// desktop-like unit, so the card renders a disabled state.
    battery: jlc_core::battery::BatteryStatus,
    /// True when the window is parked in the tray and nothing was sampled.
    paused: bool,
    warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SmuLimitsInfo {
    stapm_limit_w: f32,
    stapm_value_w: f32,
    fast_limit_w: f32,
    fast_value_w: f32,
    slow_limit_w: f32,
    slow_value_w: f32,
}

/// Settings + capabilities. Only fetched on load and after actions.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct StateSnapshot {
    version: String,
    pawnio_installed: bool,
    pawnio_accessible: bool,
    pawnio_version: Option<String>,
    platform: PlatformInfo,
    cpu: CpuInfo,
    wmi: Option<WmiInfo>,
    /// Values read back from the OS/firmware; the forms prefer these over the config file.
    live_readback: LiveReadback,
    /// Limits the SMU firmware is enforcing right now. Read only here (on load
    /// and after an action), never in the 1 s poll, so the CPU form always
    /// reflects what the BIOS last applied for the active performance mode.
    smu_limits: Option<SmuLimitsInfo>,
    /// Tctl limit and Curve Optimizer as the firmware reports them.
    tctl_limit: Option<u32>,
    co_value: Option<i32>,
    config: Config,
    warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct LiveReadback {
    cpu_freq_max_mhz: Option<u32>,
    boost_mode: Option<u32>,
    active_cores: Option<u32>,
    physical_cores: u32,
    /// Windows power slider position, read from the OS overlay scheme.
    power_mode: Option<String>,
    /// True when the machine is running from the wall adapter.
    ac_online: bool,
    /// False on machines with no battery at all (this laptop), so the UI never
    /// claims "battery power" just because the adapter flag is odd.
    battery_present: bool,
    /// Cores Windows actually exposes (differs from the configured limit when
    /// the firmware ignores core parking).
    cores_visible: Option<u32>,
    /// `CPMINCORES` percentage, i.e. how much parking is configured.
    core_parking_percent: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PlatformInfo {
    manufacturer: String,
    model: String,
    bios: String,
    cpu_name: String,
    system_family: String,
    is_jiaolong: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct CpuInfo {
    family: u16,
    model: u16,
    stepping: u16,
    physical_cores: u32,
    logical_cores: u32,
    smu_platform: Option<String>,
    smu_version: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct WmiInfo {
    /// Raw vendor values (0/1/2/...) so the UI does not depend on Rust enum names.
    performance_mode: u8,
    gpu_mode: u8,
    ac_type: u8,
    touchpad_lock: u8,
    fn_lock: u8,
    ambient_light: u8,
    rgb_mode: u8,
    rgb_brightness: u8,
    rgb_color: (u8, u8, u8),
    cpu_thermometer: u8,
}

fn collect_smu_limits() -> Option<SmuLimitsInfo> {
    with_provider(|provider| {
        let smu = Smu::new(provider).ok()?;
        let l = jlc_core::smu::read_power_limits(&smu).ok()?;
        Some(SmuLimitsInfo {
            stapm_limit_w: l.stapm_limit_w,
            stapm_value_w: l.stapm_value_w,
            fast_limit_w: l.fast_limit_w,
            fast_value_w: l.fast_value_w,
            slow_limit_w: l.slow_limit_w,
            slow_value_w: l.slow_value_w,
        })
    })
}

fn build_live() -> LiveSnapshot {
    let mut warnings = Vec::new();

    // Tray-parked: skip every hardware query (SMU mailbox, PawnIO, WMI, NVML,
    // EC). The page is hidden, so nothing would consume the values anyway.
    if !is_active() {
        return LiveSnapshot {
            paused: true,
            ..LiveSnapshot::default()
        };
    }

    let mut live = LiveSnapshot {
        // Frequency, memory and GPU come from counters that need no elevation,
        // so they are collected before the early return below.
        ..LiveSnapshot::default()
    };

    live.cpu_frequency_mhz = jlc_core::device::cpu_frequency_mhz().0;
    live.cpu_utilization = jlc_core::device::cpu_utilization_percent();
    live.memory = jlc_core::memory::collect().ok();
    // Cheap when no battery is installed (one `GetSystemPowerStatus` call);
    // otherwise reads the EC snapshot, which is why it lives in the 1 s poll
    // rather than a faster one.
    live.battery = jlc_core::battery::status();

    if let Ok(nvml) = Nvml::load() {
        live.gpu = nvml.snapshot().ok();
    }

    if !jlc_core::is_elevated() {
        warnings.push("未以管理员运行：温度/风扇/功耗需提权".into());
        live.warnings = warnings;
        return live;
    }

    live.smu_limits = collect_smu_limits();
    with_provider(|provider| {
        if let Ok(t) = jlc_core::smu::cpu_temperature(provider) {
            live.cpu_temperature_c = Some(t);
        }
        live.cpu_power_w = jlc_core::smu::cpu_package_power(provider).ok().flatten();
    });
    if let Ok(wmi) = Wmi::open() {
        if let Ok((cpu, gpu)) = wmi.fan_rpms() {
            live.cpu_fan_rpm = Some(cpu);
            live.gpu_fan_rpm = Some(gpu);
        }
        live.bios_fan_level = wmi.max_fan_level().ok();
        live.ac_type = wmi.ac_type().ok().map(|a| match a {
            AcType::TypeC => 1,
            AcType::Barrel => 2,
            AcType::Unknown => 0,
        });
        if let Ok(mode) = wmi.performance_mode() {
            let (lo, hi) = mode.fan_window();
            live.fan_level_min = Some(lo);
            live.fan_level_max = Some(hi);
            live.performance_mode = Some(mode.as_byte());
        }
    } else {
        warnings.push("厂商 WMI 不可用".into());
    }
    live.warnings = warnings;
    live
}

fn build_state() -> StateSnapshot {
    let mut warnings = Vec::new();
    let mut snap = StateSnapshot {
        version: jlc_core::VERSION.to_string(),
        pawnio_installed: jlc_core::status::pawnio_installed(),
        config: Config::load_or_default(&Config::default_path()).unwrap_or_default(),
        ..StateSnapshot::default()
    };

    match jlc_core::device::Platform::detect() {
        Ok(p) => {
            snap.platform = PlatformInfo {
                manufacturer: p.manufacturer.unwrap_or_default(),
                model: p.model.unwrap_or_default(),
                bios: p.bios_version.unwrap_or_default(),
                cpu_name: p.cpu_name.unwrap_or_default(),
                system_family: p.system_family.unwrap_or_default(),
                is_jiaolong: p.is_jiaolong,
            };
        }
        Err(e) => warnings.push(format!("平台探测失败: {e}")),
    }

    let cpu = jlc_core::smu::AmdCpu::detect();
    snap.cpu.family = cpu.family;
    snap.cpu.model = cpu.model;
    snap.cpu.stepping = cpu.stepping;
    snap.cpu.physical_cores = jlc_core::device::physical_cores();
    snap.cpu.logical_cores = jlc_core::device::logical_cores();
    snap.cpu.smu_platform = jlc_core::smu::SmuPlatform::for_cpu(&cpu).map(|p| p.name.to_string());

    if jlc_core::is_elevated() {
        match jlc_core::pawnio::probe() {
            Ok(v) => {
                snap.pawnio_accessible = true;
                snap.pawnio_version = Some(format!(
                    "{}.{}.{}",
                    (v >> 16) & 0xFF,
                    (v >> 8) & 0xFF,
                    v & 0xFF
                ));
            }
            Err(e) => warnings.push(format!("PawnIO: {e}")),
        }
        snap.cpu.smu_version = *SMU_VERSION.get_or_init(|| {
            with_provider(|provider| Smu::new(provider).ok().and_then(|smu| smu.version().ok()))
        });

        match Wmi::open() {
            Ok(wmi) => match wmi.snapshot() {
                Ok(s) => {
                    let mut info = WmiInfo {
                        performance_mode: s.performance_mode.map(|v| v.as_byte()).unwrap_or(0xFF),
                        gpu_mode: s.gpu_mode.map(|v| v.as_byte()).unwrap_or(0xFF),
                        ac_type: match s.ac_type {
                            Some(AcType::TypeC) => 1,
                            Some(AcType::Barrel) => 2,
                            _ => 0xFF,
                        },
                        touchpad_lock: s.touchpad_lock.map(|v| v.as_byte()).unwrap_or(0xFF),
                        fn_lock: s.fn_lock.map(|v| v.as_byte()).unwrap_or(0xFF),
                        ambient_light: s.ambient_light.map(|v| v.as_byte()).unwrap_or(0xFF),
                        rgb_mode: s.rgb_mode.map(|v| v.as_byte()).unwrap_or(0xFF),
                        rgb_brightness: s.rgb_brightness.unwrap_or(0),
                        rgb_color: s.rgb_color.unwrap_or((0, 0, 0)),
                        cpu_thermometer: s.cpu_thermometer.unwrap_or(0),
                    };
                    if info.performance_mode == 0xFF {
                        info.performance_mode = 0;
                    }
                    snap.wmi = Some(info);
                }
                Err(e) => warnings.push(format!("WMI 快照: {e}")),
            },
            Err(e) => warnings.push(format!("WMI 打开: {e}")),
        }
    } else {
        warnings.push("未以管理员运行：SMU/WMI 控制不可用".into());
    }

    snap.live_readback.physical_cores = snap.cpu.physical_cores;
    // The Windows power slider is readable without elevation.
    snap.live_readback.power_mode = jlc_core::power::active_power_mode()
        .ok()
        .map(|m| power_mode_label(m).to_string());
    // AC state comes from the OS, not from the vendor's connector-type field.
    if let Ok(p) = jlc_core::device::PowerStatus::read() {
        snap.live_readback.ac_online = p.ac_online;
        snap.live_readback.battery_present = p.battery_present;
    }
    // Informational only: parking never removes a processor from the OS view,
    // so this number exists to spot real core removals (BIOS downcore /
    // `bcdedit /numproc`), never to validate `set_active_cores`.
    snap.live_readback.cores_visible = Some(jlc_core::power::active_cores_visible(
        snap.cpu.physical_cores,
    ));
    if jlc_core::is_elevated() {
        snap.live_readback.cpu_freq_max_mhz = jlc_core::power::max_cpu_freq().ok();
        snap.live_readback.boost_mode = jlc_core::power::boost_mode().ok();
        snap.live_readback.active_cores =
            jlc_core::power::active_cores(snap.cpu.physical_cores).ok();
        snap.live_readback.core_parking_percent = jlc_core::power::core_parking_percent().ok();
        // Power limits: what the SMU firmware enforces right now (the BIOS
        // re-applies them on every performance-mode switch). Tctl / CO have no
        // read-back mailbox command, so the last value this app wrote is the
        // best available truth.
        snap.smu_limits = collect_smu_limits();
    }
    snap.tctl_limit = Some(snap.config.tctl_temp_c).filter(|&v| v > 0);
    snap.co_value = Some(snap.config.smu_co_magnitude as i32);

    snap.warnings = warnings;
    snap
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

#[tauri::command]
fn get_live() -> Value {
    json!(build_live())
}

#[tauri::command]
fn get_state() -> Value {
    json!(build_state())
}

#[tauri::command]
fn get_log() -> Value {
    let guard = STATE.lock().unwrap();
    match guard.as_ref() {
        Some(state) => json!(state.log.lock().map(|l| l.clone()).unwrap_or_default()),
        None => json!([]),
    }
}

#[tauri::command]
fn clear_log() {
    let guard = STATE.lock().unwrap();
    if let Some(state) = guard.as_ref() {
        if let Ok(mut log) = state.log.lock() {
            log.clear();
        }
    }
}

fn save_config(cfg: &Config) -> Result<(), String> {
    cfg.save(&Config::default_path()).map_err(|e| e.to_string())
}

fn parse_mode(mode: &str) -> std::result::Result<PerformanceMode, String> {
    match mode {
        "balance" => Ok(PerformanceMode::Balance),
        "performance" => Ok(PerformanceMode::Performance),
        "quiet" => Ok(PerformanceMode::Quiet),
        other => Err(format!("未知模式 {other}")),
    }
}

fn mode_label(mode: PerformanceMode) -> &'static str {
    match mode {
        PerformanceMode::Quiet => "安静",
        PerformanceMode::Balance => "均衡",
        PerformanceMode::Performance => "狂飙",
        PerformanceMode::Unknown => "未知",
    }
}

/// Shared by the window command and the tray menu. Switches the BIOS mode and,
/// if a manual fan level is active and no longer fits the new mode's window,
/// clamps it and writes it back (the firmware silently drops out-of-window
/// values, so the fan would otherwise fall back to auto).
fn switch_mode(mode: PerformanceMode) -> Result<String, String> {
    let wmi = Wmi::open().map_err(|e| e.to_string())?;
    if matches!(mode, PerformanceMode::Performance)
        && wmi.ac_type().map_err(|e| e.to_string())? == AcType::TypeC
    {
        return Err("Type-C 供电时不支持狂飙模式".into());
    }
    wmi.set_performance_mode(mode).map_err(|e| e.to_string())?;
    // The BIOS applies new power limits asynchronously; give it a moment so the
    // follow-up get_live() readback shows the new STAPM/PPT values.
    std::thread::sleep(std::time::Duration::from_millis(600));

    // Fan: the firmware keeps the previous mode's MaxFanSpeed register even when
    // it no longer fits the new window (e.g. 58 left over from 狂飙 while 均衡
    // only accepts 35..=50). Check unconditionally: if the stored level is out
    // of window, clamp and write it back so the slider and the firmware agree.
    // Writing the level does not by itself engage the manual switch.
    let fan_note = {
        let current = wmi.max_fan_level().unwrap_or(0);
        let (clamped, adjusted) = jlc_core::fan::clamp_bios_level(mode, current);
        if adjusted {
            match wmi.set_max_fan_level(clamped) {
                Ok(()) => {
                    let path = Config::default_path();
                    if let Ok(mut cfg) = Config::load_or_default(&path) {
                        match mode.as_byte() {
                            1 => cfg.fastest_fan_level = clamped,
                            2 => cfg.playing_fan_level = clamped,
                            _ => cfg.work_fan_level = clamped,
                        }
                        let _ = save_config(&cfg);
                    }
                    format!("，风扇档位 {current} → {clamped}")
                }
                Err(e) => format!("，风扇档位夹值失败: {e}"),
            }
        } else {
            String::new()
        }
    };
    Ok(format!("已切换到{}模式{fan_note}", mode_label(mode)))
}

#[tauri::command]
fn set_mode(mode: String) -> Result<String, String> {
    switch_mode(parse_mode(&mode)?)
}

// --- fans -----------------------------------------------------------------

#[tauri::command]
fn set_fan_level(level: u8) -> Result<String, String> {
    let requested = jlc_core::safety::check_wmi_fan_level(level).map_err(|e| e.to_string())?;
    let wmi = Wmi::open().map_err(|e| e.to_string())?;
    // The firmware only honours levels inside the active mode's window; outside it the
    // write is dropped (below the floor it reverts to the automatic curve).
    let mode = wmi.performance_mode().unwrap_or(PerformanceMode::Unknown);
    let (level, adjusted) = jlc_core::fan::clamp_bios_level(mode, requested);
    wmi.set_max_fan_switch(SwitchState::On)
        .map_err(|e| e.to_string())?;
    wmi.set_max_fan_level(level).map_err(|e| e.to_string())?;
    let mut cfg = Config::load_or_default(&Config::default_path()).unwrap_or_default();
    match mode.as_byte() {
        1 => cfg.fastest_fan_level = level,
        2 => cfg.playing_fan_level = level,
        _ => cfg.work_fan_level = level,
    }
    save_config(&cfg)?;
    if adjusted {
        let (lo, hi) = mode.fan_window();
        Ok(format!(
            "BIOS 风扇档位 = {level}（{} 模式只接受 {lo}..={hi}，已从 {requested} 调整；\
             窗口外的值固件会丢弃，低于下限会退回自动曲线）",
            fan_mode_label(mode)
        ))
    } else {
        Ok(format!("BIOS 风扇档位 = {level}"))
    }
}

/// Chinese label for the fan window message.
fn fan_mode_label(mode: PerformanceMode) -> &'static str {
    match mode {
        PerformanceMode::Quiet => "安静",
        PerformanceMode::Balance => "均衡",
        PerformanceMode::Performance => "狂飙",
        PerformanceMode::Unknown => "未知",
    }
}

#[tauri::command]
fn fan_auto() -> Result<String, String> {
    let wmi = Wmi::open().map_err(|e| e.to_string())?;
    wmi.set_max_fan_switch(SwitchState::Off)
        .map_err(|e| e.to_string())?;
    Ok("已恢复 BIOS 自动风扇控制".into())
}

#[tauri::command]
fn smu_apply(kind: String, value: i32) -> Result<String, String> {
    let mut provider = PawnIoProvider::new();
    let smu = Smu::new(&mut provider).map_err(|e| e.to_string())?;
    let path = Config::default_path();
    let mut cfg = Config::load_or_default(&path).unwrap_or_default();
    let msg = match kind.as_str() {
        "slow" => {
            let v = jlc_core::safety::check_smu_ppt(value as u32).map_err(|e| e.to_string())?;
            jlc_core::smu::set_slow_limit(&smu, v).map_err(|e| e.to_string())?;
            cfg.smu_slow_limit_w = v;
            format!("SMU slow-limit = {v} W")
        }
        "fast" => {
            let v = jlc_core::safety::check_smu_ppt(value as u32).map_err(|e| e.to_string())?;
            jlc_core::smu::set_fast_limit(&smu, v).map_err(|e| e.to_string())?;
            cfg.smu_fast_limit_w = v;
            format!("SMU fast-limit = {v} W")
        }
        "tctl" => {
            let v = jlc_core::safety::check_smu_tctl(value as u32).map_err(|e| e.to_string())?;
            jlc_core::smu::set_tctl_temp(&smu, v).map_err(|e| e.to_string())?;
            cfg.tctl_temp_c = v;
            format!("SMU Tctl = {v} °C")
        }
        "co" => {
            let v = jlc_core::safety::check_co(value).map_err(|e| e.to_string())?;
            jlc_core::smu::set_curve_optimizer(&smu, v).map_err(|e| e.to_string())?;
            cfg.smu_co_magnitude = v;
            format!("Curve Optimizer = {v:+}（负值=降压）")
        }
        other => return Err(format!("未知 SMU 操作 {other}")),
    };
    save_config(&cfg)?;
    std::thread::sleep(std::time::Duration::from_millis(250));
    Ok(msg)
}

#[tauri::command]
fn windows_power(kind: String, value: u32) -> Result<String, String> {
    match kind.as_str() {
        "mode" => {
            use jlc_core::power::{active_power_mode, set_power_mode, PowerMode};
            let mode = match value {
                0 => PowerMode::BestEfficiency,
                1 => PowerMode::Balanced,
                _ => PowerMode::BestPerformance,
            };
            set_power_mode(mode).map_err(|e| e.to_string())?;
            // Read back what Windows actually applied instead of echoing the
            // request: some systems refuse an overlay and silently stay put.
            let actual = active_power_mode().unwrap_or(mode);
            Ok(format!("Windows 电源模式 = {}", power_mode_label(actual)))
        }
        "freq" => {
            jlc_core::power::set_max_cpu_freq(value).map_err(|e| e.to_string())?;
            let mut cfg = Config::load_or_default(&Config::default_path()).unwrap_or_default();
            cfg.cpu_freq_max_mhz = value;
            let _ = save_config(&cfg);
            Ok(format!("CPU 频率上限 = {value} MHz (0=不限)"))
        }
        "boost" => {
            jlc_core::power::set_boost_mode(value != 0).map_err(|e| e.to_string())?;
            let mut cfg = Config::load_or_default(&Config::default_path()).unwrap_or_default();
            cfg.boost_enabled = value != 0;
            let _ = save_config(&cfg);
            Ok(format!("睿频 = {}", if value != 0 { "开" } else { "关" }))
        }
        "cores" => {
            let physical = jlc_core::device::physical_cores();
            let mut cfg = Config::load_or_default(&Config::default_path()).unwrap_or_default();
            if value == 0 {
                jlc_core::power::restore_active_cores().map_err(|e| e.to_string())?;
                cfg.active_cores = 0;
                let _ = save_config(&cfg);
                Ok("已恢复所有核心".into())
            } else {
                if value > physical {
                    return Err(format!("超过物理核心数 {physical}"));
                }
                jlc_core::power::set_active_cores(value, physical).map_err(|e| e.to_string())?;
                cfg.active_cores = value;
                let _ = save_config(&cfg);
                Ok(format!("核心限制 = {value}/{physical}"))
            }
        }
        other => Err(format!("未知电源操作 {other}")),
    }
}

// --- GPU -------------------------------------------------------------------

#[tauri::command]
fn gpu_oc(core: i32, mem: i32) -> Result<String, String> {
    let core = jlc_core::safety::check_gpu_core_offset(core).map_err(|e| e.to_string())?;
    let mem = jlc_core::safety::check_gpu_mem_offset(mem).map_err(|e| e.to_string())?;
    let nvml = Nvml::load().map_err(|e| e.to_string())?;
    nvml.set_clock_offsets(core, mem)
        .map_err(|e| e.to_string())?;
    let mut cfg = Config::load_or_default(&Config::default_path()).unwrap_or_default();
    cfg.gpu_core_offset_mhz = core;
    cfg.gpu_mem_offset_mhz = mem;
    let _ = save_config(&cfg);
    Ok(format!("GPU 偏移 core={core} MHz mem={mem} MHz"))
}

#[tauri::command]
fn gpu_lock(min: Option<u32>, max: u32) -> Result<String, String> {
    let max = jlc_core::safety::check_gpu_lock(max).map_err(|e| e.to_string())?;
    let min = jlc_core::safety::check_gpu_lock(min.unwrap_or(max)).map_err(|e| e.to_string())?;
    if min > max {
        return Err("最小频率不能大于最大频率".into());
    }
    let nvml = Nvml::load().map_err(|e| e.to_string())?;
    nvml.lock_graphics_clock(min, max)
        .map_err(|e| e.to_string())?;
    let mut cfg = Config::load_or_default(&Config::default_path()).unwrap_or_default();
    cfg.gpu_clock_lock_mhz = max;
    cfg.gpu_clock_lock_min_mhz = min;
    let _ = save_config(&cfg);
    Ok(format!("GPU 锁频 {min}..{max} MHz"))
}

#[tauri::command]
fn gpu_unlock() -> Result<String, String> {
    let nvml = Nvml::load().map_err(|e| e.to_string())?;
    nvml.reset_graphics_clock().map_err(|e| e.to_string())?;
    let _ = nvml.reset_memory_clock();
    let mut cfg = Config::load_or_default(&Config::default_path()).unwrap_or_default();
    cfg.gpu_clock_lock_mhz = 0;
    cfg.gpu_clock_lock_min_mhz = 0;
    let _ = save_config(&cfg);
    Ok("已解除 GPU 频率锁".into())
}

// --- battery ---------------------------------------------------------------

/// A refused write is only "poisonous" when the EC transport itself failed;
/// pre-flight refusals (no battery, not elevated, EC module missing) leave the
/// app usable so the user can fix the cause and retry.
fn battery_call(f: impl FnOnce() -> jlc_core::Result<String>) -> Result<String, String> {
    if jlc_core::battery::is_poisoned() {
        return Err("EC 事务此前已失败，需重启应用后再试".into());
    }
    match f() {
        Ok(msg) => Ok(msg),
        Err(e) => {
            if e.is_ec_transport_failure() {
                jlc_core::battery::mark_poisoned();
            }
            Err(e.to_string())
        }
    }
}

/// Sets the charge ceiling (50..=100 %). The EC firmware then keeps the
/// hysteresis on its own; refused outright on a machine without a battery.
#[tauri::command]
fn battery_set_limit(percent: u8) -> Result<String, String> {
    battery_call(|| jlc_core::battery::set_charge_limit(percent))
}

/// Returns charging control to the normal policy.
#[tauri::command]
fn battery_clear_limit() -> Result<String, String> {
    battery_call(jlc_core::battery::clear_charge_limit)
}

// --- window ----------------------------------------------------------------

/// Last content size the window was fitted to. The page reports its size after
/// every action (form values change the layout), so this guards against
/// re-centering the window on every click — only the first fit moves it, and
/// subsequent calls with an unchanged size do nothing at all.
static FITTED: Mutex<Option<(u32, u32)>> = Mutex::new(None);

/// Called by the page once (and after layout changes) with its content size in
/// CSS px. The window is then sized to exactly fit, so there is never a
/// scrollbar and never dead space below the cards.
#[tauri::command]
fn fit_window(width: f64, height: f64, window: tauri::WebviewWindow) -> Result<String, String> {
    let want = (width.round() as u32, height.round() as u32);
    let mut fitted = FITTED.lock().unwrap_or_else(|e| e.into_inner());
    if *fitted == Some(want) {
        // Nothing moved: leave the window exactly where the user put it.
        return Ok("布局未变化".into());
    }
    let first_fit = fitted.is_none();

    // `set_size` takes the inner (content) size in CSS px. Keep the min/max
    // in lock-step so the fixed-size window does not fight the fit.
    let size = tauri::LogicalSize::new(want.0 as f64, want.1 as f64);
    if let Err(e) = window.set_size(size) {
        log("err", format!("fit_window set_size: {e}"));
        return Err(e.to_string());
    }
    window.set_min_size(Some(size)).map_err(|e| e.to_string())?;
    window.set_max_size(Some(size)).map_err(|e| e.to_string())?;
    // Center once, on the first fit only: afterwards the window stays put.
    if first_fit {
        window.center().map_err(|e| e.to_string())?;
    }
    *fitted = Some(want);
    let inner = window.inner_size().map_err(|e| e.to_string())?;
    Ok(format!(
        "窗口已按内容适配：内容 {}x{}，窗口 {}x{}",
        width as u32, height as u32, inner.width, inner.height
    ))
}

// --- RGB -------------------------------------------------------------------

/// Sets the keyboard backlight: brightness (0..=3) and/or an `RRGGBB` colour.
///
/// These are the only two knobs the firmware honours. There is no on/off switch
/// because `Mode=Off` is silently ignored — brightness 0 is what turns the
/// backlight off. A colour write implies `Fixed` mode, which `Wmi::rgb_set_state`
/// handles with the required settle delay.
#[tauri::command]
fn rgb_set(brightness: Option<u8>, color: Option<String>) -> Result<String, String> {
    let wmi = Wmi::open().map_err(|e| e.to_string())?;

    let parsed = match color.as_deref().map(|s| s.trim().trim_start_matches('#')) {
        Some(hex) => {
            if hex.len() != 6 {
                return Err("颜色格式应为 RRGGBB".into());
            }
            let r = u8::from_str_radix(&hex[0..2], 16).map_err(|_| "无效颜色")?;
            let g = u8::from_str_radix(&hex[2..4], 16).map_err(|_| "无效颜色")?;
            let b = u8::from_str_radix(&hex[4..6], 16).map_err(|_| "无效颜色")?;
            Some((r, g, b))
        }
        None => None,
    };

    let mut cfg = Config::load_or_default(&Config::default_path()).unwrap_or_default();
    let level = match brightness {
        Some(v) => v.min(3),
        None => wmi.rgb_brightness().unwrap_or(cfg.rgb_brightness).min(3),
    };

    wmi.rgb_set_state(level, parsed)
        .map_err(|e| e.to_string())?;

    cfg.rgb_brightness = level;
    if let Some((r, g, b)) = parsed {
        cfg.rgb_color = [r, g, b];
    }
    let _ = save_config(&cfg);

    // Report the firmware's state, not the request.
    let (actual_level, (r, g, b)) = wmi.rgb_state().map_err(|e| e.to_string())?;
    Ok(format!("亮度 {actual_level}，颜色 {r:02X}{g:02X}{b:02X}"))
}

// --- misc ------------------------------------------------------------------

#[tauri::command]
fn misc_set(kind: String, on: bool) -> Result<String, String> {
    let wmi = Wmi::open().map_err(|e| e.to_string())?;
    let state = if on {
        SwitchState::On
    } else {
        SwitchState::Off
    };
    match kind.as_str() {
        "tp" => {
            wmi.set_touchpad_lock(state).map_err(|e| e.to_string())?;
            Ok(format!("触摸板锁 = {state:?}"))
        }
        "fn" => {
            wmi.set_fn_lock(state).map_err(|e| e.to_string())?;
            Ok(format!("Fn 锁 = {state:?}"))
        }
        "ambient" => {
            wmi.set_ambient_light(state).map_err(|e| e.to_string())?;
            Ok(format!("氛围灯 = {state:?}"))
        }
        "mux" => {
            let mode = if on {
                GpuMode::Discrete
            } else {
                GpuMode::Hybrid
            };
            wmi.set_gpu_mode(mode).map_err(|e| e.to_string())?;
            Ok(format!("显卡模式 = {mode:?}（重启后生效）"))
        }
        other => Err(format!("未知开关 {other}")),
    }
}

#[tauri::command]
fn reboot_now() -> Result<String, String> {
    std::process::Command::new("shutdown.exe")
        .args(["-r", "-t", "2"])
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok("系统将在 2 秒后重启".into())
}

/// Paints the window frame (title bar + border) dark, leaving the page's own
/// colour scheme untouched.
///
/// Done through DWM rather than `Window::set_theme` on purpose: the latter also
/// flips the WebView's `prefers-color-scheme`, which would turn the whole UI
/// dark instead of just the frame.
fn apply_dark_title_bar(window: &tauri::WebviewWindow) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};

    let Ok(handle) = window.hwnd() else { return };
    let enabled: i32 = 1;
    let status = unsafe {
        DwmSetWindowAttribute(
            HWND(handle.0),
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &enabled as *const i32 as *const _,
            std::mem::size_of::<i32>() as u32,
        )
    };
    if status.is_err() {
        log("warn", format!("深色标题栏设置失败: {status:?}"));
    }
}

/// Icon frames are addressed by size, so the ICO is parsed here instead of
/// going through the shell (`PrivateExtractIcons` also picks a frame, but it
/// brings a file path, a DPI guess and a `Win32_UI_Shell` dependency along).
fn ico_frame(ico: &[u8], size: u32) -> Option<&[u8]> {
    let read16 = |at: usize| -> Option<u16> {
        ico.get(at..at + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
    };
    let read32 = |at: usize| -> Option<u32> {
        ico.get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    if read16(2)? != 1 {
        return None; // 1 = icon, 2 = cursor
    }
    let count = read16(4)? as usize;
    let mut best: Option<((u32, u32), &[u8])> = None;
    for i in 0..count {
        let entry = 6 + i * 16;
        // 0 means 256 for both axes.
        let width = match ico.get(entry) {
            Some(&0) => 256,
            Some(&w) => w as u32,
            None => return None,
        };
        let len = read32(entry + 8)? as usize;
        let offset = read32(entry + 12)? as usize;
        let data = ico.get(offset..offset + len)?;
        // Prefer an exact match, then the smallest frame that is still larger
        // than the request, and only then the biggest frame available.
        let rank = if width == size {
            (0, width)
        } else if width > size {
            (1, width)
        } else {
            (2, u32::MAX - width)
        };
        if best.is_none_or(|(b, _)| rank < b) {
            best = Some((rank, data));
        }
    }
    best.map(|(_, data)| data)
}

/// HICON built from an exact-size frame of the embedded `icon.ico`.
fn hicon_from_ico(size: u32) -> Option<windows::Win32::UI::WindowsAndMessaging::HICON> {
    use windows::Win32::UI::WindowsAndMessaging::{CreateIconFromResourceEx, IMAGE_FLAGS};

    let frame = ico_frame(include_bytes!("../icons/icon.ico"), size)?;
    // A zero width/height means "use the bitmap's own size", i.e. no resample.
    // `dwver` 0x00030000 asks for the Vista+ layout that carries an alpha
    // channel; without it Windows falls back to the AND mask for transparency.
    unsafe { CreateIconFromResourceEx(frame, true, 0x0003_0000, 0, 0, IMAGE_FLAGS(0)) }.ok()
}

/// Hands the window the icons Windows asks for by size: `ICON_SMALL` for the
/// title bar, the taskbar button and Task Manager, `ICON_BIG` for Alt+Tab and
/// any shell that owns a big slot.
fn apply_window_icon(window: &tauri::WebviewWindow) {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, ICON_BIG, ICON_SMALL, WM_SETICON};

    let Ok(handle) = window.hwnd() else { return };
    let hwnd = HWND(handle.0);

    // The window is DPI-scaled, so the shell wants 16 and 32 *logical* pixels.
    let scale = window.scale_factor().unwrap_or(1.0);
    let small = (16.0 * scale).round() as u32;
    let big = (32.0 * scale).round() as u32;

    for (kind, size) in [(ICON_SMALL, small), (ICON_BIG, big)] {
        let Some(icon) = hicon_from_ico(size) else {
            log("warn", format!("缺少 {size}px 图标资源"));
            continue;
        };
        // Deliberately leaked: the window keeps the handle for its whole life,
        // and it is still in use when this function returns.
        unsafe {
            SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(kind as usize)),
                Some(LPARAM(icon.0 as isize)),
            );
        }
    }
}

/// True when the Windows taskbar/theme is the light one.
///
/// Read from `Personalize\SystemUsesLightTheme`; missing means the Windows
/// default (light), so the black mark is used.
fn taskbar_uses_light_theme() -> bool {
    use windows::core::w;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let mut value: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    if status.is_err() {
        return true;
    }
    value != 0
}

/// Tray icon with a three-entry mode submenu and "退出". Uses the same
/// `switch_mode` as the window so the fan clamp applies to both paths.
fn setup_tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem, SubmenuBuilder};
    use tauri::tray::TrayIconBuilder;

    // Dedicated 32x32 RGBA icons. Two colourways ship because a black mark is
    // invisible on a dark taskbar (and vice versa); the theme decides.
    let light_taskbar = taskbar_uses_light_theme();
    let bytes: &[u8] = if light_taskbar {
        include_bytes!("../icons/tray.png")
    } else {
        include_bytes!("../icons/tray-light.png")
    };
    let icon = tauri::image::Image::from_bytes(bytes)
        .map_err(|e| tauri::Error::AssetNotFound(format!("tray.png: {e}")))?;

    let mode_menu = SubmenuBuilder::new(app, "性能模式")
        .item(&MenuItem::with_id(
            app,
            "mode_quiet",
            "安静",
            true,
            None::<&str>,
        )?)
        .item(&MenuItem::with_id(
            app,
            "mode_balance",
            "均衡",
            true,
            None::<&str>,
        )?)
        .item(&MenuItem::with_id(
            app,
            "mode_performance",
            "狂飙",
            true,
            None::<&str>,
        )?)
        .build()?;
    let show = MenuItem::with_id(app, "show", "打开主界面", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &mode_menu, &quit])?;

    let tray = TrayIconBuilder::with_id("main")
        .icon(icon)
        .tooltip("蛟龙控制中心")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id().as_ref() {
            "mode_quiet" => log(
                "info",
                match switch_mode(PerformanceMode::Quiet) {
                    Ok(m) => m,
                    Err(e) => format!("切换失败: {e}"),
                },
            ),
            "mode_balance" => log(
                "info",
                match switch_mode(PerformanceMode::Balance) {
                    Ok(m) => m,
                    Err(e) => format!("切换失败: {e}"),
                },
            ),
            "mode_performance" => log(
                "info",
                match switch_mode(PerformanceMode::Performance) {
                    Ok(m) => m,
                    Err(e) => format!("切换失败: {e}"),
                },
            ),
            "show" => show_main(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            // Left click: bring the window back.
            if let tauri::tray::TrayIconEvent::Click {
                button: tauri::tray::MouseButton::Left,
                button_state: tauri::tray::MouseButtonState::Up,
                ..
            } = event
            {
                show_main(tray.app_handle());
            }
        })
        .build(app)?;

    // NIM_ADD is silently dropped when Explorer is not ready (or refuses the
    // request); a NIM_MODIFY afterwards surfaces the real status and, in the
    // common "taskbar not ready yet" case, retries until it lands.
    let mut attempts = 0;
    loop {
        match tray.set_visible(true) {
            Ok(()) => break,
            Err(e) => {
                attempts += 1;
                log(
                    "warn",
                    format!("托盘图标尚未被任务栏接受（第 {attempts} 次）: {e}"),
                );
                if attempts >= 10 {
                    return Err(e);
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
        }
    }
    Ok(())
}

fn show_main(app: &tauri::AppHandle) {
    use tauri::Manager;
    set_active(true);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn main() {
    *STATE.lock().unwrap() = Some(AppState {
        log: Mutex::new(Vec::new()),
    });
    log("info", "jiaolong-gui 启动");

    tauri::Builder::default()
        // Single instance: a second launch brings the first window to the front
        // instead of starting another copy that would race for the EC/SMU.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main(app);
        }))
        .setup(|app| {
            use tauri::Manager;
            setup_tray(app.handle())?;
            if let Some(w) = app.get_webview_window("main") {
                apply_window_icon(&w);
                apply_dark_title_bar(&w);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Close = hide to tray. The process (and the EC/SMU state it owns)
            // stays alive until "退出" in the tray menu.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                set_active(false);
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_live,
            get_state,
            get_log,
            clear_log,
            set_mode,
            set_fan_level,
            fan_auto,
            smu_apply,
            windows_power,
            gpu_oc,
            gpu_lock,
            gpu_unlock,
            battery_set_limit,
            battery_clear_limit,
            fit_window,
            rgb_set,
            misc_set,
            reboot_now
        ])
        .run(tauri::generate_context!())
        .expect("error while running jiaolong-gui");
}
