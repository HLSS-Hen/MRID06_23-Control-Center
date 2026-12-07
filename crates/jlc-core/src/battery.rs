//! Battery charge threshold through the embedded controller (EC) mailbox.
//!
//! This is the Rust port of the community "JiaoLong16Pro-Battery-threshold"
//! project (Python + WinRing0 + a C# bridge), reduced to a single layer that
//! talks to the EC through PawnIO's signed `LpcACPIEC` module instead of the
//! revoked WinRing0 driver.
//!
//! # Protocol
//!
//! The EC is driven through two I/O ports: `0x66` (status/command) and `0x62`
//! (data). Command `0x92` reads an XRAM byte, `0x93` writes one; addresses are
//! sent high byte first. Every byte waits for IBF to clear, reads additionally
//! wait for OBF to be set.
//!
//! # Safety rails (hardware facts, not style preferences)
//!
//! 1. **Cross-check before any write**: EC and `GetSystemPowerStatus` must agree
//!    on AC / state-of-charge / battery presence (SOC within 5 %).
//! 2. **Poison on failure**: a single timed-out or anomalous transaction marks
//!    the EC object unusable. No buffer flush, no retry, no cleanup command.
//! 3. **Global mutex** `\BaseNamedObjects\Access_EC` — the same mutant the
//!    Windows ACPI EC driver holds, as required by `LpcACPIEC`.
//! 4. **Mailbox order**: parameters → sub-command → trigger **last**; then poll
//!    `0x8150` back to zero and verify `0x8152 == 0x55`.
//!
//! Native threshold (mode `0x48`) is the main path: once enabled the EC firmware
//! keeps the hysteresis on its own and the process may exit.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::device::PowerStatus;
use crate::error::{Error, Result};
use crate::pawnio::{PawnIo, PawnIoProvider};

// ---------------------------------------------------------------------------
// Ports / registers
// ---------------------------------------------------------------------------

pub const STATUS_PORT: u8 = 0x66;
pub const DATA_PORT: u8 = 0x62;
pub const CMD_READ_XRAM: u8 = 0x92;
pub const CMD_WRITE_XRAM: u8 = 0x93;

/// Status register bits: bit0 = OBF (output buffer full), bit1 = IBF (input
/// buffer full), bit5 = SCI pending.
const OBF: u8 = 0x01;
const IBF: u8 = 0x02;

/// XRAM addresses that have been analysed. Anything outside is refused.
pub const READ_ADDRESSES: [u16; 20] = [
    0x8150, 0x8151, 0x8152, 0x8153, 0x8154, 0x8370, 0x837C, 0x837D, 0x8394, 0x8395, 0x83A0, 0x83A1,
    0x83A2, 0x83C0, 0x8410, 0x8411, 0x8412, 0x8413, 0x8460, 0x847C,
];

// Mailbox / policy registers.
const MAILBOX_CMD: u16 = 0x8150;
const MAILBOX_SUB: u16 = 0x8151;
const MAILBOX_RESULT: u16 = 0x8152;
const MAILBOX_HIGH: u16 = 0x8153;
const MAILBOX_LOW: u16 = 0x8154;
const MODE: u16 = 0x83C0;

const SUB_STOP: u8 = 0x0E;
const SUB_RESUME: u8 = 0x0F;
const SUB_NATIVE_ENABLE: u8 = 0x0D;
const TRIGGER: u8 = 0x10;
const RESULT_OK: u8 = 0x55;

pub const NATIVE_MODE: u8 = 0x48;
pub const NATIVE_STATE: u8 = 0x32;
/// State-machine values valid under the normal policy.
pub const NORMAL_STATES: [u8; 8] = [0x01, 0x02, 0x04, 0x05, 0x10, 0x11, 0x12, 0x20];

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

#[derive(Debug, thiserror::Error)]
pub enum EcError {
    #[error("I/O 错误: {0}")]
    Io(String),
    #[error("超时: {0}")]
    Timeout(&'static str),
    #[error("EC 忙或 SCI 待处理 (0x{0:02X})")]
    Busy(u8),
    #[error("上一次事务失败，EC 对象已 poisoned，禁止继续 I/O")]
    Poisoned,
    #[error("已拒绝: {0}")]
    Rejected(String),
    #[error("本机没有电池，电池养护不可用")]
    NoBattery,
}

// ---------------------------------------------------------------------------
// Port abstraction
// ---------------------------------------------------------------------------

/// Byte-level port access. Production: [`PawnIoEc`]; tests: a scripted mock.
pub trait PortIo {
    fn inb(&mut self, port: u8) -> std::result::Result<u8, EcError>;
    fn outb(&mut self, port: u8, value: u8) -> std::result::Result<(), EcError>;
}

// ---------------------------------------------------------------------------
// Snapshot
// ---------------------------------------------------------------------------

/// One full XRAM read. Field names match the upstream Python `snapshot()` JSON
/// so the two implementations can be diffed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub version: [u8; 4],
    pub soc: u8,
    pub ac: bool,
    pub battery_present: bool,
    pub charging: bool,
    pub discharging: bool,
    pub mode: u8,
    pub state: u8,
    pub mailbox_command: u8,
    pub mailbox_result: u8,
    pub requested_current_zero: bool,
    pub native_substate: u8,
    pub native_high: u8,
    pub native_low: u8,
    pub mailbox_high: u8,
    pub mailbox_low: u8,
    pub raw: BTreeMap<String, String>,
}

impl Snapshot {
    pub fn raw_u8(&self, address: u16) -> u8 {
        u8::from_str_radix(
            self.raw
                .get(&format!("{address:04X}"))
                .map(String::as_str)
                .unwrap_or("00"),
            16,
        )
        .unwrap_or(0)
    }

    pub fn version_text(&self) -> String {
        format!(
            "{:02X}.{:02X}.{:02X}.{:02X}",
            self.version[0], self.version[1], self.version[2], self.version[3]
        )
    }
}

// ---------------------------------------------------------------------------
// EC transaction layer
// ---------------------------------------------------------------------------

pub struct Ec<P: PortIo> {
    ports: P,
    timeout: Duration,
    poisoned: bool,
}

impl<P: PortIo> Ec<P> {
    pub fn new(ports: P) -> Self {
        Self {
            ports,
            timeout: Duration::from_millis(250),
            poisoned: false,
        }
    }

    pub fn is_poisoned(&self) -> bool {
        self.poisoned
    }

    /// Lets the caller seal the object after a logical failure (read-back mismatch).
    pub fn poison(&mut self) {
        self.poisoned = true;
    }

    #[cfg(test)]
    pub fn into_ports(self) -> P {
        self.ports
    }

    fn wait_bits(&mut self, mask: u8, expected: u8) -> std::result::Result<(), EcError> {
        let deadline = Instant::now() + self.timeout;
        loop {
            let status = self.ports.inb(STATUS_PORT)?;
            if status == 0xFF {
                return Err(EcError::Io("EC 状态为 0xFF：控制器/传输不可用".into()));
            }
            if status & mask == expected {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(EcError::Timeout("EC 端口超时，事务状态不确定"));
            }
            std::thread::sleep(Duration::from_micros(500));
        }
    }

    fn transact_inner(
        &mut self,
        command: u8,
        data: &[u8],
        output: bool,
    ) -> std::result::Result<u8, EcError> {
        // Look at the status first so we never swallow another client's output
        // or a pending SCI.
        let status = self.ports.inb(STATUS_PORT)?;
        if status == 0xFF || status & 0x23 != 0 {
            return Err(EcError::Busy(status));
        }
        self.ports.outb(STATUS_PORT, command)?;
        for &byte in data {
            self.wait_bits(IBF, 0)?;
            self.ports.outb(DATA_PORT, byte)?;
            self.wait_bits(IBF, 0)?;
        }
        if output {
            self.wait_bits(OBF, OBF)?;
            return self.ports.inb(DATA_PORT);
        }
        // 0x93 has no response byte; the effect is only confirmed by reading back.
        Ok(0)
    }

    /// The single entry point for every low-level transaction: on error the
    /// object is poisoned. Never flushes buffers, never retries.
    pub fn transact(
        &mut self,
        command: u8,
        data: &[u8],
        output: bool,
    ) -> std::result::Result<u8, EcError> {
        if self.poisoned {
            return Err(EcError::Poisoned);
        }
        match self.transact_inner(command, data, output) {
            Ok(value) => Ok(value),
            Err(error) => {
                self.poisoned = true;
                Err(error)
            }
        }
    }

    pub fn read_xram(&mut self, address: u16) -> std::result::Result<u8, EcError> {
        if !READ_ADDRESSES.contains(&address) {
            return Err(EcError::Rejected(format!(
                "读地址 0x{address:04X} 不在已分析范围"
            )));
        }
        self.transact(CMD_READ_XRAM, &[(address >> 8) as u8, address as u8], true)
    }

    /// Raw write. Business whitelisting is the caller's job (see [`mailbox_write`]).
    pub fn write_xram(&mut self, address: u16, value: u8) -> std::result::Result<(), EcError> {
        self.transact(
            CMD_WRITE_XRAM,
            &[(address >> 8) as u8, address as u8, value],
            false,
        )?;
        Ok(())
    }

    pub fn snapshot(&mut self) -> std::result::Result<Snapshot, EcError> {
        let mut values = BTreeMap::<u16, u8>::new();
        for &address in READ_ADDRESSES.iter() {
            let value = self.read_xram(address)?;
            values.insert(address, value);
        }
        let get = |address: u16| values.get(&address).copied().unwrap_or(0);
        let flags = get(0x8460);
        Ok(Snapshot {
            version: [get(0x8410), get(0x8411), get(0x8412), get(0x8413)],
            soc: get(0x847C),
            ac: flags & 0x01 != 0,
            battery_present: flags & 0x02 != 0,
            charging: flags & 0x04 != 0,
            discharging: flags & 0x08 != 0,
            mode: get(0x83C0),
            state: get(0x8370),
            mailbox_command: get(0x8150),
            mailbox_result: get(0x8152),
            requested_current_zero: get(0x837C) == 0 && get(0x837D) == 0,
            native_substate: get(0x83A0),
            native_high: get(0x83A1),
            native_low: get(0x83A2),
            mailbox_high: get(0x8153),
            mailbox_low: get(0x8154),
            raw: values
                .iter()
                .map(|(a, v)| (format!("{a:04X}"), format!("{v:02X}")))
                .collect(),
        })
    }
}

// ---------------------------------------------------------------------------
// PawnIO transport
// ---------------------------------------------------------------------------

/// [`PortIo`] backed by PawnIO's `LpcACPIEC` module.
///
/// The module only permits ports 0x62/0x66 (the EC mailbox) and expects the
/// caller to hold the `\BaseNamedObjects\Access_EC` mutant, which
/// [`crate::mutex`] acquires for us.
pub struct PawnIoEc {
    module: Arc<PawnIo>,
    /// Held for the lifetime of the transport so the Windows ACPI EC driver
    /// and this process never interleave mailbox transactions.
    _ec_guard: crate::mutex::NamedMutex,
}

impl PawnIoEc {
    pub fn open(provider: &mut PawnIoProvider) -> Result<Self> {
        let module = provider.lpc_acpi_ec()?;
        let guard = crate::mutex::NamedMutex::ec()?;
        Ok(Self {
            module,
            _ec_guard: guard,
        })
    }
}

impl PortIo for PawnIoEc {
    fn inb(&mut self, port: u8) -> std::result::Result<u8, EcError> {
        if port != STATUS_PORT && port != DATA_PORT {
            return Err(EcError::Rejected(format!(
                "端口 0x{port:02X} 超出本机型范围"
            )));
        }
        // `ioctl_pio_read` is declared (1 in, 1 out): out[0] is the byte. A
        // non-success NTSTATUS from the module surfaces as a failed IOCTL, which
        // `execute1` already turns into `Error::PawnIoIoctl`.
        self.module
            .execute1("ioctl_pio_read", &[port as u64])
            .map(|v| v as u8)
            .map_err(|e| EcError::Io(format!("PawnIO 读端口 0x{port:02X}: {e}")))
    }

    fn outb(&mut self, port: u8, value: u8) -> std::result::Result<(), EcError> {
        if port != STATUS_PORT && port != DATA_PORT {
            return Err(EcError::Rejected(format!(
                "端口 0x{port:02X} 超出本机型范围"
            )));
        }
        // `ioctl_pio_write` is declared (2 in, 0 out).
        self.module
            .execute_noout("ioctl_pio_write", &[port as u64, value as u64])
            .map_err(|e| EcError::Io(format!("PawnIO 写端口 0x{port:02X}: {e}")))
    }
}

// ---------------------------------------------------------------------------
// Native threshold policy
// ---------------------------------------------------------------------------

fn reject(message: impl Into<String>) -> EcError {
    EcError::Rejected(message.into())
}

/// Hysteresis: stop at `>= high`, resume strictly below `low`, keep state in between.
pub fn hysteresis(soc: u8, stopped: bool, low: u8, high: u8) -> std::result::Result<bool, EcError> {
    if soc > 100 || low == 0 || low >= high || high > 100 {
        return Err(reject("SOC 或阈值非法"));
    }
    Ok(if soc >= high {
        true
    } else if soc < low {
        false
    } else {
        stopped
    })
}

/// Pre-write cross-check, equivalent to upstream `validate()` + `NativeEC.validate()`.
pub fn validate(
    snapshot: &Snapshot,
    os: &PowerStatus,
    require_ac: bool,
    allowed_modes: &[u8],
) -> std::result::Result<(), EcError> {
    if !allowed_modes.contains(&snapshot.mode) {
        return Err(reject(format!(
            "当前 EC 模式 0x{:02X} 未知/不受支持，拒绝写入",
            snapshot.mode
        )));
    }
    if snapshot.mailbox_command != 0 {
        return Err(reject("固件邮箱忙，拒绝写入"));
    }
    if !snapshot.battery_present || !os.battery_present {
        return Err(EcError::NoBattery);
    }
    let Some(soc) = os.battery_percent else {
        return Err(reject("电量读数未知，拒绝写入"));
    };
    if snapshot.soc > 100 {
        return Err(reject("EC 电量读数非法，拒绝写入"));
    }
    if snapshot.ac != os.ac_online || snapshot.soc.abs_diff(soc) > 5 {
        return Err(reject("EC 与 Windows 读数不一致，拒绝写入"));
    }
    if require_ac && !snapshot.ac {
        return Err(reject("该命令需要接着电源"));
    }
    Ok(())
}

/// Mailbox write whitelist. Any other address/value is refused.
pub fn mailbox_write<P: PortIo>(
    ec: &mut Ec<P>,
    address: u16,
    value: u8,
) -> std::result::Result<(), EcError> {
    let allowed = match address {
        MAILBOX_SUB => matches!(value, SUB_STOP | SUB_RESUME | SUB_NATIVE_ENABLE),
        MAILBOX_CMD => value == TRIGGER,
        MAILBOX_HIGH | MAILBOX_LOW => (1..=100).contains(&value),
        _ => false,
    };
    if !allowed {
        return Err(reject(format!(
            "邮箱写 0x{address:04X} <- 0x{value:02X} 不在白名单"
        )));
    }
    ec.write_xram(address, value)
}

fn check_mailbox<P: PortIo>(ec: &mut Ec<P>, expected_mode: u8) -> std::result::Result<(), EcError> {
    if ec.read_xram(MAILBOX_CMD)? != 0 || ec.read_xram(MODE)? != expected_mode {
        return Err(reject("提交前 mailbox/mode 发生变化，未发送触发命令"));
    }
    Ok(())
}

fn finish_command<P: PortIo>(
    ec: &mut Ec<P>,
    expected_mode: u8,
) -> std::result::Result<Snapshot, EcError> {
    let deadline = Instant::now() + Duration::from_secs(3);
    while ec.read_xram(MAILBOX_CMD)? != 0 {
        if Instant::now() >= deadline {
            ec.poison();
            return Err(EcError::Timeout("邮箱超时，不重试、不发送清理命令"));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if ec.read_xram(MAILBOX_RESULT)? != RESULT_OK || ec.read_xram(MODE)? != expected_mode {
        ec.poison();
        return Err(reject("邮箱结果/模式不匹配，当前状态不确定，先 inspect"));
    }
    ec.snapshot()
}

fn native_state_clean(snapshot: &Snapshot) -> bool {
    snapshot.native_substate == 0 && snapshot.raw_u8(0x8395) & 0x07 == 0
}

fn normal_policy_active(snapshot: &Snapshot) -> bool {
    snapshot.mode == 0 && NORMAL_STATES.contains(&snapshot.state) && snapshot.raw_u8(0x8394) == 0
}

fn state_detail(snapshot: &Snapshot) -> String {
    format!(
        "mode={:02X}, state={:02X}, 83A0={:02X}, 8394={}, 8395={}",
        snapshot.mode,
        snapshot.state,
        snapshot.native_substate,
        snapshot.raw_u8(0x8394),
        snapshot.raw_u8(0x8395)
    )
}

fn os_status() -> std::result::Result<PowerStatus, EcError> {
    PowerStatus::read().map_err(|e| EcError::Io(format!("GetSystemPowerStatus: {e}")))
}

fn wait_normal<P: PortIo>(
    ec: &mut Ec<P>,
    require_clean: bool,
) -> std::result::Result<Snapshot, EcError> {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let snapshot = ec.snapshot()?;
        validate(&snapshot, &os_status()?, false, &[0, 2, NATIVE_MODE])?;
        if normal_policy_active(&snapshot) && (!require_clean || native_state_clean(&snapshot)) {
            return Ok(snapshot);
        }
        if Instant::now() >= deadline {
            let what = if require_clean {
                "干净的原生初始化状态"
            } else {
                "正常策略状态"
            };
            return Err(reject(format!(
                "未能在 8s 内确认{what} ({})；未发送原生启用命令",
                state_detail(&snapshot)
            )));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// The firmware's init branch may discharge on its own above the threshold, so
/// by default SOC must be strictly below `high` before we enable.
fn guard_start<P: PortIo>(
    ec: &mut Ec<P>,
    high: u8,
    allow_initial_discharge: bool,
) -> std::result::Result<(), EcError> {
    let snapshot = ec.snapshot()?;
    let os = os_status()?;
    validate(&snapshot, &os, true, &[0, 2, NATIVE_MODE])?;
    if !allow_initial_discharge && snapshot.soc.max(os.battery_percent.unwrap_or(0)) >= high {
        return Err(reject(format!(
            "原生初始化可能在上限以上触发放电；默认要求 SOC < {high}，未发送启用触发"
        )));
    }
    Ok(())
}

/// Clears a leftover native state with the vendor's own resume sequence.
fn prepare_native_state<P: PortIo>(
    ec: &mut Ec<P>,
    snapshot: &Snapshot,
) -> std::result::Result<Snapshot, EcError> {
    if native_state_clean(snapshot) {
        return Ok(snapshot.clone());
    }
    if !normal_policy_active(snapshot) || !(0..=3).contains(&snapshot.native_substate) {
        return Err(reject(format!(
            "无法识别的原生残留状态 ({})；未发送任何准备命令",
            state_detail(snapshot)
        )));
    }

    check_mailbox(ec, 0)?;
    mailbox_write(ec, MAILBOX_SUB, SUB_STOP)?;
    check_mailbox(ec, 0)?;
    mailbox_write(ec, MAILBOX_CMD, TRIGGER)?;
    finish_command(ec, 2)?;

    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let stopped = ec.snapshot()?;
        validate(&stopped, &os_status()?, true, &[0, 2, NATIVE_MODE])?;
        if stopped.mode == 2
            && stopped.state == 0x31
            && stopped.raw_u8(0x8394) == 0x22
            && stopped.requested_current_zero
        {
            break;
        }
        if Instant::now() >= deadline {
            return Err(reject(format!(
                "未能确认准备用的停止态 ({})；未发送恢复或原生启用，请先 inspect 再手动 disable",
                state_detail(&stopped)
            )));
        }
        std::thread::sleep(Duration::from_millis(250));
    }

    check_mailbox(ec, 2)?;
    mailbox_write(ec, MAILBOX_SUB, SUB_RESUME)?;
    check_mailbox(ec, 2)?;
    mailbox_write(ec, MAILBOX_CMD, TRIGGER)?;
    finish_command(ec, 0)?;
    wait_normal(ec, true)
}

pub fn disable_native<P: PortIo>(ec: &mut Ec<P>) -> std::result::Result<Snapshot, EcError> {
    let before = ec.snapshot()?;
    validate(&before, &os_status()?, false, &[0, 2, NATIVE_MODE])?;
    if before.mode != 0 {
        check_mailbox(ec, before.mode)?;
        mailbox_write(ec, MAILBOX_SUB, SUB_RESUME)?;
        mailbox_write(ec, MAILBOX_CMD, TRIGGER)?;
        finish_command(ec, 0)?;
    }
    wait_normal(ec, false)
}

/// Enables the native threshold. On success the process may exit: the EC keeps
/// the hysteresis on its own.
pub fn enable_native<P: PortIo>(
    ec: &mut Ec<P>,
    low: u8,
    high: u8,
    allow_initial_discharge: bool,
) -> std::result::Result<Snapshot, EcError> {
    if low == 0 || low >= high || high > 100 {
        return Err(reject("要求 0 < low < high <= 100"));
    }
    let mut before = ec.snapshot()?;
    validate(&before, &os_status()?, true, &[0, 2, NATIVE_MODE])?;

    // Already active with the same thresholds: reuse, don't reset the firmware.
    if before.mode == NATIVE_MODE
        && before.state == NATIVE_STATE
        && matches!(before.native_substate, 2 | 3)
        && (before.native_low, before.native_high) == (low, high)
    {
        return Ok(before);
    }

    guard_start(ec, high, allow_initial_discharge)?;

    if before.mode != 0 {
        before = disable_native(ec)?;
    } else {
        before = wait_normal(ec, false)?;
    }
    guard_start(ec, high, allow_initial_discharge)?;
    prepare_native_state(ec, &before)?;
    guard_start(ec, high, allow_initial_discharge)?;

    // Parameters first, sub-command next, trigger last.
    check_mailbox(ec, 0)?;
    mailbox_write(ec, MAILBOX_HIGH, high)?;
    check_mailbox(ec, 0)?;
    mailbox_write(ec, MAILBOX_LOW, low)?;
    check_mailbox(ec, 0)?;
    if ec.read_xram(MAILBOX_HIGH)? != high || ec.read_xram(MAILBOX_LOW)? != low {
        ec.poison();
        return Err(reject("原生阈值参数回读不一致，未发送启用触发"));
    }

    mailbox_write(ec, MAILBOX_SUB, SUB_NATIVE_ENABLE)?;

    // Re-check SOC once the parameters are in place so init never discharges.
    guard_start(ec, high, allow_initial_discharge)?;
    check_mailbox(ec, 0)?;
    mailbox_write(ec, MAILBOX_CMD, TRIGGER)?;

    let after = finish_command(ec, NATIVE_MODE)?;
    if (after.native_high, after.native_low) != (high, low) {
        ec.poison();
        return Err(reject("原生阈值回读不一致，先 inspect 再考虑 disable"));
    }
    Ok(after)
}

// ---------------------------------------------------------------------------
// High-level API used by the GUI / CLI
// ---------------------------------------------------------------------------

impl From<EcError> for Error {
    fn from(e: EcError) -> Self {
        let transport = matches!(
            e,
            EcError::Timeout(_) | EcError::Io(_) | EcError::Busy(_) | EcError::Poisoned
        );
        Error::Ec {
            message: e.to_string(),
            transport,
        }
    }
}

/// What the UI needs to render the battery card.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BatteryStatus {
    /// A battery is installed. When false every threshold operation is refused.
    pub battery_present: bool,
    pub ac_online: bool,
    pub soc_percent: Option<u8>,
    pub charging: bool,
    /// Threshold currently enforced by the EC (`native_high`), if any.
    pub charge_limit_percent: Option<u8>,
    pub native_active: bool,
    pub ec_version: Option<String>,
    /// Why the charge limit is unavailable, in one short sentence.
    pub unavailable_reason: Option<String>,
}

/// Reads the EC snapshot and distils it into a UI status. Never writes.
pub fn status() -> BatteryStatus {
    let os = match PowerStatus::read() {
        Ok(s) => s,
        Err(e) => {
            return BatteryStatus {
                unavailable_reason: Some(format!("电源状态不可读: {e}")),
                ..BatteryStatus::default()
            }
        }
    };
    if !os.battery_present {
        return BatteryStatus {
            battery_present: false,
            ac_online: os.ac_online,
            unavailable_reason: Some("本机没有电池".into()),
            ..BatteryStatus::default()
        };
    }
    let mut provider = PawnIoProvider::new();
    let snapshot = match PawnIoEc::open(&mut provider).and_then(|p| {
        let mut ec = Ec::new(p);
        ec.snapshot().map_err(Error::from)
    }) {
        Ok(s) => s,
        Err(e) => {
            return BatteryStatus {
                battery_present: true,
                ac_online: os.ac_online,
                soc_percent: os.battery_percent,
                charging: os.charging,
                unavailable_reason: Some(format!("EC 不可读: {e}")),
                ..BatteryStatus::default()
            }
        }
    };
    BatteryStatus {
        battery_present: true,
        ac_online: os.ac_online,
        soc_percent: os.battery_percent.or(Some(snapshot.soc)),
        charging: os.charging,
        charge_limit_percent: if snapshot.mode == NATIVE_MODE {
            Some(snapshot.native_high)
        } else {
            None
        },
        native_active: snapshot.mode == NATIVE_MODE,
        ec_version: Some(snapshot.version_text()),
        unavailable_reason: None,
    }
}

/// Sets the charge ceiling (`high`). `low` is derived as `high - 5` clamped to
/// `>= 50`, which matches the vendor GUI's single-slider behaviour.
pub fn set_charge_limit(percent: u8) -> Result<String> {
    if !(50..=100).contains(&percent) {
        return Err(Error::Unsupported("充电上限必须在 50..=100 之间".into()));
    }
    let os = PowerStatus::read()?;
    if !os.battery_present {
        return Err(Error::Unsupported("本机没有电池，电池养护不可用".into()));
    }
    let mut provider = PawnIoProvider::new();
    let ports = PawnIoEc::open(&mut provider)?;
    let mut ec = Ec::new(ports);
    let low = percent.saturating_sub(5).max(50).min(percent - 1);
    let after = enable_native(&mut ec, low, percent, false).map_err(Error::from)?;
    Ok(format!(
        "充电上限 = {}%（恢复阈值 {}%）",
        after.native_high, after.native_low
    ))
}

/// Removes the threshold and returns charging control to the normal policy.
pub fn clear_charge_limit() -> Result<String> {
    let os = PowerStatus::read()?;
    if !os.battery_present {
        return Err(Error::Unsupported("本机没有电池，电池养护不可用".into()));
    }
    let mut provider = PawnIoProvider::new();
    let ports = PawnIoEc::open(&mut provider)?;
    let mut ec = Ec::new(ports);
    disable_native(&mut ec).map_err(Error::from)?;
    Ok("已恢复默认充电策略".into())
}

/// Process-wide latch: once a battery write fails for a hardware reason the
/// GUI keeps refusing until restart, mirroring the upstream "poisoned" rule
/// at the application level.
static POISON_LATCH: Mutex<bool> = Mutex::new(false);

pub fn mark_poisoned() {
    if let Ok(mut p) = POISON_LATCH.lock() {
        *p = true;
    }
}

pub fn is_poisoned() -> bool {
    *POISON_LATCH.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// Scripted fake EC: pops `inb` values in order and records every `outb`.
    struct MockPort {
        reads: VecDeque<u8>,
        writes: Vec<(u8, u8)>,
    }

    impl MockPort {
        fn new(reads: &[u8]) -> Self {
            Self {
                reads: reads.iter().copied().collect(),
                writes: Vec::new(),
            }
        }
    }

    impl PortIo for MockPort {
        fn inb(&mut self, _port: u8) -> std::result::Result<u8, EcError> {
            self.reads
                .pop_front()
                .ok_or_else(|| EcError::Io("mock 读取耗尽".into()))
        }
        fn outb(&mut self, port: u8, value: u8) -> std::result::Result<(), EcError> {
            self.writes.push((port, value));
            Ok(())
        }
    }

    #[test]
    fn read_xram_emits_expected_byte_sequence() {
        // status, IBF waits ×4, OBF wait, data byte
        let mut ec = Ec::new(MockPort::new(&[0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x55]));
        assert_eq!(ec.read_xram(0x847C).unwrap(), 0x55);
        let writes = ec.into_ports().writes;
        assert_eq!(writes, vec![(0x66, 0x92), (0x62, 0x84), (0x62, 0x7C)]);
    }

    #[test]
    fn failure_poisons_the_object_and_blocks_further_io() {
        let mut ec = Ec::new(MockPort::new(&[0xFF]));
        assert!(matches!(ec.read_xram(0x847C), Err(EcError::Busy(0xFF))));
        assert!(ec.is_poisoned());
        assert!(matches!(ec.read_xram(0x847C), Err(EcError::Poisoned)));
    }

    #[test]
    fn address_whitelist_is_enforced_without_poisoning() {
        let mut ec = Ec::new(MockPort::new(&[0x00, 0x00, 0x00, 0x00, 0x01, 0x55]));
        assert!(matches!(ec.read_xram(0x8000), Err(EcError::Rejected(_))));
        assert!(!ec.is_poisoned());
    }

    #[test]
    fn mailbox_whitelist_rejects_unknown_values() {
        let mut ec = Ec::new(MockPort::new(&[]));
        assert!(matches!(
            mailbox_write(&mut ec, MAILBOX_SUB, 0x99),
            Err(EcError::Rejected(_))
        ));
        assert!(matches!(
            mailbox_write(&mut ec, MAILBOX_CMD, 0x11),
            Err(EcError::Rejected(_))
        ));
        assert!(matches!(
            mailbox_write(&mut ec, MAILBOX_HIGH, 0),
            Err(EcError::Rejected(_))
        ));
        assert!(
            !ec.is_poisoned(),
            "whitelist refusals must not poison the transport"
        );
        // An allowed value passes the whitelist and reaches the (empty) mock,
        // which fails for a transport reason — never with `Rejected`.
        assert!(matches!(
            mailbox_write(&mut ec, MAILBOX_HIGH, 80),
            Err(EcError::Io(_)) | Err(EcError::Busy(_))
        ));
    }

    #[test]
    fn hysteresis_strictly_below_resumes_and_inclusive_high_stops() {
        assert!(
            hysteresis(80, false, 60, 80).unwrap(),
            "reaching the ceiling stops"
        );
        assert!(hysteresis(85, false, 60, 80).unwrap());
        assert!(
            !hysteresis(59, true, 60, 80).unwrap(),
            "strictly below resumes"
        );
        assert!(
            hysteresis(60, true, 60, 80).unwrap(),
            "equal keeps the stopped state"
        );
        assert!(hysteresis(70, true, 60, 80).unwrap());
        assert!(!hysteresis(70, false, 60, 80).unwrap());
    }

    #[test]
    fn invalid_thresholds_are_rejected() {
        assert!(hysteresis(50, false, 80, 60).is_err());
        assert!(hysteresis(101, false, 60, 80).is_err());
        assert!(hysteresis(50, false, 0, 80).is_err());
    }

    #[test]
    fn validate_refuses_without_a_battery() {
        let snap = Snapshot {
            version: [0; 4],
            soc: 50,
            ac: true,
            battery_present: false,
            charging: false,
            discharging: false,
            mode: 0,
            state: 0x01,
            mailbox_command: 0,
            mailbox_result: 0,
            requested_current_zero: true,
            native_substate: 0,
            native_high: 0,
            native_low: 0,
            mailbox_high: 0,
            mailbox_low: 0,
            raw: BTreeMap::new(),
        };
        let os = PowerStatus {
            ac_online: true,
            battery_present: false,
            battery_percent: None,
            charging: false,
        };
        assert!(matches!(
            validate(&snap, &os, false, &[0]),
            Err(EcError::NoBattery)
        ));
    }
}
