//! Vendor ACPI-WMI interface (`root\WMI: MICommonInterface`).
//!
//! Both the original vendor control center and the community build talk to the
//! BIOS through an Insyde "MI" ACPI-WMI interface exposed at
//! `ACPI\PNP0C14\MIFS_0`. No kernel driver is involved 鈥?this is the *safe*
//! half of the vendor protocol and works unmodified on this platform.
//!
//! # Wire format (reverse engineered from `BLD.WMIOperation.WMIMethodServices`)
//!
//! `MiInterface` takes a fixed 32-byte `InData` and returns a 32-byte `OutData`:
//!
//! ```text
//! InData[0]  = 0
//! InData[1]  = 0xFA (get) | 0xFB (set)
//! InData[2]  = 0
//! InData[3]  = method id (see WmiMethod)
//! InData[4..]= payload
//! ```
//!
//! The vendor app reads results as:
//!
//! * `OutData[4]`                鈥?single byte (modes, switches)
//! * `OutData[4] | OutData[5]<<8` 鈥?u16 (CPU/GPU fan RPM)
//! * `OutData[4..7]`             鈥?RGB triple
//!
//! # Access
//!
//! `root\WMI` ACPI instances are only readable by administrators, so every call
//! requires an elevated process. That matches the vendor app, whose manifest
//! requests `requireAdministrator`.

use std::collections::HashMap;

use serde::Deserialize;
use wmi::{Variant, WMIConnection};

use crate::error::{Error, Result};

/// Namespace that hosts the vendor WMI interface.
pub const NAMESPACE: &str = "ROOT\\WMI";
/// WMI class implementing the MI interface.
pub const CLASS: &str = "MICommonInterface";
/// ACPI instance path of the laptop's MI device.
pub const INSTANCE_PATH: &str = "MICommonInterface.InstanceName='ACPI\\PNP0C14\\MIFS_0'";
/// WMI method name.
pub const METHOD: &str = "MiInterface";

/// Method selector written to `InData[1]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Get = 0xFA,
    Set = 0xFB,
}

/// Vendor method ids (`WMIMethodName` in the community build).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Method {
    SystemPerMode = 8,
    GpuMode = 9,
    RgbKeyboardStatus = 10,
    FnLock = 11,
    TpLock = 12,
    CpuGpuFanSpeed = 13,
    GpuFanSpeedNotUsed = 14,
    AmbientLight = 15,
    RgbKeyboardMode = 16,
    RgbKeyboardColor = 17,
    RgbKeyboardBrightness = 18,
    SystemAcType = 19,
    MaxFanSpeedSwitch = 20,
    MaxFanSpeed = 21,
    CpuThermometer = 22,
}

/// On/off switch state (`WMIResultState`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SwitchState {
    Off,
    On,
    Unknown,
}

impl SwitchState {
    fn from_byte(b: u8) -> Self {
        match b {
            0 => SwitchState::Off,
            1 => SwitchState::On,
            _ => SwitchState::Unknown,
        }
    }

    pub fn as_byte(self) -> u8 {
        match self {
            SwitchState::Off => 0,
            SwitchState::On => 1,
            SwitchState::Unknown => 0xFF,
        }
    }

    pub fn is_on(self) -> bool {
        matches!(self, SwitchState::On)
    }
}

/// Performance mode (`WMISystemPerMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PerformanceMode {
    Balance,
    Performance,
    Quiet,
    Unknown,
}

impl PerformanceMode {
    /// Raw vendor byte (0 = 均衡, 1 = 狂飙, 2 = 安静).
    pub fn from_byte(b: u8) -> Self {
        match b {
            0 => PerformanceMode::Balance,
            1 => PerformanceMode::Performance,
            2 => PerformanceMode::Quiet,
            _ => PerformanceMode::Unknown,
        }
    }

    pub fn as_byte(self) -> u8 {
        match self {
            PerformanceMode::Balance => 0,
            PerformanceMode::Performance => 1,
            PerformanceMode::Quiet => 2,
            PerformanceMode::Unknown => 0xFF,
        }
    }

    /// BIOS fan-level window the firmware accepts in this mode, in units of
    /// 100 RPM.
    ///
    /// These are not UI conventions: writing `MaxFanSpeed` directly through
    /// vendor WMI (bypassing the vendor console) gives the same edges. Measured
    /// on this machine, see `docs/GUI.md`:
    ///
    /// * inside the window the level is applied verbatim (`RPM ~= level * 100`);
    /// * above the ceiling it is clamped down to the ceiling;
    /// * below the floor it is dropped and the firmware falls back to its automatic
    ///   curve, i.e. the fan gets *faster*, not quieter.
    pub fn fan_window(self) -> (u8, u8) {
        match self {
            PerformanceMode::Quiet => (22, 35),
            PerformanceMode::Balance => (35, 50),
            PerformanceMode::Performance => (50, 58),
            // Never write blind when the mode could not be read.
            PerformanceMode::Unknown => (22, 58),
        }
    }
}

/// Graphics mux mode (`WMIGPUMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum GpuMode {
    Hybrid,
    Discrete,
    Unknown,
}

impl GpuMode {
    fn from_byte(b: u8) -> Self {
        match b {
            0 => GpuMode::Hybrid,
            1 => GpuMode::Discrete,
            _ => GpuMode::Unknown,
        }
    }

    pub fn as_byte(self) -> u8 {
        match self {
            GpuMode::Hybrid => 0,
            GpuMode::Discrete => 1,
            GpuMode::Unknown => 0xFF,
        }
    }
}

/// AC adapter type (`WMISystemACType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AcType {
    TypeC,
    Barrel,
    Unknown,
}

impl AcType {
    fn from_byte(b: u8) -> Self {
        match b {
            1 => AcType::TypeC,
            2 => AcType::Barrel,
            _ => AcType::Unknown,
        }
    }
}

/// RGB keyboard mode (`WMIRGBKeyboardMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RgbMode {
    Off,
    AutoCyclic,
    Fixed,
    CustomColors,
    Unknown,
}

impl RgbMode {
    fn from_byte(b: u8) -> Self {
        match b {
            0 => RgbMode::Off,
            1 => RgbMode::AutoCyclic,
            2 => RgbMode::Fixed,
            3 => RgbMode::CustomColors,
            _ => RgbMode::Unknown,
        }
    }

    pub fn as_byte(self) -> u8 {
        match self {
            RgbMode::Off => 0,
            RgbMode::AutoCyclic => 1,
            RgbMode::Fixed => 2,
            RgbMode::CustomColors => 3,
            RgbMode::Unknown => 0xFF,
        }
    }
}

/// Live connection to the vendor MI interface.
pub struct Wmi {
    connection: WMIConnection,
}

impl std::fmt::Debug for Wmi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Wmi").finish_non_exhaustive()
    }
}

impl Wmi {
    /// Opens `ROOT\WMI` and verifies the MI instance exists.
    pub fn open() -> Result<Self> {
        let connection = WMIConnection::with_namespace_path(NAMESPACE)
            .map_err(|e| Error::WmiUnavailable(format!("连接 {NAMESPACE} 失败: {e}")))?;
        let this = Wmi { connection };
        // Probe with a harmless getter: this also gives a friendly error when the
        // process is not elevated or the machine is not a JiaoLong model.
        this.get_byte(Method::SystemPerMode).map_err(|e| match e {
            Error::WmiUnavailable(msg) => Error::WmiUnavailable(msg),
            other => other,
        })?;
        Ok(this)
    }

    /// Raw MI call: builds a 32-byte InData, executes `MiInterface`, returns OutData.
    pub fn call(&self, op: Op, method: Method, payload: &[u8]) -> Result<[u8; 32]> {
        let mut in_data = [0u8; 32];
        in_data[1] = op as u8;
        in_data[3] = method as u8;
        for (i, b) in payload.iter().enumerate().take(28) {
            in_data[4 + i] = *b;
        }

        let class = self
            .connection
            .get_object(CLASS)
            .map_err(|e| Error::WmiUnavailable(format!("获取 WMI 类 {CLASS} 失败: {e}")))?;
        let (in_sig, _out_sig) = class
            .get_method_in_out(METHOD)
            .map_err(|e| Error::WmiUnavailable(format!("获取方法 {METHOD} 签名失败: {e}")))?;
        let in_sig =
            in_sig.ok_or_else(|| Error::WmiProtocol(format!("方法 {METHOD} 没有输入参数定义")))?;
        let in_params = in_sig
            .spawn_instance()
            .map_err(|e| Error::WmiProtocol(format!("创建参数实例失败: {e}")))?;

        let payload_variant = Variant::Array(in_data.iter().map(|b| Variant::UI1(*b)).collect());
        in_params
            .put_property("InData", payload_variant)
            .map_err(|e| Error::WmiProtocol(format!("写入 InData 失败: {e}")))?;

        let out = self
            .connection
            .exec_method(INSTANCE_PATH, METHOD, Some(&in_params))
            .map_err(|e| match e.to_string() {
                s if s.contains("Access") || s.contains("拒绝") || s.contains("0x80070005") => {
                    Error::WmiUnavailable(format!("调用 {METHOD} 被拒绝，需要管理员权限: {s}"))
                }
                s => Error::WmiMethod {
                    method: format!("{METHOD}({:?})", method),
                    status: s,
                },
            })?
            .ok_or_else(|| Error::WmiProtocol(format!("方法 {METHOD} 没有输出对象")))?;

        let out_var = out
            .get_property("OutData")
            .map_err(|e| Error::WmiProtocol(format!("读取 OutData 失败: {e}")))?;

        variant_to_bytes(&out_var).ok_or_else(|| Error::WmiProtocol("OutData 不是字节数组".into()))
    }

    fn get_byte(&self, method: Method) -> Result<u8> {
        Ok(self.call(Op::Get, method, &[])?[4])
    }

    fn set_byte(&self, method: Method, value: u8) -> Result<()> {
        self.call(Op::Set, method, &[value])?;
        Ok(())
    }

    // ----- performance mode -------------------------------------------------

    pub fn performance_mode(&self) -> Result<PerformanceMode> {
        Ok(PerformanceMode::from_byte(
            self.get_byte(Method::SystemPerMode)?,
        ))
    }

    pub fn set_performance_mode(&self, mode: PerformanceMode) -> Result<()> {
        self.set_byte(Method::SystemPerMode, mode.as_byte())
    }

    // ----- graphics mux -----------------------------------------------------

    pub fn gpu_mode(&self) -> Result<GpuMode> {
        Ok(GpuMode::from_byte(self.get_byte(Method::GpuMode)?))
    }

    /// Switches the MUX. The firmware applies this on the next boot; the vendor
    /// app immediately triggers a reboot as well.
    pub fn set_gpu_mode(&self, mode: GpuMode) -> Result<()> {
        self.set_byte(Method::GpuMode, mode.as_byte())
    }

    // ----- fans -------------------------------------------------------------

    /// Reads `(cpu_rpm, gpu_rpm)`.
    pub fn fan_rpms(&self) -> Result<(u16, u16)> {
        let out = self.call(Op::Get, Method::CpuGpuFanSpeed, &[])?;
        let cpu = u16::from_le_bytes([out[4], out[5]]);
        let gpu = u16::from_le_bytes([out[6], out[7]]);
        Ok((cpu, gpu))
    }

    /// Current BIOS fan level (the value stored by `MaxFanSpeed`).
    pub fn max_fan_level(&self) -> Result<u8> {
        self.get_byte(Method::MaxFanSpeed)
    }

    /// Sets the BIOS fan level. The vendor app uses the range 22..=58, where the
    /// value is the requested speed in units of 100 RPM.
    pub fn set_max_fan_level(&self, level: u8) -> Result<()> {
        self.set_byte(Method::MaxFanSpeed, level)
    }

    /// True while the firmware honours a manual level (switch on); off means
    /// the automatic curve is in control and `MaxFanSpeed` is ignored.
    pub fn max_fan_switch(&self) -> Result<SwitchState> {
        Ok(SwitchState::from_byte(
            self.get_byte(Method::MaxFanSpeedSwitch)?,
        ))
    }

    /// Enables/disables the "manual fan" switch.
    pub fn set_max_fan_switch(&self, state: SwitchState) -> Result<()> {
        self.set_byte(Method::MaxFanSpeedSwitch, state.as_byte())
    }

    // ----- touchpad / Fn / ambient / OSD ------------------------------------

    pub fn touchpad_lock(&self) -> Result<SwitchState> {
        Ok(SwitchState::from_byte(self.get_byte(Method::TpLock)?))
    }

    pub fn set_touchpad_lock(&self, state: SwitchState) -> Result<()> {
        self.set_byte(Method::TpLock, state.as_byte())
    }

    pub fn fn_lock(&self) -> Result<SwitchState> {
        Ok(SwitchState::from_byte(self.get_byte(Method::FnLock)?))
    }

    pub fn set_fn_lock(&self, state: SwitchState) -> Result<()> {
        self.set_byte(Method::FnLock, state.as_byte())
    }

    pub fn ambient_light(&self) -> Result<SwitchState> {
        Ok(SwitchState::from_byte(self.get_byte(Method::AmbientLight)?))
    }

    pub fn set_ambient_light(&self, state: SwitchState) -> Result<()> {
        self.set_byte(Method::AmbientLight, state.as_byte())
    }

    /// AC adapter type; the community build refuses "performance" mode on Type-C.
    pub fn ac_type(&self) -> Result<AcType> {
        Ok(AcType::from_byte(self.get_byte(Method::SystemAcType)?))
    }

    // ----- RGB keyboard -----------------------------------------------------

    pub fn rgb_mode(&self) -> Result<RgbMode> {
        Ok(RgbMode::from_byte(self.get_byte(Method::RgbKeyboardMode)?))
    }

    pub fn set_rgb_mode(&self, mode: RgbMode) -> Result<()> {
        self.set_byte(Method::RgbKeyboardMode, mode.as_byte())
    }

    pub fn rgb_color(&self) -> Result<(u8, u8, u8)> {
        let out = self.call(Op::Get, Method::RgbKeyboardColor, &[])?;
        Ok((out[4], out[5], out[6]))
    }

    pub fn set_rgb_color(&self, r: u8, g: u8, b: u8) -> Result<()> {
        self.call(Op::Set, Method::RgbKeyboardColor, &[r, g, b])?;
        Ok(())
    }

    pub fn rgb_brightness(&self) -> Result<u8> {
        self.get_byte(Method::RgbKeyboardBrightness)
    }

    /// Raw reply bytes `[4..8]` for an RGB method, with no interpretation.
    ///
    /// Used by `jiaolong rgb raw` to see what the firmware actually stores
    /// (e.g. what the Fn backlight-off key really writes).
    pub fn rgb_raw(&self, method: u8) -> Result<[u8; 4]> {
        let m = match method {
            16 => Method::RgbKeyboardMode,
            17 => Method::RgbKeyboardColor,
            18 => Method::RgbKeyboardBrightness,
            other => {
                return Err(Error::Unsupported(format!(
                    "不是 RGB 方法: {other}（可用 16/17/18）"
                )))
            }
        };
        let out = self.call(Op::Get, m, &[])?;
        Ok([out[4], out[5], out[6], out[7]])
    }

    pub fn set_rgb_brightness(&self, level: u8) -> Result<()> {
        self.set_byte(Method::RgbKeyboardBrightness, level.min(10))
    }

    // ----- RGB keyboard: brightness + colour --------------------------------
    //
    // The UI exposes exactly the two knobs the firmware honours: a 0..=3
    // brightness level and an RGB colour. There is no on/off switch, because:
    //
    // * `Mode=Off` (0) is **rejected** by the firmware — the write succeeds but a
    //   read-back still reports the previous mode. Brightness 0 is what actually
    //   turns the backlight off, and that is just the bottom of the brightness
    //   slider.
    // * `Mode=AutoCyclic` is accepted and reads back, but the LEDs never animate
    //   on this panel, so it is not offered.
    // * Any colour write **forces `Mode=Fixed`**, which is exactly what we want
    //   for a manual colour, but it means the colour must be written *after* the
    //   mode settles.

    /// Sets brightness and, when a colour is given, applies it.
    ///
    /// Brightness is clamped to the 0..=3 levels this panel accepts. A colour
    /// write implies `Fixed` mode, so the mode is switched first and given a
    /// moment to settle before the colour lands.
    pub fn rgb_set_state(&self, brightness: u8, color: Option<(u8, u8, u8)>) -> Result<()> {
        let brightness = brightness.min(3);
        if let Some((r, g, b)) = color {
            self.set_rgb_mode(RgbMode::Fixed)?;
            std::thread::sleep(std::time::Duration::from_millis(350));
            self.set_rgb_color(r, g, b)?;
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
        self.set_rgb_brightness(brightness)
    }

    /// Reads brightness and colour as the firmware currently holds them.
    pub fn rgb_state(&self) -> Result<(u8, (u8, u8, u8))> {
        let brightness = self.rgb_brightness()?;
        let (r, g, b) = self.rgb_color()?;
        Ok((brightness, (r, g, b)))
    }

    /// CPU thermometer value from the BIOS (`CPUThermometer`, method 22).
    pub fn cpu_thermometer(&self) -> Result<u8> {
        self.get_byte(Method::CpuThermometer)
    }

    /// Reads `SystemPerMode` as raw byte; used by the status command.
    pub fn raw_system_mode(&self) -> Result<u8> {
        self.get_byte(Method::SystemPerMode)
    }

    /// Reads all switch states into a map for `jiaolong status`.
    pub fn snapshot(&self) -> Result<WmiSnapshot> {
        Ok(WmiSnapshot {
            performance_mode: self.performance_mode().ok(),
            gpu_mode: self.gpu_mode().ok(),
            fan_rpms: self.fan_rpms().ok(),
            max_fan_level: self.max_fan_level().ok(),
            touchpad_lock: self.touchpad_lock().ok(),
            fn_lock: self.fn_lock().ok(),
            ambient_light: self.ambient_light().ok(),
            rgb_mode: self.rgb_mode().ok(),
            rgb_color: self.rgb_color().ok(),
            rgb_brightness: self.rgb_brightness().ok(),
            ac_type: self.ac_type().ok(),
            cpu_thermometer: self.cpu_thermometer().ok(),
        })
    }
}

/// A best-effort snapshot of all vendor WMI settings.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct WmiSnapshot {
    pub performance_mode: Option<PerformanceMode>,
    pub gpu_mode: Option<GpuMode>,
    pub fan_rpms: Option<(u16, u16)>,
    pub max_fan_level: Option<u8>,
    pub touchpad_lock: Option<SwitchState>,
    pub fn_lock: Option<SwitchState>,
    pub ambient_light: Option<SwitchState>,
    pub rgb_mode: Option<RgbMode>,
    pub rgb_color: Option<(u8, u8, u8)>,
    pub rgb_brightness: Option<u8>,
    pub ac_type: Option<AcType>,
    pub cpu_thermometer: Option<u8>,
}

/// Converts a WMI `Variant` holding a byte array into `[u8; 32]`.
fn variant_to_bytes(var: &Variant) -> Option<[u8; 32]> {
    let mut out = [0u8; 32];
    match var {
        Variant::Array(items) => {
            for (i, item) in items.iter().enumerate().take(32) {
                out[i] = match item {
                    Variant::UI1(v) => *v,
                    Variant::I1(v) => *v as u8,
                    Variant::UI2(v) => *v as u8,
                    Variant::I2(v) => *v as u8,
                    _ => 0,
                };
            }
            Some(out)
        }
        Variant::Unknown(_) => {
            // Some providers hand back a VT_UI1 SAFEARRAY that windows-rs does not
            // auto-convert. `get_property` already reports the CIM type, so this
            // path is a hard protocol error.
            None
        }
        _ => None,
    }
}

/// Blocks listening for vendor hotkey events (`HID_EVENT20`).
///
/// The vendor app uses these events for Fn-key and hotkey handling (brightness,
/// fan, mode switches). A callback is invoked for every event with
/// `(event_type, event_name, value)` decoded according to the vendor layout.
pub fn listen_events<F>(mut callback: F) -> Result<()>
where
    F: FnMut(u8, u8, u16),
{
    #[derive(Deserialize, Debug)]
    #[allow(non_snake_case, non_camel_case_types)]
    struct HidEvent20 {
        EventDetail: Vec<u8>,
    }

    let connection = WMIConnection::with_namespace_path(NAMESPACE)
        .map_err(|e| Error::WmiUnavailable(format!("连接 {NAMESPACE} 失败: {e}")))?;
    let events: HashMap<String, Variant> = HashMap::new();
    let _ = events;
    let iter = connection
        .raw_notification::<HidEvent20>("SELECT * FROM HID_EVENT20")
        .map_err(|e| Error::WmiUnavailable(format!("订阅 HID_EVENT20 失败: {e}")))?;

    for event in iter {
        let event =
            event.map_err(|e| Error::WmiProtocol(format!("HID_EVENT20 事件解析失败: {e}")))?;
        let detail = event.EventDetail;
        if detail.len() >= 4 {
            let event_type = detail[0];
            let event_name = detail[1];
            let value = u16::from_be_bytes([detail[2], detail[3]]);
            callback(event_type, event_name, value);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn method_ids_match_vendor_enum() {
        assert_eq!(Method::SystemPerMode as u8, 8);
        assert_eq!(Method::MaxFanSpeed as u8, 21);
        assert_eq!(Op::Get as u8, 0xFA);
        assert_eq!(Op::Set as u8, 0xFB);
    }

    #[test]
    fn switch_states_roundtrip() {
        assert_eq!(SwitchState::from_byte(0), SwitchState::Off);
        assert_eq!(SwitchState::from_byte(1), SwitchState::On);
        assert_eq!(SwitchState::from_byte(0xFF), SwitchState::Unknown);
    }

    #[test]
    fn mode_bytes_roundtrip() {
        for b in 0u8..=2 {
            assert_eq!(PerformanceMode::from_byte(b).as_byte(), b);
        }
        assert_eq!(GpuMode::from_byte(1).as_byte(), 1);
        assert_eq!(RgbMode::from_byte(3).as_byte(), 3);
    }
}
