//! Aggregated system status for `jiaolong status`.
//!
//! Combines every read-only source into one serializable snapshot. Each section
//! is optional so a partially working environment (e.g. no PawnIO installed yet)
//! still yields a useful report instead of an error.

use serde::{Deserialize, Serialize};

use crate::device::{Platform, PowerStatus};
use crate::error::Result;
use crate::gpu::{GpuSnapshot, Nvml};
use crate::pawnio::PawnIoProvider;
use crate::smu::{AmdCpu, SmuPlatform};
use crate::wmi::{Wmi, WmiSnapshot};

/// Full machine status.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Status {
    pub platform: Platform,
    pub power: PowerStatus,
    pub cpu: CpuStatus,
    pub memory: crate::memory::MemoryInfo,
    pub wmi: Option<WmiSnapshot>,
    pub gpu: Option<GpuSnapshot>,
    pub driver: DriverStatus,
}

/// CPU related readings.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CpuStatus {
    pub cpu: Option<String>,
    pub family: u16,
    pub model: u16,
    pub stepping: u16,
    pub logical_cores: u32,
    pub physical_cores: u32,
    pub temperature_c: Option<f32>,
    pub package_power_w: Option<f32>,
    /// Effective clock right now, derived from the performance counters.
    pub frequency_mhz: Option<u32>,
    /// That clock as a percentage of the nominal base clock.
    pub frequency_percent: Option<u32>,
    pub smu_platform: Option<String>,
    pub smu_version: Option<u32>,
}

/// PawnIO driver state.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DriverStatus {
    pub pawnio_installed: bool,
    pub pawnio_accessible: bool,
    pub pawnio_version: Option<u32>,
    pub elevated: bool,
}

impl Status {
    /// Collects the status snapshot. Works both elevated (full data) and
    /// unelevated (platform + driver info only).
    pub fn collect(include_gpu: bool) -> Result<Self> {
        let mut status = Status {
            platform: Platform::detect().unwrap_or_default(),
            ..Status::default()
        };
        status.power = PowerStatus::read().unwrap_or_default();
        status.driver.elevated = crate::is_elevated();
        status.driver.pawnio_installed = pawnio_installed();

        let cpu = AmdCpu::detect();
        status.cpu.cpu = status.platform.cpu_name.clone();
        status.cpu.family = cpu.family;
        status.cpu.model = cpu.model;
        status.cpu.stepping = cpu.stepping;
        status.cpu.logical_cores = crate::device::logical_cores();
        status.cpu.physical_cores = crate::device::physical_cores();
        status.cpu.smu_platform = SmuPlatform::for_cpu(&cpu).map(|p| p.name.to_string());
        let (freq, pct) = crate::device::cpu_frequency_mhz();
        status.cpu.frequency_mhz = freq;
        status.cpu.frequency_percent = pct;
        status.memory = crate::memory::collect().unwrap_or_default();

        if include_gpu {
            if let Ok(nvml) = Nvml::load() {
                status.gpu = nvml.snapshot().ok();
            }
        }

        if status.driver.pawnio_installed && crate::is_elevated() {
            let mut provider = PawnIoProvider::new();
            if let Ok(version) = crate::pawnio::probe() {
                status.driver.pawnio_accessible = true;
                status.driver.pawnio_version = Some(version);
            }
            status.cpu.temperature_c = crate::smu::cpu_temperature(&mut provider).ok();
            if let Ok(mut power) = crate::smu::PackagePower::new(&mut provider) {
                let _ = power.sample_watts();
                std::thread::sleep(std::time::Duration::from_millis(250));
                status.cpu.package_power_w = power.sample_watts().ok().flatten();
            }
            if let Ok(smu) = crate::smu::Smu::new(&mut provider) {
                status.cpu.smu_version = smu.version().ok();
            }
        }

        // The vendor WMI interface needs elevation; skip silently otherwise.
        if crate::is_elevated() {
            if let Ok(wmi) = Wmi::open() {
                status.wmi = wmi.snapshot().ok();
            }
        }
        Ok(status)
    }
}

/// Checks the PawnIO uninstall registry key (same lookup LHM uses).
pub fn pawnio_installed() -> bool {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::WIN32_ERROR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
    };
    for path in [
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO",
        r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO",
    ] {
        unsafe {
            let mut key = HKEY::default();
            let path_w = HSTRING::from(path);
            let status = RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(path_w.as_ptr()),
                None,
                KEY_READ,
                &mut key,
            );
            if status == WIN32_ERROR(0) {
                let _ = RegCloseKey(key);
                return true;
            }
        }
    }
    false
}

/// Renders a human readable report.
impl std::fmt::Display for Status {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "平台     : {}", self.platform.summary())?;
        writeln!(f, "供电     : {}", self.power.summary())?;
        writeln!(
            f,
            "CPU      : family 0x{:X} model 0x{:X} stepping {} / {}(物理) {} (逻辑) 线程",
            self.cpu.family,
            self.cpu.model,
            self.cpu.stepping,
            self.cpu.physical_cores,
            self.cpu.logical_cores
        )?;
        if let Some(t) = self.cpu.temperature_c {
            writeln!(f, "CPU 温度 : {t:.1} °C")?;
        }
        if let Some(p) = self.cpu.package_power_w {
            writeln!(f, "CPU 功耗 : {p:.1} W")?;
        }
        if let Some(mhz) = self.cpu.frequency_mhz {
            writeln!(f, "CPU 频率 : {mhz} MHz")?;
        }
        if !self.memory.modules.is_empty() {
            let m = &self.memory;
            let used_gb = m.used_mib as f32 / 1024.0;
            let total_gb = m.total_visible_mib as f32 / 1024.0;
            writeln!(
                f,
                "内存     : {used_gb:.1} / {total_gb:.0} GB ({:.0}%)",
                m.used_percent
            )?;
            if let Some(first) = m.modules.first() {
                let timing = m
                    .timing_summary
                    .clone()
                    .unwrap_or_else(|| "固件未提供".into());
                writeln!(
                    f,
                    "内存频率 : {} MT/s · {timing} · {} × {} GB",
                    first.configured_mts, m.slots_used, first.capacity_gib
                )?;
            }
        }
        if let Some(name) = &self.cpu.smu_platform {
            writeln!(
                f,
                "SMU      : {name}{}",
                self.cpu
                    .smu_version
                    .map(|v| format!(" (version 0x{v:08X})"))
                    .unwrap_or_default()
            )?;
        }
        if let Some(wmi) = &self.wmi {
            if let Some(mode) = wmi.performance_mode {
                writeln!(f, "性能模式 : {mode:?}")?;
            }
            if let Some((cpu, gpu)) = wmi.fan_rpms {
                writeln!(f, "风扇     : CPU {cpu} RPM / GPU {gpu} RPM")?;
            }
            if let Some(level) = wmi.max_fan_level {
                writeln!(f, "BIOS 档位: {level}")?;
            }
            if let Some(lock) = wmi.touchpad_lock {
                writeln!(f, "触摸板锁 : {lock:?}")?;
            }
            if let Some(lock) = wmi.fn_lock {
                writeln!(f, "Fn 锁    : {lock:?}")?;
            }
            if let Some(color) = wmi.rgb_color {
                writeln!(
                    f,
                    "键盘灯   : {:?} 亮度 {:?} 颜色 #{:02X}{:02X}{:02X}",
                    wmi.rgb_mode, wmi.rgb_brightness, color.0, color.1, color.2
                )?;
            }
        }
        if let Some(gpu) = &self.gpu {
            writeln!(
                f,
                "GPU      : {} / {}°C / {} MHz / 显存 {}/{} MiB / {:.1} W",
                gpu.name,
                gpu.temperature_c
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "?".into()),
                gpu.core_clock_mhz.unwrap_or(0),
                gpu.memory_used_mib.unwrap_or(0),
                gpu.memory_total_mib.unwrap_or(0),
                gpu.power_watts.unwrap_or(0.0)
            )?;
        }
        writeln!(
            f,
            "驱动     : PawnIO {} / 可访问 {} / 管理员 {}",
            if self.driver.pawnio_installed {
                "已安装"
            } else {
                "未安装"
            },
            if self.driver.pawnio_accessible {
                "是"
            } else {
                "否"
            },
            if self.driver.elevated { "是" } else { "否" }
        )?;
        Ok(())
    }
}
