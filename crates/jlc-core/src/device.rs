//! Platform detection and environment checks.
//!
//! Everything here is read-only and works without elevation, so `jiaolong info`
//! can be used to verify a machine before touching hardware.

use serde::{Deserialize, Serialize};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

use crate::error::{Error, Result};

/// Identifies the laptop this crate was written for.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Platform {
    pub manufacturer: Option<String>,
    pub model: Option<String>,
    pub system_family: Option<String>,
    pub bios_version: Option<String>,
    pub cpu_name: Option<String>,
    pub gpu_name: Option<String>,
    pub is_jiaolong: bool,
}

impl Platform {
    /// Reads platform strings through WMI `root\CIMV2`.
    pub fn detect() -> Result<Self> {
        #[derive(Deserialize)]
        #[allow(non_snake_case)]
        struct Win32ComputerSystem {
            Manufacturer: Option<String>,
            Model: Option<String>,
            SystemFamily: Option<String>,
        }
        #[derive(Deserialize)]
        #[allow(non_snake_case)]
        struct Win32Bios {
            SMBIOSBIOSVersion: Option<String>,
        }
        #[derive(Deserialize)]
        #[allow(non_snake_case)]
        struct Win32Processor {
            Name: Option<String>,
        }
        #[derive(Deserialize)]
        #[allow(non_snake_case)]
        struct Win32VideoController {
            Name: Option<String>,
        }

        let con = wmi::WMIConnection::new()
            .map_err(|e| Error::WmiUnavailable(format!("连接 ROOT\\CIMV2 失败: {e}")))?;

        let mut platform = Platform::default();
        if let Ok(rows) = con.raw_query::<Win32ComputerSystem>(
            "SELECT Manufacturer, Model, SystemFamily FROM Win32_ComputerSystem",
        ) {
            if let Some(row) = rows.into_iter().next() {
                platform.manufacturer = row.Manufacturer;
                platform.model = row.Model;
                platform.system_family = row.SystemFamily;
            }
        }
        if let Ok(rows) = con.raw_query::<Win32Bios>("SELECT SMBIOSBIOSVersion FROM Win32_BIOS") {
            platform.bios_version = rows.into_iter().next().and_then(|r| r.SMBIOSBIOSVersion);
        }
        if let Ok(rows) = con.raw_query::<Win32Processor>("SELECT Name FROM Win32_Processor") {
            platform.cpu_name = rows.into_iter().next().and_then(|r| r.Name);
        }
        if let Ok(rows) =
            con.raw_query::<Win32VideoController>("SELECT Name FROM Win32_VideoController")
        {
            platform.gpu_name = rows.into_iter().find_map(|r| r.Name);
        }

        let manufacturer = platform.manufacturer.as_deref().unwrap_or_default();
        let model = platform.model.as_deref().unwrap_or_default();
        platform.is_jiaolong = manufacturer.eq_ignore_ascii_case("MECHREVO")
            && (model.contains("Jiaolong") || model.contains("MRID"));

        Ok(platform)
    }

    /// Compact one-line description.
    pub fn summary(&self) -> String {
        format!(
            "{} {} (BIOS {}) / {} / {}",
            self.manufacturer.as_deref().unwrap_or("?"),
            self.model.as_deref().unwrap_or("?"),
            self.bios_version.as_deref().unwrap_or("?"),
            self.cpu_name.as_deref().unwrap_or("?"),
            self.gpu_name.as_deref().unwrap_or("?"),
        )
    }
}

/// AC/battery state read through `GetSystemPowerStatus`.
///
/// Desktops and machines whose battery was removed report `BatteryFlag = 128`
/// ("no system battery") with `BatteryLifePercent = 255` ("unknown"). That is
/// **not** the same as running on battery, so the two are tracked separately:
/// a caller that only looks at `ac_online` cannot tell a desk-side machine from
/// a laptop on battery power.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct PowerStatus {
    /// Mains adapter connected (`ACLineStatus == 1`).
    pub ac_online: bool,
    /// A battery is actually installed (`BatteryFlag` is not the "no battery"
    /// sentinel). False on this laptop model, which has no battery at all.
    pub battery_present: bool,
    pub battery_percent: Option<u8>,
    pub charging: bool,
}

impl PowerStatus {
    /// `BatteryFlag` bit 7 (0x80) means "no system battery".
    const NO_SYSTEM_BATTERY: u8 = 0x80;
    /// `BatteryFlag` bit 3 (0x08) means "charging".
    const CHARGING: u8 = 0x08;
    /// `BatteryLifePercent` uses 255 for "unknown".
    const PERCENT_UNKNOWN: u8 = 255;

    pub fn read() -> Result<Self> {
        let mut status = SYSTEM_POWER_STATUS::default();
        if unsafe { GetSystemPowerStatus(&mut status) }.is_err() {
            return Err(Error::win32(
                "GetSystemPowerStatus",
                std::io::Error::last_os_error(),
            ));
        }
        let no_battery = status.BatteryFlag & Self::NO_SYSTEM_BATTERY != 0;
        Ok(PowerStatus {
            ac_online: status.ACLineStatus == 1,
            battery_present: !no_battery && status.BatteryLifePercent != Self::PERCENT_UNKNOWN,
            battery_percent: if no_battery || status.BatteryLifePercent == Self::PERCENT_UNKNOWN {
                None
            } else {
                Some(status.BatteryLifePercent)
            },
            charging: !no_battery && status.BatteryFlag & Self::CHARGING != 0,
        })
    }

    /// Short human-readable summary for the CLI.
    pub fn summary(&self) -> String {
        if !self.battery_present {
            // No battery: report the adapter state only, never a phantom "电池".
            return if self.ac_online {
                "外接电源（无电池）".into()
            } else {
                "未接电源（无电池）".into()
            };
        }
        let battery = self
            .battery_percent
            .map(|p| format!("{p}%"))
            .unwrap_or_else(|| "?".into());
        let state = if self.ac_online {
            "外接电源"
        } else {
            "电池供电"
        };
        format!("{state} / 电池 {battery}")
    }
}

/// Number of logical processors via `GetSystemInfo`.
pub fn logical_cores() -> u32 {
    use windows::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
    let mut info = SYSTEM_INFO::default();
    unsafe { GetSystemInfo(&mut info) };
    info.dwNumberOfProcessors.max(1)
}

/// Total CPU utilization (0..=100) since the previous call, from `GetSystemTimes`.
///
/// Returns `None` on the very first call (no delta yet). The sampler is
/// process-wide, so the GUI's 1 s poll is the natural caller.
pub fn cpu_utilization_percent() -> Option<u32> {
    use std::sync::Mutex;
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::GetSystemTimes;

    #[derive(Default, Clone, Copy)]
    struct Prev {
        idle: u64,
        total: u64,
    }
    static PREV: Mutex<Option<Prev>> = Mutex::new(None);

    fn ft(f: &FILETIME) -> u64 {
        ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
    }

    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe {
        GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).ok()?;
    }
    let (idle, kernel, user) = (ft(&idle), ft(&kernel), ft(&user));
    // "Kernel" includes idle, so subtract it to get the busy-only kernel time.
    let busy = (kernel - idle) + user;
    let total = busy + idle;

    let mut guard = PREV.lock().ok()?;
    let prev = guard.take();
    let pct = match prev {
        None => None,
        Some(p) if total > p.total => {
            let dt = total - p.total;
            let di = idle - p.idle;
            Some((((dt - di.min(dt)) * 100) / dt) as u32)
        }
        Some(_) => Some(0),
    };
    *guard = Some(Prev { idle, total });
    pct
}

/// Physical core count, approximated from CPUID topology leaves.
pub fn physical_cores() -> u32 {
    #[cfg(target_arch = "x86_64")]
    {
        let leaf = std::arch::x86_64::__cpuid(0x0000_0001);
        let logical = ((leaf.ebx >> 16) & 0xFF) as u32;
        let leaf_b = std::arch::x86_64::__cpuid(0x0000_000B);
        let threads_per_core = if leaf_b.ebx != 0 {
            (leaf_b.ebx & 0xFFFF) as u32
        } else {
            1
        };
        if threads_per_core > 1 && logical >= threads_per_core {
            logical / threads_per_core
        } else {
            logical_cores() / 2
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        logical_cores()
    }
}

/// Reads the CPU's current effective frequency in MHz.
///
/// Windows does not expose an instantaneous clock; the reliable route is
/// `Win32_PerfFormattedData_Counters_ProcessorInformation`, whose
/// `PercentProcessorPerformance` expresses the achieved performance relative to
/// the nominal (base) clock. Multiplying by the base clock from
/// `Win32_Processor.MaxClockSpeed` yields the effective MHz, which is what tools
/// such as Task Manager display.
///
/// Returns `(current_mhz, percent_of_base)`; both `None` when the performance
/// counters are unavailable (they are disabled on some systems).
pub fn cpu_frequency_mhz() -> (Option<u32>, Option<u32>) {
    #[derive(Deserialize)]
    #[allow(non_snake_case)]
    struct PerfRow {
        Name: Option<String>,
        PercentProcessorPerformance: Option<u64>,
    }
    #[derive(Deserialize)]
    #[allow(non_snake_case)]
    struct ProcRow {
        MaxClockSpeed: Option<u32>,
    }

    let Ok(con) = wmi::WMIConnection::new() else {
        return (None, None);
    };

    let base_mhz = con
        .raw_query::<ProcRow>("SELECT MaxClockSpeed FROM Win32_Processor")
        .ok()
        .and_then(|mut rows| rows.pop())
        .and_then(|r| r.MaxClockSpeed)
        .filter(|&v| v > 0);

    let percent = con
        .raw_query::<PerfRow>(
            "SELECT Name, PercentProcessorPerformance \
             FROM Win32_PerfFormattedData_Counters_ProcessorInformation",
        )
        .ok()
        .and_then(|rows| {
            let total = rows
                .iter()
                .find(|r| r.Name.as_deref() == Some("_Total"))
                .and_then(|r| r.PercentProcessorPerformance);
            total.or_else(|| {
                rows.iter()
                    .find(|r| r.Name.as_deref().is_some_and(|n| !n.contains(',')))
                    .and_then(|r| r.PercentProcessorPerformance)
            })
        });

    match (base_mhz, percent) {
        (Some(base), Some(pct)) => {
            let current = (base as f64 * pct as f64 / 100.0).round() as u32;
            (Some(current), Some(pct as u32))
        }
        _ => (None, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A machine with no battery reports `BatteryFlag = 0x80` ("no system
    /// battery") and `BatteryLifePercent = 255` ("unknown"). That used to be
    /// mis-read as "on battery power", which sent the whole power-limit
    /// investigation down the wrong path. Lock the distinction down.
    #[test]
    fn no_battery_is_not_battery_power() {
        let status = PowerStatus {
            ac_online: true,
            battery_present: false,
            battery_percent: None,
            charging: false,
        };
        assert_eq!(status.summary(), "外接电源（无电池）");
        assert!(!status.summary().contains("电池供电"));
    }

    #[test]
    fn unplugged_without_battery_says_so() {
        let status = PowerStatus {
            ac_online: false,
            battery_present: false,
            battery_percent: None,
            charging: false,
        };
        assert_eq!(status.summary(), "未接电源（无电池）");
    }

    #[test]
    fn real_battery_still_reports_percentage() {
        let status = PowerStatus {
            ac_online: false,
            battery_present: true,
            battery_percent: Some(72),
            charging: false,
        };
        assert_eq!(status.summary(), "电池供电 / 电池 72%");
    }

    #[test]
    fn charging_battery_on_ac() {
        let status = PowerStatus {
            ac_online: true,
            battery_present: true,
            battery_percent: Some(40),
            charging: true,
        };
        assert_eq!(status.summary(), "外接电源 / 电池 40%");
    }
}
