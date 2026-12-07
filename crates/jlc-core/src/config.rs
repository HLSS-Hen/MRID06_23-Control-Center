//! Configuration persistence.
//!
//! The community build stores its state in `AppSettings.json` next to the
//! executable. We keep a compatible-shaped file under
//! `%ProgramData%\jiaolong-rs\config.json` so that settings apply machine-wide
//! (they are hardware settings, not per-user UI preferences).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// Persisted settings, mirroring the community build's `AppSettings`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub version: String,
    /// Saved BIOS fan level for each performance mode.
    pub fastest_fan_level: u8,
    pub playing_fan_level: u8,
    pub work_fan_level: u8,
    /// Last performance mode (as vendor byte).
    pub performance_mode: u8,
    /// SMU tuning (0 = untouched).
    pub smu_slow_limit_w: u32,
    pub smu_fast_limit_w: u32,
    /// Signed Curve Optimizer offset: negative = undervolt (CO -N).
    pub smu_co_magnitude: i32,
    /// Tctl temperature limit in °C (0 = untouched). Has no SMU read-back, so
    /// the last value written is what the GUI shows.
    pub tctl_temp_c: u32,
    /// Windows power settings.
    pub cpu_freq_max_mhz: u32,
    pub boost_enabled: bool,
    pub active_cores: u32,
    /// GPU overclock settings (0 = stock).
    pub gpu_core_offset_mhz: i32,
    pub gpu_mem_offset_mhz: i32,
    /// Upper bound of the graphics-clock lock; 0 = unlocked.
    pub gpu_clock_lock_mhz: u32,
    /// Lower bound of the lock (0 = no floor).
    pub gpu_clock_lock_min_mhz: u32,
    /// UI-ish settings kept for parity.
    pub rgb_brightness: u8,
    pub rgb_mode: u8,
    pub rgb_color: [u8; 3],
    pub fn_lock: Option<bool>,
    pub touchpad_lock: Option<bool>,
    pub ambient_light: Option<bool>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            version: crate::VERSION.to_string(),
            fastest_fan_level: 58,
            playing_fan_level: 42,
            work_fan_level: 22,
            performance_mode: 0,
            smu_slow_limit_w: 0,
            smu_fast_limit_w: 0,
            smu_co_magnitude: 0,
            tctl_temp_c: 0,
            cpu_freq_max_mhz: 0,
            boost_enabled: true,
            active_cores: 0,
            gpu_core_offset_mhz: 0,
            gpu_mem_offset_mhz: 0,
            gpu_clock_lock_mhz: 0,
            gpu_clock_lock_min_mhz: 0,
            rgb_brightness: 0,
            rgb_mode: 0,
            rgb_color: [255, 255, 255],
            fn_lock: None,
            touchpad_lock: None,
            ambient_light: None,
        }
    }
}

impl Config {
    /// Default on-disk location (`%ProgramData%\jiaolong-rs\config.json`).
    pub fn default_path() -> PathBuf {
        let base = std::env::var_os("ProgramData")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
        base.join("jiaolong-rs").join("config.json")
    }

    /// Loads from `path`, creating defaults when the file is absent.
    pub fn load_or_default(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path)
            .map_err(|e| Error::Config(format!("读取 {} 失败: {e}", path.display())))?;
        let cfg: Config = serde_json::from_str(&text)
            .map_err(|e| Error::Config(format!("解析 {} 失败: {e}", path.display())))?;
        Ok(cfg)
    }

    /// Persists the config, creating the parent directory as needed.
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| Error::Config(format!("创建目录 {} 失败: {e}", parent.display())))?;
        }
        let text = serde_json::to_string_pretty(self)
            .map_err(|e| Error::Config(format!("序列化配置失败: {e}")))?;
        std::fs::write(path, text)
            .map_err(|e| Error::Config(format!("写入 {} 失败: {e}", path.display())))?;
        Ok(())
    }

    /// Looks up the saved BIOS fan level for a performance mode byte.
    pub fn fan_level_for_mode(&self, mode: u8) -> u8 {
        match mode {
            1 => self.fastest_fan_level,
            2 => self.playing_fan_level,
            _ => self.work_fan_level,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_stable() {
        let cfg = Config::default();
        assert_eq!(cfg.fastest_fan_level, 58);
    }

    #[test]
    fn json_roundtrip() {
        let cfg = Config::default();
        let text = serde_json::to_string(&cfg).unwrap();
        let back: Config = serde_json::from_str(&text).unwrap();
        assert_eq!(back.work_fan_level, cfg.work_fan_level);
    }
}
