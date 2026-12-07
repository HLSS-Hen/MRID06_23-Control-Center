//! Shared safety limits and the `--dry-run` gate.
//!
//! The community build allows a few values that are known to be risky on this
//! platform (e.g. a 58 -> 5800 RPM fan level with no sanity check, a "quiet
//! performance mode" that disables the GPU power limit, raw SMU writes through
//! WinRing0). `jlc-core` keeps the same feature set but clamps every write and
//! refuses obviously unsafe values.

use crate::error::{Error, Result};

/// Fan speed limits enforced for the vendor WMI fan table (`MaxFanSpeed`).
pub const WMI_FAN_LEVEL_MIN: u8 = 22;
pub const WMI_FAN_LEVEL_MAX: u8 = 58;

/// SMU PPT / STAPM limit range accepted by jlc-core (watts).
pub const SMU_PPT_MIN: u32 = 15;
pub const SMU_PPT_MAX: u32 = 200;

/// SMU Tctl limit range (degrees C).
pub const SMU_TCTL_MIN: u32 = 60;
pub const SMU_TCTL_MAX: u32 = 105;

/// Curve Optimizer magnitude range (undervolt steps).
pub const CO_MAX_MAGNITUDE: u32 = 50;

/// GPU core clock offset range (MHz), matching the community build's UI.
pub const GPU_CORE_OFFSET_MIN: i32 = -200;
pub const GPU_CORE_OFFSET_MAX: i32 = 250;
/// GPU memory clock offset range (MHz).
pub const GPU_MEM_OFFSET_MIN: i32 = -500;
pub const GPU_MEM_OFFSET_MAX: i32 = 1000;
/// GPU clock lock range (MHz). Zero is allowed: it means "no floor", which is
/// what NVML applies as the lowest supported clock.
pub const GPU_LOCK_MIN: u32 = 0;
pub const GPU_LOCK_MAX: u32 = 3000;
/// CPU frequency limit range (MHz).
pub const CPU_FREQ_MIN: u32 = 1500;
pub const CPU_FREQ_MAX: u32 = 5400;

fn check(what: &'static str, value: i64, min: i64, max: i64) -> Result<()> {
    if value < min || value > max {
        return Err(Error::OutOfRange {
            what,
            value,
            min,
            max,
        });
    }
    Ok(())
}

pub fn check_wmi_fan_level(level: u8) -> Result<u8> {
    check(
        "BIOS 风扇档位",
        level as i64,
        WMI_FAN_LEVEL_MIN as i64,
        WMI_FAN_LEVEL_MAX as i64,
    )?;
    Ok(level)
}

pub fn check_smu_ppt(watts: u32) -> Result<u32> {
    check(
        "SMU 功耗限制 (W)",
        watts as i64,
        SMU_PPT_MIN as i64,
        SMU_PPT_MAX as i64,
    )?;
    Ok(watts)
}

pub fn check_smu_tctl(celsius: u32) -> Result<u32> {
    check(
        "SMU Tctl 温度限制 (°C)",
        celsius as i64,
        SMU_TCTL_MIN as i64,
        SMU_TCTL_MAX as i64,
    )?;
    Ok(celsius)
}

/// Validates a signed Curve Optimizer offset (negative = undervolt).
pub fn check_co(offset: i32) -> Result<i32> {
    check(
        "Curve Optimizer 偏移",
        offset as i64,
        -(CO_MAX_MAGNITUDE as i64),
        CO_MAX_MAGNITUDE as i64,
    )?;
    Ok(offset)
}

pub fn check_gpu_core_offset(mhz: i32) -> Result<i32> {
    check(
        "GPU 核心超频 (MHz)",
        mhz as i64,
        GPU_CORE_OFFSET_MIN as i64,
        GPU_CORE_OFFSET_MAX as i64,
    )?;
    Ok(mhz)
}

pub fn check_gpu_mem_offset(mhz: i32) -> Result<i32> {
    check(
        "GPU 显存超频 (MHz)",
        mhz as i64,
        GPU_MEM_OFFSET_MIN as i64,
        GPU_MEM_OFFSET_MAX as i64,
    )?;
    Ok(mhz)
}

pub fn check_gpu_lock(mhz: u32) -> Result<u32> {
    check(
        "GPU 锁频 (MHz)",
        mhz as i64,
        GPU_LOCK_MIN as i64,
        GPU_LOCK_MAX as i64,
    )?;
    Ok(mhz)
}

pub fn check_cpu_freq(mhz: u32) -> Result<u32> {
    check(
        "CPU 频率上限 (MHz)",
        mhz as i64,
        CPU_FREQ_MIN as i64,
        CPU_FREQ_MAX as i64,
    )?;
    Ok(mhz)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_are_enforced() {
        // Curve Optimizer is signed: undervolt (negative) must be accepted.
        assert!(check_co(50).is_ok());
        assert!(check_co(-50).is_ok());
        assert!(check_co(0).is_ok());
        assert!(check_co(51).is_err());
        assert!(check_co(-51).is_err());
        assert!(check_gpu_core_offset(250).is_ok());
        assert!(check_gpu_core_offset(251).is_err());
    }
}
