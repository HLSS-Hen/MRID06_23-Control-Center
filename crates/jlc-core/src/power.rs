//! Windows power management knobs, replacing the community build's
//! `powershell powercfg ...` invocations with direct `powrprof.dll` calls.
//!
//! The community build shells out to `powercfg` for:
//!
//! * CPU frequency cap (`PROCFREQMAX`, `75b0ae3f-bce0-45a7-8c89-c9611c25e100`)
//! * processor performance boost mode (`be337238-0d82-4146-a960-4f3749d470c7`)
//! * core parking / thread scheduling (`0cc5b647-...`, `ea062031-...`)
//! * Windows power slider overlay schemes (`OVERLAY_SCHEME_*`)
//! * processor performance strategy (`36687f9e-...`)
//!
//! Every GUID below was taken verbatim from the decompiled community build
//! (`NVIDIA/NvTuning.cs`), so behaviour matches bit for bit while avoiding
//! process spawning and `powercfg.exe` quoting bugs.
//!
//! # Granularity: there is no per-core control here
//!
//! Every write in this module ends at `PowerWriteACValueIndex` /
//! `PowerWriteDCValueIndex`, whose signature is
//! `(RootPowerKey, SchemeGuid, SubGroup, Setting, NewValueIndex)` - a single
//! `DWORD` for the whole scheme. No call in the power-setting API takes a
//! processor or core index, so frequency capping and core parking always apply
//! to *every* core of the processor group at once.
//!
//! The only "per-X" dimension powrprof exposes is the **efficiency class**
//! (0/1/2), which exists for heterogeneous CPUs: `CPMINCORES1`,
//! `PROCFREQMAX1`, `PROCTHROTTLEMAX1` etc. are separate settings for class-1
//! cores. Windows assigns classes from ACPI CPPC information; on a
//! homogeneous Zen 4 part such as the 7940HX all 32 logical processors are
//! class 0, so the `*1`/`*2` settings exist but can never apply to anything.
//! See `docs/PROTOCOL.md` for the measured evidence.

use libloading::Library;
use windows::core::GUID;
use windows::Win32::Foundation::WIN32_ERROR;
use windows::Win32::System::Power::{
    PowerGetActiveScheme, PowerReadACValueIndex, PowerReadDCValueIndex, PowerSetActiveScheme,
    PowerWriteACValueIndex, PowerWriteDCValueIndex,
};

use crate::error::{Error, Result};

/// Processor power management subgroup.
pub const SUB_PROCESSOR: GUID = GUID::from_u128(0x5453_3251_82be_4824_96c1_47b6_0b74_0d00);
/// `PROCFREQMAX` - maximum processor frequency (MHz, 0 = unlimited).
pub const PROCFREQMAX: GUID = GUID::from_u128(0x75b0_ae3f_bce0_45a7_8c89_c961_1c25_e100);
/// `PERFBOOSTMODE` - processor performance boost mode.
pub const PERFBOOSTMODE: GUID = GUID::from_u128(0xbe33_7238_0d82_4146_a960_4f37_49d4_70c7);
/// `PROCTHROTTLEMAX` - maximum processor state (percent).
pub const PROCTHROTTLEMAX: GUID = GUID::from_u128(0xbc50_3e0d_38a9_4975_a2e7_e4b4_1f7f_3f5b);
/// `CPMINCORES` - core parking floor: the minimum share of physical cores that
/// must stay unparked, in percent (`powercfg -qh` unit: `%`).
pub const CPMINCORES: GUID = GUID::from_u128(0x0cc5_b647_c1df_4637_891a_dec3_5c31_8583);
/// `PROCTHROTTLEMIN` - minimum processor state (percent).
pub const PROCTHROTTLEMIN: GUID = GUID::from_u128(0x893d_e1a1_9b6a_4f6b_9587_91c4_9ae5_6b74);
/// "Processor performance strategy" (0..100), used as a power policy proxy.
pub const PERFSTRATEGY: GUID = GUID::from_u128(0x3668_7f9e_e3a5_4dbf_b1dc_15eb_381c_6863);
/// `CPMAXCORES` - core parking ceiling: the maximum share of physical cores
/// allowed to stay unparked, in percent.
///
/// The community build calls this GUID a "thread scheduling policy" and applies
/// the core limit there; that label is wrong. `powercfg -qh SCHEME_CURRENT
/// SUB_PROCESSOR` reports it as `处理器性能核心放置最大核心数量` / `CPMAXCORES`
/// with unit `%`. Writing a percentage here is the only way powrprof lets you
/// *cap* concurrency - `CPMINCORES` alone can never limit anything, it only
/// guarantees a floor.
pub const CPMAXCORES: GUID = GUID::from_u128(0xea06_2031_0e34_4ff1_9b6d_eb10_5933_4028);

/// "Balanced" overlay (the Windows default; `powercfg /overlaysetactive
/// overlay_scheme_none`).
pub const OVERLAY_NONE: GUID = GUID::from_u128(0x0000_0000_0000_0000_0000_0000_0000_0000);
/// "Best efficiency" overlay.
pub const OVERLAY_BEST_POWER: GUID = GUID::from_u128(0x961c_c777_2547_4f9d_8174_7d86_181b_8a7a);
/// "Best performance" overlay.
pub const OVERLAY_BEST_PERF: GUID = GUID::from_u128(0xded5_74b5_45a0_4f42_8737_4634_5c09_c238);

/// High-level "power mode" the user can pick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerMode {
    BestEfficiency,
    Balanced,
    BestPerformance,
}

impl PowerMode {
    pub fn overlay(self) -> GUID {
        match self {
            PowerMode::BestEfficiency => OVERLAY_BEST_POWER,
            PowerMode::Balanced => OVERLAY_NONE,
            PowerMode::BestPerformance => OVERLAY_BEST_PERF,
        }
    }

    /// Maps an overlay GUID to a slider position (unknown → Balanced).
    pub fn classify(guid: GUID) -> Self {
        if guid == OVERLAY_BEST_POWER {
            PowerMode::BestEfficiency
        } else if guid == OVERLAY_BEST_PERF {
            PowerMode::BestPerformance
        } else {
            PowerMode::Balanced
        }
    }

    /// Maps a registry GUID string (with or without braces) to a slider position.
    pub fn from_overlay_str(text: &str) -> Self {
        let t = text
            .trim()
            .trim_matches('{')
            .trim_matches('}')
            .replace('-', "")
            .to_ascii_lowercase();
        if t == "961cc77725474f9d81747d86181b8a7a" {
            PowerMode::BestEfficiency
        } else if t == "ded574b545a04f42873746345c09c238" {
            PowerMode::BestPerformance
        } else {
            PowerMode::Balanced
        }
    }
}

fn last_error(api: &'static str) -> Error {
    Error::win32(api, std::io::Error::last_os_error())
}

fn active_scheme() -> Result<GUID> {
    let mut ptr: *mut GUID = std::ptr::null_mut();
    let status = unsafe { PowerGetActiveScheme(None, &mut ptr) };
    if status != WIN32_ERROR(0) || ptr.is_null() {
        return Err(last_error("PowerGetActiveScheme"));
    }
    Ok(unsafe { *ptr })
}

fn write_ac_dc(subgroup: GUID, setting: GUID, value: u32) -> Result<()> {
    let scheme = active_scheme()?;
    let ac =
        unsafe { PowerWriteACValueIndex(None, &scheme, Some(&subgroup), Some(&setting), value) };
    if ac != WIN32_ERROR(0) {
        return Err(last_error("PowerWriteACValueIndex"));
    }
    let dc =
        unsafe { PowerWriteDCValueIndex(None, &scheme, Some(&subgroup), Some(&setting), value) };
    if dc != 0 {
        return Err(last_error("PowerWriteDCValueIndex"));
    }
    let _ = unsafe { PowerSetActiveScheme(None, Some(&scheme)) };
    Ok(())
}

fn read_ac_dc(subgroup: GUID, setting: GUID) -> Result<(u32, u32)> {
    let scheme = active_scheme()?;
    let mut ac = 0u32;
    let mut dc = 0u32;
    let st = unsafe {
        PowerReadACValueIndex(
            None,
            Some(&scheme),
            Some(&subgroup),
            Some(&setting),
            &mut ac,
        )
    };
    let st2 = unsafe {
        PowerReadDCValueIndex(
            None,
            Some(&scheme),
            Some(&subgroup),
            Some(&setting),
            &mut dc,
        )
    };
    if st != WIN32_ERROR(0) && st2 != 0 {
        return Err(last_error("PowerReadACValueIndex"));
    }
    Ok((ac, dc))
}

type FnSetActiveOverlayScheme = unsafe extern "system" fn(GUID) -> u32;

fn set_overlay(guid: GUID) -> Result<()> {
    // `PowerSetActiveOverlayScheme` is missing from the windows-rs
    // `Win32::System::Power` bindings, so resolve it from powrprof.dll directly.
    unsafe {
        let lib = Library::new("powrprof.dll")
            .map_err(|e| Error::Unsupported(format!("加载 powrprof.dll 失败: {e}")))?;
        let func: libloading::Symbol<FnSetActiveOverlayScheme> =
            lib.get(b"PowerSetActiveOverlayScheme\0").map_err(|e| {
                Error::Unsupported(format!(
                    "当前 Windows 不提供 PowerSetActiveOverlayScheme: {e}"
                ))
            })?;
        let status = func(guid);
        if status != 0 {
            return Err(Error::Unsupported(format!(
                "PowerSetActiveOverlayScheme 失败 (0x{status:X})"
            )));
        }
        drop(lib);
    }
    Ok(())
}

/// Sets the Windows 11 power mode slider.
pub fn set_power_mode(mode: PowerMode) -> Result<()> {
    set_overlay(mode.overlay())
}

/// Reads the Windows 11 power mode slider.
///
/// Tries `PowerGetActiveOverlayScheme` first; some Windows builds do not export
/// it, in which case the active overlay is read from the registry values that
/// powercfg itself maintains (`ActiveOverlayAcPowerScheme` /
/// `ActiveOverlayDcPowerScheme` under
/// `HKLM\SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes`).
pub fn active_power_mode() -> Result<PowerMode> {
    if let Ok(mode) = active_power_mode_api() {
        return Ok(mode);
    }
    active_power_mode_registry()
}

fn active_power_mode_api() -> Result<PowerMode> {
    type FnGetActiveOverlay = unsafe extern "system" fn(*mut GUID) -> u32;
    unsafe {
        let lib = Library::new("powrprof.dll")
            .map_err(|e| Error::Unsupported(format!("加载 powrprof.dll 失败: {e}")))?;
        let func: libloading::Symbol<FnGetActiveOverlay> = lib
            .get(b"PowerGetActiveOverlayScheme\0")
            .map_err(|e| Error::Unsupported(format!("PowerGetActiveOverlayScheme 缺失: {e}")))?;
        let mut guid = GUID::from_u128(0);
        let status = func(&mut guid);
        drop(lib);
        if status != 0 {
            return Err(Error::Unsupported(format!(
                "PowerGetActiveOverlayScheme 失败 (0x{status:X})"
            )));
        }
        Ok(PowerMode::classify(guid))
    }
}

fn active_power_mode_registry() -> Result<PowerMode> {
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ,
        REG_VALUE_TYPE,
    };

    // Match on AC first (most machines are plugged in); fall back to DC.
    const KEY: &str = "SYSTEM\\CurrentControlSet\\Control\\Power\\User\\PowerSchemes";
    const VALUES: [&str; 2] = ["ActiveOverlayAcPowerScheme", "ActiveOverlayDcPowerScheme"];

    let key_wide: Vec<u16> = KEY.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let mut key = HKEY::default();
        let status = RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            windows::core::PCWSTR(key_wide.as_ptr()),
            None,
            KEY_READ,
            &mut key,
        );
        if status != WIN32_ERROR(0) {
            return Err(Error::win32(
                "RegOpenKeyExW(PowerSchemes)",
                std::io::Error::from_raw_os_error(status.0 as i32),
            ));
        }

        let mut chosen: Option<String> = None;
        for name in VALUES {
            let name_wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            let mut buf = [0u8; 128];
            let mut len = buf.len() as u32;
            let mut kind = REG_VALUE_TYPE::default();
            let st = RegQueryValueExW(
                key,
                windows::core::PCWSTR(name_wide.as_ptr()),
                None,
                Some(&mut kind),
                Some(buf.as_mut_ptr()),
                Some(&mut len),
            );
            if st == WIN32_ERROR(0) && kind == REG_SZ && len >= 2 {
                let wide: Vec<u16> = buf[..len as usize]
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .take_while(|&c| c != 0)
                    .collect();
                let text = String::from_utf16_lossy(&wide);
                let is_none = text
                    .trim()
                    .trim_matches('{')
                    .trim_matches('}')
                    .trim_matches('0')
                    .trim_matches('-')
                    .is_empty();
                if !is_none {
                    chosen = Some(text);
                    break;
                }
                // An all-zero AC overlay means "balanced" only if DC agrees;
                // remember it as a provisional answer.
                chosen.get_or_insert(text);
            }
        }
        let _ = RegCloseKey(key);

        let Some(text) = chosen else {
            return Ok(PowerMode::Balanced);
        };
        Ok(PowerMode::from_overlay_str(&text))
    }
}

/// Sets the maximum processor frequency (`PROCFREQMAX`, MHz, 0 = unlimited).
pub fn set_max_cpu_freq(mhz: u32) -> Result<()> {
    write_ac_dc(SUB_PROCESSOR, PROCFREQMAX, mhz)
}

/// Reads the maximum processor frequency (MHz, 0 = unlimited).
pub fn max_cpu_freq() -> Result<u32> {
    Ok(read_ac_dc(SUB_PROCESSOR, PROCFREQMAX)?.1)
}

/// Enables/disables processor performance boost (`PERFBOOSTMODE`).
pub fn set_boost_mode(enabled: bool) -> Result<()> {
    write_ac_dc(SUB_PROCESSOR, PERFBOOSTMODE, if enabled { 2 } else { 0 })
}

pub fn boost_mode() -> Result<u32> {
    Ok(read_ac_dc(SUB_PROCESSOR, PERFBOOSTMODE)?.1)
}

/// Sets the maximum processor state percentage (`PROCTHROTTLEMAX`).
pub fn set_max_processor_state(percent: u32) -> Result<()> {
    write_ac_dc(SUB_PROCESSOR, PROCTHROTTLEMAX, percent.min(100))
}

/// Caps how many physical cores may stay unparked, using the community build's
/// encoding: `percent = (physical - active) / physical * 100`, written to
/// `CPMINCORES` (floor) and `CPMAXCORES` (ceiling).
///
/// Writing the same percentage to both turns parking into a *pin*: at most
/// `active` cores may stay unparked, and at least `active` must stay unparked.
///
/// Three things this deliberately does **not** claim:
///
/// * It is parking, not power gating - a parked core still exists, so Windows
///   keeps enumerating every logical processor (32 here). The visible processor
///   count can therefore never confirm or deny the write; see
///   [`active_cores_visible`].
/// * It names no specific cores: the parking engine decides which cores idle
///   (per core - both SMT siblings park together). powrprof has no core index
///   parameter at all, so nothing here can pin a workload to core 3.
/// * Whether the parking engine honours the percentage on an AMD CPPC part is
///   not observable from user mode. The write succeeds and reads back; the
///   actual parking state exposes no documented API.
pub fn set_active_cores(active_cores: u32, physical_cores: u32) -> Result<()> {
    let active = active_cores.max(1).min(physical_cores) as f64;
    let physical = physical_cores.max(1) as f64;
    let percent = ((physical - active) / physical * 100.0).round() as u32;
    write_ac_dc(SUB_PROCESSOR, CPMINCORES, percent)?;
    write_ac_dc(SUB_PROCESSOR, CPMAXCORES, percent)?;
    Ok(())
}

/// Reads back the configured parking floor (`CPMINCORES`) as a core count.
///
/// This is the stored setting, not proof that the parking engine enforces it.
pub fn active_cores(physical_cores: u32) -> Result<u32> {
    let (_, percent) = read_ac_dc(SUB_PROCESSOR, CPMINCORES)?;
    if percent >= 100 {
        return Ok(physical_cores);
    }
    let active = (physical_cores as f64 * (100.0 - percent as f64) / 100.0).round() as u32;
    Ok(active.clamp(1, physical_cores.max(1)))
}

/// Physical-core count the operating system currently exposes.
///
/// This detects cores that were really *removed* - a BIOS downcore setting or
/// the boot-time `bcdedit /numproc` limit - not parked ones. Parking only idles
/// a core; Windows keeps enumerating it as schedulable, so this value cannot
/// change as a result of [`set_active_cores`] and must not be used as its
/// success criterion (an earlier version of this tool did exactly that and
/// reported a working write as "firmware refused").
pub fn active_cores_visible(physical_cores: u32) -> u32 {
    let logical = crate::device::logical_cores().max(1);
    // Fall back to assuming two threads per core when SMT probing is ambiguous.
    let threads = (logical / physical_cores.max(1)).max(1);
    (logical / threads).max(1)
}

/// Raw `CPMINCORES` floor percentage, for diagnostics.
pub fn core_parking_percent() -> Result<u32> {
    Ok(read_ac_dc(SUB_PROCESSOR, CPMINCORES)?.1)
}

/// Restores the Windows default: parking disabled (`CPMINCORES` and
/// `CPMAXCORES` both 100%).
pub fn restore_active_cores() -> Result<()> {
    write_ac_dc(SUB_PROCESSOR, CPMINCORES, 100)?;
    write_ac_dc(SUB_PROCESSOR, CPMAXCORES, 100)?;
    Ok(())
}

/// Applies the "performance strategy" value (0..100).
pub fn set_performance_strategy(percent: u32) -> Result<()> {
    write_ac_dc(SUB_PROCESSOR, PERFSTRATEGY, percent.min(100))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guids_are_stable() {
        assert_eq!(PROCFREQMAX.data1, 0x75b0ae3f);
        assert_eq!(PERFBOOSTMODE.data1, 0xbe337238);
    }

    /// `ea062031-...` is core-parking *max*, not a scheduling policy; getting
    /// this wrong silently turns a core cap into a no-op.
    #[test]
    fn cp_max_cores_is_not_cp_min_cores() {
        assert_eq!(CPMAXCORES.data1, 0xea062031);
        assert_eq!(CPMINCORES.data1, 0x0cc5b647);
        assert_ne!(CPMAXCORES, CPMINCORES);
    }
}
