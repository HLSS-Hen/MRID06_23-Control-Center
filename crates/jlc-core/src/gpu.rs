//! NVIDIA GPU monitoring and tuning via NVML.
//!
//! The community build used three mechanisms for the discrete GPU:
//!
//! 1. `LibreHardwareMonitorLib` (which internally uses NVAPI/NVML) for sensors.
//! 2. `NvAPIWrapper` (`GPUApi.SetPerformanceStates20`) for core/memory offsets.
//! 3. `powershell nvidia-smi -lgc ...` for clock locking.
//!
//! `jlc-core` uses `nvml.dll` (installed with the NVIDIA driver) for everything:
//! it is a stable C ABI, requires no bundled DLL, and modern drivers expose both
//! `nvmlDeviceSetGpuLockedClocks` (the `nvidia-smi -lgc` equivalent) and
//! `nvmlDeviceSetClockOffsets` (the P-states offset equivalent).
//!
//! If a driver is too old to expose the offset API the call fails with a clear
//! [`Error::Unsupported`] instead of silently doing nothing.

use std::sync::Arc;

use libloading::{Library, Symbol};

use crate::error::{Error, Result};

const NVML_SUCCESS: i32 = 0;
const NVML_ERROR_NOT_SUPPORTED: i32 = 3;
const NVML_ERROR_INVALID_ARGUMENT: i32 = 2;
const NVML_ERROR_NO_PERMISSION: i32 = 4;

/// `NVML_CLOCK_GRAPHICS`
pub const CLOCK_GRAPHICS: u32 = 0;
/// `NVML_CLOCK_MEM`
pub const CLOCK_MEM: u32 = 2;

/// `NVML_TEMPERATURE_GPU`
const TEMPERATURE_GPU: u32 = 0;

/// `NVML_PSTATE_0`
const PSTATE_0: u32 = 0;

/// `nvmlMemory_t`
#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub struct MemoryInfo {
    pub total: u64,
    pub free: u64,
    pub used: u64,
}

/// `nvmlUtilization_t`
#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub struct Utilization {
    pub gpu: u32,
    pub memory: u32,
}

/// `nvmlClockOffset_v1_t`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct ClockOffsetV1 {
    version: u32,
    clock_type: u32,
    pstate: u32,
    clock_offset_mhz: i32,
    min_clock_offset_mhz: i32,
    max_clock_offset_mhz: i32,
}

/// `nvmlClockOffset_v1_t` without the min/max extension (early revision).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct ClockOffsetV0 {
    version: u32,
    clock_type: u32,
    pstate: u32,
    clock_offset_mhz: i32,
}

const CLOCK_OFFSET_VERSION_V1: u32 = 0x0100_0000 | std::mem::size_of::<ClockOffsetV1>() as u32;
const CLOCK_OFFSET_VERSION_V0: u32 = 0x0100_0000 | std::mem::size_of::<ClockOffsetV0>() as u32;

/// Snapshot of the discrete GPU.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct GpuSnapshot {
    pub name: String,
    pub temperature_c: Option<u32>,
    pub fan_percent: Option<u32>,
    pub fan_rpm: Option<u32>,
    pub core_clock_mhz: Option<u32>,
    pub memory_clock_mhz: Option<u32>,
    pub memory_used_mib: Option<u64>,
    pub memory_total_mib: Option<u64>,
    pub utilization_percent: Option<u32>,
    pub power_watts: Option<f64>,
}

type FnInit = unsafe extern "C" fn() -> i32;
type FnShutdown = unsafe extern "C" fn() -> i32;
type FnGetCount = unsafe extern "C" fn(*mut u32) -> i32;
type FnGetHandle = unsafe extern "C" fn(u32, *mut *mut std::ffi::c_void) -> i32;
type FnGetName = unsafe extern "C" fn(*mut std::ffi::c_void, *mut std::ffi::c_char, u32) -> i32;
type FnGetTemp = unsafe extern "C" fn(*mut std::ffi::c_void, u32, *mut u32) -> i32;
type FnGetFan = unsafe extern "C" fn(*mut std::ffi::c_void, *mut u32) -> i32;
type FnGetFanV2 = unsafe extern "C" fn(*mut std::ffi::c_void, u32, *mut u32) -> i32;
type FnGetFanRpm = unsafe extern "C" fn(*mut std::ffi::c_void, *mut u32) -> i32;
type FnGetClock = unsafe extern "C" fn(*mut std::ffi::c_void, u32, *mut u32) -> i32;
type FnGetMemory = unsafe extern "C" fn(*mut std::ffi::c_void, *mut MemoryInfo) -> i32;
type FnGetUtil = unsafe extern "C" fn(*mut std::ffi::c_void, *mut Utilization) -> i32;
type FnGetPower = unsafe extern "C" fn(*mut std::ffi::c_void, *mut u32) -> i32;
type FnSetGpuLock = unsafe extern "C" fn(*mut std::ffi::c_void, u32, u32) -> i32;
type FnResetGpuLock = unsafe extern "C" fn(*mut std::ffi::c_void) -> i32;
type FnSetMemLock = unsafe extern "C" fn(*mut std::ffi::c_void, u32, u32) -> i32;
type FnResetMemLock = unsafe extern "C" fn(*mut std::ffi::c_void) -> i32;
type FnGetClockOffsets = unsafe extern "C" fn(*mut std::ffi::c_void, *mut ClockOffsetV1) -> i32;
type FnSetClockOffsets = unsafe extern "C" fn(*mut std::ffi::c_void, *mut ClockOffsetV1) -> i32;

/// NVML runtime, initialized once and shared.
pub struct Nvml {
    _lib: Library,
    init: FnInit,
    shutdown: FnShutdown,
    get_count: FnGetCount,
    get_handle: FnGetHandle,
    get_name: FnGetName,
    get_temp: FnGetTemp,
    get_fan: FnGetFan,
    get_fan_v2: Option<FnGetFanV2>,
    get_fan_rpm: Option<FnGetFanRpm>,
    get_clock: FnGetClock,
    get_memory: FnGetMemory,
    get_util: FnGetUtil,
    get_power: FnGetPower,
    set_gpu_locked: FnSetGpuLock,
    reset_gpu_locked: FnResetGpuLock,
    set_mem_locked: FnSetMemLock,
    reset_mem_locked: FnResetMemLock,
    set_clock_offsets: Option<FnSetClockOffsets>,
    get_clock_offsets: Option<FnGetClockOffsets>,
}

impl std::fmt::Debug for Nvml {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Nvml").finish_non_exhaustive()
    }
}

impl Nvml {
    /// Loads `nvml.dll` and initializes NVML.
    pub fn load() -> Result<Self> {
        let lib = unsafe {
            Library::new("nvml.dll")
                .map_err(|e| Error::NvmlUnavailable(format!("加载 nvml.dll 失败: {e}")))?
        };
        unsafe fn sym<T>(lib: &Library, name: &str) -> Result<T> {
            // The library is kept alive by the caller, so the symbol lifetime is
            // bound to the Nvml struct; transmuting to a plain fn pointer keeps
            // the struct free of lifetimes.
            let sym: Symbol<T> = lib
                .get(name.as_bytes())
                .map_err(|e| Error::NvmlUnavailable(format!("nvml.dll 缺少导出 {name}: {e}")))?;
            Ok(std::mem::transmute_copy(&*sym))
        }
        unsafe {
            let this = Nvml {
                init: sym(&lib, "nvmlInit_v2").unwrap_or_else(|_| sym(&lib, "nvmlInit").unwrap()),
                shutdown: sym(&lib, "nvmlShutdown")?,
                get_count: sym(&lib, "nvmlDeviceGetCount_v2")
                    .or_else(|_| sym(&lib, "nvmlDeviceGetCount"))?,
                get_handle: sym(&lib, "nvmlDeviceGetHandleByIndex_v2")
                    .or_else(|_| sym(&lib, "nvmlDeviceGetHandleByIndex"))?,
                get_name: sym(&lib, "nvmlDeviceGetName")?,
                get_temp: sym(&lib, "nvmlDeviceGetTemperature")?,
                get_fan: sym(&lib, "nvmlDeviceGetFanSpeed")?,
                get_fan_v2: sym(&lib, "nvmlDeviceGetFanSpeed_v2").ok(),
                get_fan_rpm: sym(&lib, "nvmlDeviceGetFanSpeedRPM").ok(),
                get_clock: sym(&lib, "nvmlDeviceGetClockInfo")?,
                get_memory: sym(&lib, "nvmlDeviceGetMemoryInfo")?,
                get_util: sym(&lib, "nvmlDeviceGetUtilizationRates")?,
                get_power: sym(&lib, "nvmlDeviceGetPowerUsage")?,
                set_gpu_locked: sym(&lib, "nvmlDeviceSetGpuLockedClocks")?,
                reset_gpu_locked: sym(&lib, "nvmlDeviceResetGpuLockedClocks")?,
                set_mem_locked: sym(&lib, "nvmlDeviceSetMemoryLockedClocks")?,
                reset_mem_locked: sym(&lib, "nvmlDeviceResetMemoryLockedClocks")?,
                set_clock_offsets: sym(&lib, "nvmlDeviceSetClockOffsets").ok(),
                get_clock_offsets: sym(&lib, "nvmlDeviceGetClockOffsets").ok(),
                _lib: lib,
            };
            let status = (this.init)();
            if status != NVML_SUCCESS {
                return Err(Error::Nvml {
                    call: "nvmlInit",
                    status: nvml_status(status),
                });
            }
            Ok(this)
        }
    }

    fn first_device(&self) -> Result<*mut std::ffi::c_void> {
        let mut count = 0u32;
        let status = unsafe { (self.get_count)(&mut count) };
        if status != NVML_SUCCESS || count == 0 {
            return Err(Error::NvmlUnavailable("未检测到 NVIDIA GPU".into()));
        }
        let mut device: *mut std::ffi::c_void = std::ptr::null_mut();
        let status = unsafe { (self.get_handle)(0, &mut device) };
        if status != NVML_SUCCESS || device.is_null() {
            return Err(Error::Nvml {
                call: "nvmlDeviceGetHandleByIndex",
                status: nvml_status(status),
            });
        }
        Ok(device)
    }

    /// Reads a full GPU snapshot.
    pub fn snapshot(&self) -> Result<GpuSnapshot> {
        let dev = self.first_device()?;
        let mut snap = GpuSnapshot::default();

        let mut name = [0u8; 96];
        if unsafe { (self.get_name)(dev, name.as_mut_ptr() as *mut _, name.len() as u32) }
            == NVML_SUCCESS
        {
            let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
            snap.name = String::from_utf8_lossy(&name[..end]).to_string();
        }

        let mut value = 0u32;
        if unsafe { (self.get_temp)(dev, TEMPERATURE_GPU, &mut value) } == NVML_SUCCESS {
            snap.temperature_c = Some(value);
        }
        if let Some(fan) = self.get_fan_v2 {
            if unsafe { fan(dev, 0, &mut value) } == NVML_SUCCESS {
                snap.fan_percent = Some(value);
            }
        } else if unsafe { (self.get_fan)(dev, &mut value) } == NVML_SUCCESS {
            snap.fan_percent = Some(value);
        }
        if let Some(rpm) = self.get_fan_rpm {
            if unsafe { rpm(dev, &mut value) } == NVML_SUCCESS {
                snap.fan_rpm = Some(value);
            }
        }
        if unsafe { (self.get_clock)(dev, CLOCK_GRAPHICS, &mut value) } == NVML_SUCCESS {
            snap.core_clock_mhz = Some(value);
        }
        if unsafe { (self.get_clock)(dev, CLOCK_MEM, &mut value) } == NVML_SUCCESS {
            snap.memory_clock_mhz = Some(value);
        }
        let mut mem = MemoryInfo::default();
        if unsafe { (self.get_memory)(dev, &mut mem) } == NVML_SUCCESS {
            snap.memory_total_mib = Some(mem.total / (1024 * 1024));
            snap.memory_used_mib = Some(mem.used / (1024 * 1024));
        }
        let mut util = Utilization::default();
        if unsafe { (self.get_util)(dev, &mut util) } == NVML_SUCCESS {
            snap.utilization_percent = Some(util.gpu);
        }
        if unsafe { (self.get_power)(dev, &mut value) } == NVML_SUCCESS {
            snap.power_watts = Some(value as f64 / 1000.0);
        }
        Ok(snap)
    }

    /// Locks the graphics clock range (`nvidia-smi -lgc`).
    pub fn lock_graphics_clock(&self, min_mhz: u32, max_mhz: u32) -> Result<()> {
        let dev = self.first_device()?;
        let status = unsafe { (self.set_gpu_locked)(dev, min_mhz, max_mhz) };
        check(status, "nvmlDeviceSetGpuLockedClocks")
    }

    pub fn reset_graphics_clock(&self) -> Result<()> {
        let dev = self.first_device()?;
        let status = unsafe { (self.reset_gpu_locked)(dev) };
        check(status, "nvmlDeviceResetGpuLockedClocks")
    }

    /// Locks the memory clock range.
    pub fn lock_memory_clock(&self, min_mhz: u32, max_mhz: u32) -> Result<()> {
        let dev = self.first_device()?;
        let status = unsafe { (self.set_mem_locked)(dev, min_mhz, max_mhz) };
        check(status, "nvmlDeviceSetMemoryLockedClocks")
    }

    pub fn reset_memory_clock(&self) -> Result<()> {
        let dev = self.first_device()?;
        let status = unsafe { (self.reset_mem_locked)(dev) };
        check(status, "nvmlDeviceResetMemoryLockedClocks")
    }

    /// Applies core/memory clock offsets (MHz) through the NVML offset API.
    pub fn set_clock_offsets(&self, core_mhz: i32, mem_mhz: i32) -> Result<()> {
        let setter = self.set_clock_offsets.ok_or_else(|| {
            Error::Unsupported(
                "当前 NVIDIA 驱动未导出 nvmlDeviceSetClockOffsets，无法直接设置超频偏移；可使用 lock 命令锁定频率".into(),
            )
        })?;
        let dev = self.first_device()?;

        if core_mhz != 0 {
            let mut st = ClockOffsetV1 {
                version: CLOCK_OFFSET_VERSION_V1,
                clock_type: CLOCK_GRAPHICS,
                pstate: PSTATE_0,
                clock_offset_mhz: core_mhz,
                min_clock_offset_mhz: 0,
                max_clock_offset_mhz: 0,
            };
            let status = unsafe { setter(dev, &mut st) };
            if status == NVML_ERROR_INVALID_ARGUMENT {
                // Older drivers know the 16-byte revision only.
                let mut old = ClockOffsetV0 {
                    version: CLOCK_OFFSET_VERSION_V0,
                    clock_type: CLOCK_GRAPHICS,
                    pstate: PSTATE_0,
                    clock_offset_mhz: core_mhz,
                };
                let status = unsafe { setter(dev, &mut old as *mut _ as *mut ClockOffsetV1) };
                check(status, "nvmlDeviceSetClockOffsets(graphics)")?;
            } else {
                check(status, "nvmlDeviceSetClockOffsets(graphics)")?;
            }
        }

        if mem_mhz != 0 {
            let mut st = ClockOffsetV1 {
                version: CLOCK_OFFSET_VERSION_V1,
                clock_type: CLOCK_MEM,
                pstate: PSTATE_0,
                clock_offset_mhz: mem_mhz,
                min_clock_offset_mhz: 0,
                max_clock_offset_mhz: 0,
            };
            let status = unsafe { setter(dev, &mut st) };
            check(status, "nvmlDeviceSetClockOffsets(memory)")?;
        }
        Ok(())
    }

    /// Reads the current clock offsets, if the driver supports it.
    pub fn clock_offsets(&self) -> Result<(i32, i32)> {
        let getter = self.get_clock_offsets.ok_or_else(|| {
            Error::Unsupported("当前 NVIDIA 驱动未导出 nvmlDeviceGetClockOffsets".into())
        })?;
        let dev = self.first_device()?;
        let mut core = ClockOffsetV1 {
            version: CLOCK_OFFSET_VERSION_V1,
            clock_type: CLOCK_GRAPHICS,
            pstate: PSTATE_0,
            clock_offset_mhz: 0,
            min_clock_offset_mhz: 0,
            max_clock_offset_mhz: 0,
        };
        let status = unsafe { getter(dev, &mut core) };
        check(status, "nvmlDeviceGetClockOffsets(graphics)")?;
        let mut mem = ClockOffsetV1 {
            version: CLOCK_OFFSET_VERSION_V1,
            clock_type: CLOCK_MEM,
            pstate: PSTATE_0,
            clock_offset_mhz: 0,
            min_clock_offset_mhz: 0,
            max_clock_offset_mhz: 0,
        };
        let status = unsafe { getter(dev, &mut mem) };
        check(status, "nvmlDeviceGetClockOffsets(memory)")?;
        Ok((core.clock_offset_mhz, mem.clock_offset_mhz))
    }
}

impl Drop for Nvml {
    fn drop(&mut self) {
        unsafe {
            let _ = (self.shutdown)();
        }
    }
}

fn check(status: i32, call: &'static str) -> Result<()> {
    match status {
        NVML_SUCCESS => Ok(()),
        NVML_ERROR_NO_PERMISSION => Err(Error::AccessDenied(5)),
        NVML_ERROR_NOT_SUPPORTED => {
            Err(Error::Unsupported(format!("{call} 不被当前驱动/显卡支持")))
        }
        other => Err(Error::Nvml {
            call,
            status: nvml_status(other),
        }),
    }
}

fn nvml_status(status: i32) -> String {
    let text = match status {
        0 => "NVML_SUCCESS",
        1 => "NVML_ERROR_UNINITIALIZED",
        2 => "NVML_ERROR_INVALID_ARGUMENT",
        3 => "NVML_ERROR_NOT_SUPPORTED",
        4 => "NVML_ERROR_NO_PERMISSION",
        5 => "NVML_ERROR_ALREADY_INITIALIZED",
        6 => "NVML_ERROR_NOT_FOUND",
        7 => "NVML_ERROR_INSUFFICIENT_SIZE",
        8 => "NVML_ERROR_INSUFFICIENT_POWER",
        9 => "NVML_ERROR_DRIVER_NOT_LOADED",
        10 => "NVML_ERROR_TIMEOUT",
        11 => "NVML_ERROR_IRQ_ISSUE",
        12 => "NVML_ERROR_LIBRARY_NOT_FOUND",
        13 => "NVML_ERROR_FUNCTION_NOT_FOUND",
        999 => "NVML_ERROR_UNKNOWN",
        _ => return format!("NVML status {status}"),
    };
    text.to_string()
}

/// Convenience holder so callers can share one NVML instance.
pub type SharedNvml = Arc<Nvml>;
