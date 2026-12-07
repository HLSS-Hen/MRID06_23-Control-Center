//! Error types for `jlc-core`.
//!
//! All hardware access errors are surfaced as [`Error`]. Where an operation
//! requires elevated privileges the error is [`Error::NotElevated`] / [`Error::AccessDenied`]
//! so the CLI can print an actionable message instead of a raw Win32 code.

use std::fmt;

/// Result alias used across the crate.
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The PawnIO driver is not installed or its device could not be opened.
    #[error("PawnIO 驱动不可用: {0}（请确认已安装 PawnIO 2.x: https://pawnio.eu）")]
    PawnIoUnavailable(String),

    /// PawnIO refused access (almost always: process is not elevated).
    #[error("PawnIO 拒绝访问（GetLastError={0}）")]
    AccessDenied(u32),

    /// A PawnIO module rejected the ioctl or the VM returned an NTSTATUS error.
    #[error("PawnIO 模块 {module} 调用 {function} 失败: {status}")]
    PawnIoIoctl {
        module: String,
        function: String,
        status: String,
    },

    /// The module blob could not be loaded / signature verification failed.
    #[error("PawnIO 模块签名校验或加载失败 ({module}): {status}")]
    ModuleLoad { module: String, status: String },

    /// Vendor WMI interface (root\WMI:MICommonInterface) is missing or failed.
    #[error("厂商 WMI 接口不可用: {0}")]
    WmiUnavailable(String),

    /// WMI returned a result that does not match the protocol (short OutData etc.).
    #[error("厂商 WMI 协议错误: {0}")]
    WmiProtocol(String),

    /// Vendor ACPI/WMI method returned an error state.
    #[error("厂商 WMI 方法 {method} 失败: {status}")]
    WmiMethod { method: String, status: String },

    /// SMU mailbox command was rejected (unknown command / prerequisite / busy).
    #[error("SMU 命令 0x{cmd:02X} 被拒绝: {status}")]
    SmuRejected { cmd: u8, status: String },

    /// The SMU register address is outside the ranges PawnIO's module allows.
    #[error("SMU 寄存器地址 0x{addr:08X} 不在允许范围内")]
    SmuAddressNotAllowed { addr: u32 },

    /// Embedded-controller (battery threshold) failure. `transport` is true when
    /// the EC mailbox itself timed out / answered inconsistently, in which case
    /// the caller must stop touching the EC until the process restarts.
    #[error("{message}")]
    Ec { message: String, transport: bool },

    /// A feature is not supported on the detected platform/CPU family.
    #[error("当前平台不支持该功能: {0}")]
    Unsupported(String),

    /// NVML / NVIDIA driver not available.
    #[error("NVIDIA NVML 不可用: {0}")]
    NvmlUnavailable(String),

    /// NVML call failed with its own status code.
    #[error("NVML 调用 {call} 失败: {status}")]
    Nvml { call: &'static str, status: String },

    /// Win32 API failure.
    #[error("Windows API 调用 {api} 失败: {source}")]
    Win32 {
        api: &'static str,
        #[source]
        source: std::io::Error,
    },

    /// Configuration / file I/O.
    #[error("配置错误: {0}")]
    Config(String),

    /// Value out of the safety range enforced by jlc-core.
    #[error("{what} 超出允许范围: {value} (允许 {min}..={max})")]
    OutOfRange {
        what: &'static str,
        value: i64,
        min: i64,
        max: i64,
    },

    #[error("I/O 错误: {0}")]
    Io(#[from] std::io::Error),
}

impl Error {
    pub fn win32(api: &'static str, err: std::io::Error) -> Self {
        Error::Win32 { api, source: err }
    }

    /// True when re-running with elevated privileges is likely to fix the error.
    pub fn is_elevation_problem(&self) -> bool {
        match self {
            Error::AccessDenied(_) => true,
            Error::Win32 { source, .. } => source.raw_os_error() == Some(5),
            _ => false,
        }
    }

    /// True when an EC mailbox transaction failed at the transport level and the
    /// hardware state is uncertain; the caller must not issue further EC writes.
    pub fn is_ec_transport_failure(&self) -> bool {
        matches!(
            self,
            Error::Ec {
                transport: true,
                ..
            }
        )
    }
}

/// Formatting helper for raw Win32 error codes.
pub(crate) fn win32_message(code: u32) -> String {
    format!(
        "Win32 error {code}: {}",
        std::io::Error::from_raw_os_error(code as i32)
    )
}

/// Renders an NTSTATUS as a readable string. PawnIO returns NTSTATUS values
/// through `GetLastError()` after the win32 shim layer converts them, but the
/// raw value is also surfaced by some module paths, so handle both.
pub(crate) fn ntstatus_message(raw: u32) -> String {
    let text = match raw {
        0x0000_0000 => "STATUS_SUCCESS",
        0x8000_0000 => "STATUS_WAIT_0",
        0xC000_0001 => "STATUS_UNSUCCESSFUL",
        0xC000_0002 => "STATUS_NOT_IMPLEMENTED",
        0xC000_0003 => "STATUS_INVALID_INFO_CLASS",
        0xC000_0004 => "STATUS_INFO_LENGTH_MISMATCH",
        0xC000_0008 => "STATUS_INVALID_PARAMETER",
        0xC000_000D => "STATUS_INVALID_DEVICE_REQUEST",
        0xC000_0010 => "STATUS_DEVICE_NOT_READY",
        0xC000_0011 => "STATUS_INVALID_DEVICE_STATE",
        0xC000_0022 => "STATUS_ACCESS_DENIED",
        0xC000_0023 => "STATUS_BUFFER_TOO_SMALL",
        0xC000_0024 => "STATUS_OBJECT_NAME_INVALID",
        0xC000_0033 => "STATUS_OBJECT_NAME_NOT_FOUND",
        0xC000_0034 => "STATUS_OBJECT_NAME_COLLISION",
        0xC000_009A => "STATUS_DEVICE_BUSY",
        0xC000_00A0 => "STATUS_IO_TIMEOUT",
        0xC000_00A2 => "STATUS_INSUFFICIENT_RESOURCES",
        0xC000_00BB => "STATUS_NOT_SUPPORTED",
        0xC000_0120 => "STATUS_COMMITMENT_LIMIT",
        0xC000_0143 => "STATUS_ALREADY_INITIALIZED",
        0xC000_0225 => "STATUS_INTERNAL_ERROR",
        0xC000_0226 => "STATUS_NOT_FOUND",
        0xC000_0361 => "STATUS_PRIVILEGE_NOT_HELD",
        _ => return format!("NTSTATUS 0x{raw:08X}"),
    };
    text.to_string()
}

impl fmt::Display for ElevationHint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(
            "需要管理员权限。请以管理员身份运行终端后重试，或使用 `jiaolong elevate` 重新拉起。",
        )
    }
}

/// Marker type used to print a standard elevation hint.
pub struct ElevationHint;
