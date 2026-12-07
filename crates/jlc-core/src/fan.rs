//! Fan control through the vendor WMI fan table (`MaxFanSpeed`).
//!
//! The community build had a second "自定义" path that drove EC fan-level
//! registers (`0xC83C`/`0xC83D` + `0x0B20`) from a temperature curve. That path
//! has been removed: on MRID6 the EC accepts the writes and reads them back, but
//! the fans never follow (measured at idle and under prime95, see
//! `docs/GUI.md`), so the BIOS table is the only fan control that works here.

use crate::error::Result;
use crate::wmi::{PerformanceMode, Wmi};

/// Clamps a requested BIOS fan level into the window the firmware accepts for
/// the current performance mode.
///
/// The below-floor direction is the one that matters: the firmware does not
/// simply ignore it, it drops manual control and runs the automatic curve,
/// which is *louder* than the level the user asked for. Clamping keeps the
/// result predictable.
pub fn clamp_bios_level(mode: PerformanceMode, level: u8) -> (u8, bool) {
    let (lo, hi) = mode.fan_window();
    let clamped = level.clamp(lo, hi);
    (clamped, clamped != level)
}

/// High-level fan controller for the BIOS fan table.
pub struct FanController {
    wmi: Wmi,
}

impl FanController {
    pub fn new(wmi: Wmi) -> Self {
        FanController { wmi }
    }

    /// Reads both fan speeds in RPM through vendor WMI.
    pub fn fan_speeds(&self) -> Result<(u16, u16)> {
        self.wmi.fan_rpms()
    }

    /// Sets the BIOS fan level for the current mode.
    pub fn set_bios_level(&self, level: u8) -> Result<()> {
        let level = crate::safety::check_wmi_fan_level(level)?;
        self.wmi.set_max_fan_switch(crate::wmi::SwitchState::On)?;
        self.wmi.set_max_fan_level(level)
    }

    /// Applies the fan level saved for a given mode byte.
    pub fn apply_mode_level(&self, mode: u8, cfg: &crate::config::Config) -> Result<()> {
        self.set_bios_level(cfg.fan_level_for_mode(mode))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The per-mode windows are firmware behaviour measured on the real
    /// machine; a regression here means the tool would silently write levels
    /// the firmware ignores (below the floor it falls back to the auto curve).
    #[test]
    fn bios_levels_are_clamped_to_the_mode_window() {
        let q = PerformanceMode::Quiet.fan_window();
        assert_eq!(q, (22, 35));
        assert_eq!(clamp_bios_level(PerformanceMode::Quiet, 58), (35, true));
        assert_eq!(clamp_bios_level(PerformanceMode::Quiet, 30), (30, false));

        let b = PerformanceMode::Balance.fan_window();
        assert_eq!(b, (35, 50));
        assert_eq!(clamp_bios_level(PerformanceMode::Balance, 30), (35, true));
        assert_eq!(clamp_bios_level(PerformanceMode::Balance, 51), (50, true));
        assert_eq!(clamp_bios_level(PerformanceMode::Balance, 42), (42, false));

        let p = PerformanceMode::Performance.fan_window();
        assert_eq!(p, (50, 58));
        assert_eq!(
            clamp_bios_level(PerformanceMode::Performance, 22),
            (50, true)
        );
        assert_eq!(
            clamp_bios_level(PerformanceMode::Performance, 53),
            (53, false)
        );
    }
}
