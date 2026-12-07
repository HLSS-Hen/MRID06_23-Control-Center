//! PawnIO driver access.
//!
//! This is the *safe* replacement for the community build's `WinRing0x64.sys`.
//! WinRing0 exposes raw port I/O, MSR and physical memory access to any
//! user-mode process (CVE-2020-14979 / CVE-2020-14979 style abuse), while
//! PawnIO (https://pawnio.eu) only runs signed Pawn modules that are restricted
//! to a whitelist of hardware operations.
//!
//! We talk to the driver directly, exactly like LibreHardwareMonitor's
//! `LibreHardwareMonitor.PawnIo.PawnIo` class:
//!
//! * device path: `\\?\GLOBALROOT\Device\PawnIO`
//! * `IOCTL_PIO_LOAD_BINARY = CTL_CODE(41394, 0x821, METHOD_BUFFERED, FILE_ANY_ACCESS)`
//! * `IOCTL_PIO_EXECUTE_FN = CTL_CODE(41394, 0x841, METHOD_BUFFERED, FILE_ANY_ACCESS)`
//! * `IOCTL_PIO_VERSION    = CTL_CODE(41394, 0x861, METHOD_BUFFERED, FILE_ANY_ACCESS)`
//!
//! Every handle carries exactly one loaded module (`FsContext`), so we open one
//! handle per module. Modules must be signed by the PawnIO project; we embed the
//! official signed builds from `namazso/PawnIO.Modules` (LGPL-2.1-or-later).

use std::ffi::c_void;
use std::sync::Arc;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_CREATION_DISPOSITION, FILE_FLAGS_AND_ATTRIBUTES,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;

use crate::error::{ntstatus_message, win32_message, Error, Result};

/// `k_device_type` from PawnIO's `pawnio_um.h`.
const DEVICE_TYPE: u32 = 41394;
/// `IOCTL_PIO_LOAD_BINARY`
const IOCTL_LOAD_BINARY: u32 = DEVICE_TYPE << 16 | (0x821 << 2);
/// `IOCTL_PIO_EXECUTE_FN`
const IOCTL_EXECUTE_FN: u32 = DEVICE_TYPE << 16 | (0x841 << 2);
/// `IOCTL_PIO_VERSION`
const IOCTL_VERSION: u32 = DEVICE_TYPE << 16 | (0x861 << 2);

/// Size of the function-name prefix in the execute IOCTL input buffer.
const FN_NAME_LENGTH: usize = 32;

const DEVICE_PATH: &str = r"\\?\GLOBALROOT\Device\PawnIO";

/// Describes a PawnIO module blob that ships with this crate.
#[derive(Debug, Clone, Copy)]
pub struct ModuleBlob {
    pub name: &'static str,
    pub data: &'static [u8],
}

macro_rules! module {
    ($name:literal) => {
        ModuleBlob {
            name: $name,
            data: include_bytes!(concat!("../../../modules/", $name, ".bin")),
        }
    };
}

/// `RyzenSMU` — SMU mailbox (MP1/RSMU) commands and PM-table reads.
pub const RYZEN_SMU: ModuleBlob = module!("RyzenSMU");
/// `AMDFamily17` — MSR and SMN (SMU indirect) access on AMD Zen.
pub const AMD_FAMILY17: ModuleBlob = module!("AMDFamily17");
/// `LpcACPIEC` — byte access to the ACPI embedded-controller mailbox
/// (ports 0x62/0x66 only). Used for the battery charge threshold.
pub const LPC_ACPIEC: ModuleBlob = module!("LpcACPIEC");

/// A loaded PawnIO module handle. Dropping the value closes the device handle,
/// which unloads the module from the driver.
pub struct PawnIo {
    handle: HANDLE,
    name: String,
}

// A PawnIO handle is just a kernel handle; sharing it between threads is safe as
// long as access is serialized (the driver serializes ioctls internally, but we
// still guard through `&self` calls that take no mutable state).
unsafe impl Send for PawnIo {}
unsafe impl Sync for PawnIo {}

impl std::fmt::Debug for PawnIo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PawnIo")
            .field("module", &self.name)
            .finish()
    }
}

impl PawnIo {
    /// Opens the PawnIO device and loads `blob` into it.
    pub fn load(blob: ModuleBlob) -> Result<Self> {
        let handle = open_device()?;
        let mut this = PawnIo {
            handle,
            name: blob.name.to_string(),
        };
        this.load_blob(blob.data)?;
        // The version is informational; not fatal when unavailable.
        let _ = this.driver_version();
        Ok(this)
    }

    /// Loads a module through an already-open handle.
    fn load_blob(&mut self, blob: &[u8]) -> Result<()> {
        let mut dummy: u32 = 0;
        let ok = unsafe {
            DeviceIoControl(
                self.handle,
                IOCTL_LOAD_BINARY,
                Some(blob.as_ptr() as *const c_void),
                blob.len() as u32,
                None,
                0,
                Some(&mut dummy),
                None,
            )
        };
        if ok.is_err() {
            let code = last_error();
            return Err(match code {
                5 => Error::AccessDenied(code),
                _ => Error::ModuleLoad {
                    module: self.name.clone(),
                    status: win32_message(code),
                },
            });
        }
        Ok(())
    }

    /// Queries `IOCTL_PIO_VERSION`.
    pub fn driver_version(&self) -> Result<u32> {
        let mut out = [0u8; 4];
        let mut ret: u32 = 0;
        let ok = unsafe {
            DeviceIoControl(
                self.handle,
                IOCTL_VERSION,
                Some(std::ptr::null()),
                0,
                Some(out.as_mut_ptr() as *mut c_void),
                out.len() as u32,
                Some(&mut ret),
                None,
            )
        };
        if ok.is_err() {
            return Err(Error::PawnIoUnavailable(win32_message(last_error())));
        }
        Ok(u32::from_le_bytes(out))
    }

    /// Executes `name` from the loaded module.
    ///
    /// `input` / `output` are arrays of 64-bit VM cells, matching PawnIO's
    /// `pawnio_execute` ABI. Returns the number of output cells written.
    pub fn execute(&self, name: &str, input: &[u64], output: &mut [u64]) -> Result<usize> {
        if name.len() >= FN_NAME_LENGTH {
            return Err(Error::PawnIoIoctl {
                module: self.name.clone(),
                function: name.to_string(),
                status: "ioctl 函数名超过 31 字节".into(),
            });
        }
        let mut in_buf = vec![0u8; FN_NAME_LENGTH + input.len() * 8];
        in_buf[..name.len()].copy_from_slice(name.as_bytes());
        for (i, v) in input.iter().enumerate() {
            in_buf[FN_NAME_LENGTH + i * 8..FN_NAME_LENGTH + (i + 1) * 8]
                .copy_from_slice(&v.to_le_bytes());
        }
        let mut out_buf = vec![0u8; output.len() * 8];
        let out_ptr = if out_buf.is_empty() {
            None
        } else {
            Some(out_buf.as_mut_ptr() as *mut c_void)
        };
        let mut ret: u32 = 0;
        let ok = unsafe {
            DeviceIoControl(
                self.handle,
                IOCTL_EXECUTE_FN,
                Some(in_buf.as_ptr() as *const c_void),
                in_buf.len() as u32,
                out_ptr,
                (output.len() * 8) as u32,
                Some(&mut ret),
                None,
            )
        };
        if ok.is_err() {
            let code = last_error();
            return Err(match code {
                5 => Error::AccessDenied(code),
                87 => Error::PawnIoIoctl {
                    module: self.name.clone(),
                    function: name.to_string(),
                    status: "STATUS_INVALID_PARAMETER (参数数量/长度与模块签名不符)".into(),
                },
                _ => Error::PawnIoIoctl {
                    module: self.name.clone(),
                    function: name.to_string(),
                    status: ntstatus_message(code),
                },
            });
        }
        let cells = (ret as usize) / 8;
        for i in 0..cells.min(output.len()) {
            let mut b = [0u8; 8];
            b.copy_from_slice(&out_buf[i * 8..(i + 1) * 8]);
            output[i] = u64::from_le_bytes(b);
        }
        Ok(cells)
    }

    /// Convenience wrapper for an ioctl that returns a single cell.
    pub fn execute1(&self, name: &str, input: &[u64]) -> Result<u64> {
        let mut out = [0u64; 1];
        self.execute(name, input, &mut out)?;
        Ok(out[0])
    }

    /// Runs an ioctl declared with `out_size == 0` (e.g. `LpcACPIEC.ioctl_pio_write`).
    /// The return value is the module's NTSTATUS.
    pub fn execute_noout(&self, name: &str, input: &[u64]) -> Result<()> {
        self.execute(name, input, &mut [])?;
        Ok(())
    }

    /// Convenience wrapper for an ioctl that returns `n` cells.
    pub fn execute_n(&self, name: &str, input: &[u64], n: usize) -> Result<Vec<u64>> {
        let mut out = vec![0u64; n];
        self.execute(name, input, &mut out)?;
        Ok(out)
    }
}

impl Drop for PawnIo {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

fn open_device() -> Result<HANDLE> {
    let path = windows::core::HSTRING::from(DEVICE_PATH);
    let handle = unsafe {
        CreateFileW(
            PCWSTR(path.as_ptr()),
            GENERIC_READ.0 | GENERIC_WRITE.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            FILE_CREATION_DISPOSITION(OPEN_EXISTING.0),
            FILE_FLAGS_AND_ATTRIBUTES(FILE_ATTRIBUTE_NORMAL.0),
            None,
        )
    };
    match handle {
        Ok(h) if !h.is_invalid() => Ok(h),
        _ => {
            let code = last_error();
            if code == 5 {
                Err(Error::AccessDenied(code))
            } else {
                Err(Error::PawnIoUnavailable(format!(
                    "打开 {} 失败: {}",
                    DEVICE_PATH,
                    win32_message(code)
                )))
            }
        }
    }
}

fn last_error() -> u32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32
}

/// A thread-safe, lazily initialized set of the modules jlc-core needs.
///
/// Modules are individually loaded on first use so that a missing/unsupported
/// module (e.g. `RyzenSMU` on an Intel board) doesn't prevent the others from
/// working.
#[derive(Default)]
pub struct PawnIoProvider {
    ryzen_smu: Option<Arc<PawnIo>>,
    amd_family17: Option<Arc<PawnIo>>,
    lpc_acpi_ec: Option<Arc<PawnIo>>,
}

impl PawnIoProvider {
    pub fn new() -> Self {
        Self::default()
    }

    fn get(slot: &mut Option<Arc<PawnIo>>, blob: ModuleBlob) -> Result<&Arc<PawnIo>> {
        if slot.is_none() {
            *slot = Some(Arc::new(PawnIo::load(blob)?));
        }
        Ok(slot.as_ref().unwrap())
    }

    pub fn ryzen_smu(&mut self) -> Result<Arc<PawnIo>> {
        Ok(Self::get(&mut self.ryzen_smu, RYZEN_SMU)?.clone())
    }

    pub fn amd_family17(&mut self) -> Result<Arc<PawnIo>> {
        Ok(Self::get(&mut self.amd_family17, AMD_FAMILY17)?.clone())
    }

    pub fn lpc_acpi_ec(&mut self) -> Result<Arc<PawnIo>> {
        Ok(Self::get(&mut self.lpc_acpi_ec, LPC_ACPIEC)?.clone())
    }
}

/// Checks whether the PawnIO driver/device is reachable (requires elevation to
/// succeed; a non-elevated process gets `ERROR_ACCESS_DENIED` on open).
pub fn probe() -> Result<u32> {
    let dev = PawnIo {
        handle: open_device()?,
        name: "probe".into(),
    };
    dev.driver_version()
}
