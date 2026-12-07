//! `jlc-core` 鈥?hardware control core for the MECHREVO 铔熼緳 (JiaoLong) series,
//! a clean-room Rust re-implementation of the discontinued community build
//! ("第三方蛟龙游戏控制中心", JiaoLong7.3).
//!
//! # Why this crate exists
//!
//! The original vendor control center and its community modification are both
//! unmaintained. The community build additionally depends on a renamed copy of
//! **WinRing0 1.2.0.5** (`第三方蛟龙游戏控制中心.sys`, SHA1
//! `D25340AE8E92A6D29F599FEF426A2BC1B5217299`), a driver signed with a certificate
//! that expired in 2008 and which lets *any* user-mode process perform arbitrary
//! port I/O, MSR and physical memory access (the well-known WinRing0 abuse).
//!
//! This crate replaces that dependency with [PawnIO](https://pawnio.eu), a
//! Microsoft-signed driver that only executes Pawn modules signed by the PawnIO
//! project. All power/voltage operations are expressed through the official
//! signed modules (`RyzenSMU`, `AMDFamily17`), which restrict access to the exact
//! hardware windows each feature needs.
//!
//! # Layering
//!
//! ```text
//!  jlc-cli (clap)                jlc-gui (future)
//!      |                              |
//!      +------------- jlc-core -------+
//!                       |
//!   +---------+---------+---------+-----------+----------+
//!   |         |         |         |           |          |
//!  wmi      pawnio     smu       gpu        power    battery
//! (BIOS)   (modules)   (AMD)   (NVML/NVAPI) (ACPI/powercfg) (EC)
//! ```
//!
//! * [`wmi`] talks to the vendor ACPI-WMI interface
//!   (`root\WMI:MICommonInterface`, method `MiInterface`) 鈥?this is the same
//!   interface the vendor app uses for performance modes, fan tables, RGB,
//!   touchpad/Fn locks and GPU mux. It needs no driver.
//! * [`smu`] exposes AMD SMU tuning (PPT/STAPM/Tctl limits, Curve Optimizer)
//!   through PawnIO's `RyzenSMU` module.
//! * [`gpu`] talks to NVML/NVAPI for NVIDIA monitoring and overclocking.
//! * [`power`] wraps the Windows power APIs (`powrprof`) that the community
//!   build drove through `powercfg.exe`.
//! * [`battery`] drives the embedded-controller mailbox (ports 0x62/0x66) through
//!   PawnIO's `LpcACPIEC` module to set a native charge threshold.
//!
//! # Safety model
//!
//! * Every value that reaches firmware is clamped to the ranges the vendor
//!   firmware accepts (fan window, power limits, CO magnitude...).
//! * The [`safety`] module contains the shared limits and the `--dry-run` gate.
//! * Hardware access is serialized with the same named kernel mutexes
//!   LibreHardwareMonitor uses ([`mutex`]).

#![cfg_attr(not(windows), allow(unused))]

pub mod battery;
pub mod config;
pub mod device;
pub mod error;
pub mod fan;
pub mod gpu;
pub mod memory;
pub mod mutex;
pub mod pawnio;
pub mod power;
pub mod safety;
pub mod smu;
pub mod status;
pub mod wmi;

pub use error::{Error, Result};

/// Crate version, shown by `jiaolong --version`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The upstream community build version this re-implementation targets.
pub const TARGET_COMMUNITY_VERSION: &str = "0.3.10.0";

/// Human readable product name.
pub const PRODUCT: &str = "jiaolong-rs";

/// Re-launches the current executable with administrator rights via
/// `ShellExecuteW(..., "runas", ...)`.
///
/// The community build shipped an `invoker` manifest requiring elevation; we
/// instead elevate on demand so that read-only commands (`info`, `status`,
/// `config`) work from a normal shell.
pub fn elevate() -> Result<()> {
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        if is_elevated() {
            println!("当前已经是管理员。");
            return Ok(());
        }
        let exe = std::env::current_exe().map_err(|e| Error::win32("current_exe", e))?;
        let args: Vec<String> = std::env::args().skip(1).collect();
        let params = args
            .iter()
            .map(|a| {
                if a.contains(' ') {
                    format!("\"{a}\"")
                } else {
                    a.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        let verb = HSTRING::from("runas");
        let file = HSTRING::from(exe.to_string_lossy().to_string());
        let params_w = HSTRING::from(params);
        let result = unsafe {
            let params_ptr = windows::core::PCWSTR(params_w.as_ptr());
            ShellExecuteW(None, &verb, &file, params_ptr, None, SW_SHOWNORMAL)
        };
        if (result.0 as isize) <= 32 {
            return Err(Error::Unsupported(format!(
                "提权失败 (ShellExecuteW -> {})",
                result.0 as isize
            )));
        }
        println!("已请求管理员权限，请在新窗口确认 UAC。");
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Err(Error::Unsupported("仅支持 Windows".into()))
    }
}

/// Detects whether the current process has administrator rights.
pub fn is_elevated() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::Security::{
            GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
                return false;
            }
            let mut elevation = TOKEN_ELEVATION::default();
            let mut ret = 0u32;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                Some(&mut elevation as *mut _ as *mut std::ffi::c_void),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut ret,
            );
            let _ = windows::Win32::Foundation::CloseHandle(token);
            ok.is_ok() && elevation.TokenIsElevated != 0
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}
