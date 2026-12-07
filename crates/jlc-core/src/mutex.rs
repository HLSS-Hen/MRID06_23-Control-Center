//! Named kernel mutexes used to serialize access with other hardware tools.
//!
//! PawnIO modules document that callers should hold one of the well-known
//! `\BaseNamedObjects\...` mutexes while touching shared hardware, so that
//! LibreHardwareMonitor / HWiNFO / the vendor control center don't interleave
//! SMU transactions with ours. We follow the same convention:
//!
//! * `Access_PCI` — SMU mailbox / PCI config space / SMN
//! * `Access_EC`  — ACPI embedded controller mailbox (ports 0x62/0x66), as
//!   required by PawnIO's `LpcACPIEC` module. This is the same mutant the
//!   Windows ACPI EC driver holds, so it also keeps us from interleaving with it.
//!
//! The mutexes are created on demand (a process that never used them still
//! works because we create-if-missing with `CreateMutexW`).

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};

use crate::error::{Error, Result};

pub const ACCESS_PCI: &str = r"Access_PCI";
pub const ACCESS_EC: &str = r"Access_EC";

/// RAII guard around a named mutex.
pub struct NamedMutex {
    handle: HANDLE,
    name: &'static str,
}

// The handle is a plain kernel handle; guard methods take &self and Windows
// mutexes are thread-affine only for ownership, which we track by holding the
// guard on one thread. Send is fine for moving a guard between threads only if
// the same thread releases it - we conservatively do not implement Send.
impl NamedMutex {
    /// Acquires (creating if needed) the named mutex, waiting up to `timeout_ms`.
    pub fn acquire(name: &'static str, timeout_ms: u32) -> Result<Self> {
        let wide = HSTRING::from(name);
        let handle = unsafe { CreateMutexW(None, false, PCWSTR(wide.as_ptr())) };
        let handle = match handle {
            Ok(h) => h,
            Err(e) => return Err(Error::win32("CreateMutexW", std::io::Error::from(e))),
        };
        let wait = unsafe { WaitForSingleObject(handle, timeout_ms) };
        match wait {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(NamedMutex { handle, name }),
            WAIT_TIMEOUT => {
                unsafe {
                    let _ = CloseHandle(handle);
                }
                Err(Error::Unsupported(format!(
                    "等待硬件互斥量 {name} 超时 ({timeout_ms} ms)，其他硬件工具可能正在占用"
                )))
            }
            other => {
                unsafe {
                    let _ = CloseHandle(handle);
                }
                Err(Error::Unsupported(format!(
                    "等待硬件互斥量 {name} 失败: {other:?}"
                )))
            }
        }
    }

    pub fn pci() -> Result<Self> {
        Self::acquire(ACCESS_PCI, 5000)
    }

    /// The ACPI EC mutant. The Windows EC driver holds it only for the duration
    /// of its own transactions, so a short wait is enough.
    pub fn ec() -> Result<Self> {
        Self::acquire(ACCESS_EC, 2000)
    }

    pub fn name(&self) -> &'static str {
        self.name
    }
}

impl Drop for NamedMutex {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.handle);
            let _ = CloseHandle(self.handle);
        }
    }
}
