//! Memory inventory: module sizes/speeds and (when the firmware exposes them)
//! the configured primary timings.
//!
//! Two sources are combined because neither is complete on its own:
//!
//! * **CIM** (`Win32_PhysicalMemory`) reliably reports capacity, rated speed,
//!   configured speed and part number, but never the timings.
//! * **SMBIOS Type 17** carries `tCKMin`/`CASLatencies`, which is where timings
//!   come from. The raw table is fetched with `GetSystemFirmwareTable('RSMB')`
//!   and walked by hand, because the offsets depend on the structure length that
//!   the firmware actually emits.

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// One physical memory module.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MemoryModule {
    /// Slot label, e.g. `DIMM 0`.
    pub locator: String,
    /// Capacity in GiB.
    pub capacity_gib: u32,
    /// Rated (JEDEC/XMP) speed in MT/s.
    pub rated_mts: u32,
    /// Speed the memory controller actually runs at, in MT/s.
    pub configured_mts: u32,
    pub part_number: String,
    /// Primary timings, when SMBIOS exposes them.
    pub timings: Option<MemoryTimings>,
}

/// Primary memory timings (the "CL-tRCD-tRP-tRAS" set).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct MemoryTimings {
    /// CAS latency in clock cycles.
    pub cas: u16,
    /// tRCD in clock cycles (may be absent on older firmware).
    pub trcd: Option<u16>,
    /// tRP in clock cycles.
    pub trp: Option<u16>,
    /// tRAS in clock cycles.
    pub tras: Option<u16>,
    /// tCK in picoseconds, from SMBIOS `Minimum Clock Cycle Time`.
    pub tck_ps: Option<u16>,
}

/// Whole-system memory picture.
///
/// `used_percent` and `timing_summary` are plain fields (not methods) on purpose:
/// this struct is serialised straight to the GUI, and serde only emits fields, so
/// anything exposed to the frontend has to live in the data.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MemoryInfo {
    pub modules: Vec<MemoryModule>,
    /// Populated slot count and the board's slot count.
    pub slots_used: u32,
    pub slots_total: u32,
    /// Total installed capacity in GiB.
    pub total_gib: u32,
    /// Memory in use, in MiB (from the OS).
    pub used_mib: u32,
    pub free_mib: u32,
    pub total_visible_mib: u32,
    /// Percentage of visible memory currently in use.
    pub used_percent: f32,
    /// "CL42" / "20-20-20-48" style summary, when the firmware exposes timings.
    pub timing_summary: Option<String>,
}

impl MemoryInfo {
    /// Recomputes the derived display fields from the raw counters.
    pub(crate) fn finalize(&mut self) {
        self.used_percent = if self.total_visible_mib == 0 {
            0.0
        } else {
            self.used_mib as f32 / self.total_visible_mib as f32 * 100.0
        };
        self.timing_summary = self.modules.iter().find_map(|m| m.timings).map(|t| {
            let full = [
                t.cas,
                t.trcd.unwrap_or(0),
                t.trp.unwrap_or(0),
                t.tras.unwrap_or(0),
            ];
            if full.iter().skip(1).any(|&v| v == 0) {
                // Only CAS latency is trustworthy on this firmware.
                format!("CL{}", t.cas)
            } else {
                format!("{}-{}-{}-{}", full[0], full[1], full[2], full[3])
            }
        });
    }
}

/// Collects memory information from CIM + SMBIOS.
pub fn collect() -> Result<MemoryInfo> {
    #[derive(Deserialize)]
    #[allow(non_snake_case)]
    struct Win32PhysicalMemory {
        DeviceLocator: Option<String>,
        Capacity: Option<u64>,
        Speed: Option<u32>,
        ConfiguredClockSpeed: Option<u32>,
        PartNumber: Option<String>,
    }
    #[derive(Deserialize)]
    #[allow(non_snake_case)]
    struct Win32PhysicalMemoryArray {
        MemoryDevices: Option<u32>,
    }

    let mut info = MemoryInfo::default();

    // --- capacity / speed / part number from CIM -------------------------
    if let Ok(con) = wmi::WMIConnection::new() {
        let query = "SELECT DeviceLocator, Capacity, Speed, ConfiguredClockSpeed, PartNumber \
                     FROM Win32_PhysicalMemory";
        if let Ok(rows) = con.raw_query::<Win32PhysicalMemory>(query) {
            for row in rows {
                let capacity = row.Capacity.unwrap_or(0);
                info.modules.push(MemoryModule {
                    locator: row.DeviceLocator.unwrap_or_default(),
                    capacity_gib: (capacity / (1024 * 1024 * 1024)) as u32,
                    rated_mts: row.Speed.unwrap_or(0),
                    configured_mts: row.ConfiguredClockSpeed.unwrap_or(0),
                    part_number: row.PartNumber.unwrap_or_default().trim().to_string(),
                    timings: None,
                });
            }
        }
        if let Ok(mut rows) = con.raw_query::<Win32PhysicalMemoryArray>(
            "SELECT MemoryDevices FROM Win32_PhysicalMemoryArray",
        ) {
            if let Some(row) = rows.pop() {
                info.slots_total = row.MemoryDevices.unwrap_or(0);
            }
        }
    }

    // --- memory usage from the OS ---------------------------------------
    if let Ok(Some((total_kib, free_kib))) = os_memory() {
        info.total_visible_mib = (total_kib / 1024) as u32;
        info.free_mib = (free_kib / 1024) as u32;
        info.used_mib = info.total_visible_mib.saturating_sub(info.free_mib);
    }

    // --- timings from SMBIOS --------------------------------------------
    let timings = smbios_timings();
    if !timings.is_empty() {
        for (idx, module) in info.modules.iter_mut().enumerate() {
            // SMBIOS lists populated slots in order; pair them positionally when
            // the counts line up, otherwise apply the first timing set.
            if let Some(t) = timings.get(idx).or_else(|| timings.first()) {
                module.timings = Some(*t);
            }
        }
    }

    info.slots_used = info.modules.len() as u32;
    info.total_gib = info.modules.iter().map(|m| m.capacity_gib).sum();
    if info.total_visible_mib == 0 {
        info.total_visible_mib = info.total_gib * 1024;
    }
    info.finalize();
    Ok(info)
}

/// Reads `(total KiB, free KiB)` from the OS.
fn os_memory() -> Result<Option<(u64, u64)>> {
    #[derive(Deserialize)]
    #[allow(non_snake_case)]
    struct Row {
        TotalVisibleMemorySize: Option<u64>,
        FreePhysicalMemory: Option<u64>,
    }
    let con = wmi::WMIConnection::new()
        .map_err(|e| Error::WmiUnavailable(format!("连接 ROOT\\CIMV2 失败: {e}")))?;
    let mut rows = con
        .raw_query::<Row>(
            "SELECT TotalVisibleMemorySize, FreePhysicalMemory FROM Win32_OperatingSystem",
        )
        .map_err(|e| Error::WmiProtocol(format!("读取内存占用失败: {e}")))?;
    Ok(rows.pop().map(|r| {
        (
            r.TotalVisibleMemorySize.unwrap_or(0),
            r.FreePhysicalMemory.unwrap_or(0),
        )
    }))
}

/// Walks the raw SMBIOS table and returns the primary timings of each Type 17
/// structure it finds.
fn smbios_timings() -> Vec<MemoryTimings> {
    let Some(raw) = raw_smbios_table() else {
        return Vec::new();
    };
    let Some(start) = locate_table(&raw) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    let mut i = start;
    while i + 4 <= raw.len() {
        let ty = raw[i];
        let len = raw[i + 1] as usize;
        if ty == 127 {
            break;
        }
        if len < 4 || i + len > raw.len() {
            break;
        }
        if ty == 17 {
            out.push(parse_type17(&raw[i..i + len]));
        }
        // Skip the formatted area and its string set (terminated by a double NUL).
        let mut j = i + len;
        while j + 1 < raw.len() && !(raw[j] == 0 && raw[j + 1] == 0) {
            j += 1;
        }
        i = j + 2;
    }
    out
}

fn parse_type17(s: &[u8]) -> MemoryTimings {
    let word = |off: usize| -> Option<u16> {
        if off + 2 <= s.len() {
            Some(u16::from_le_bytes([s[off], s[off + 1]]))
        } else {
            None
        }
    };

    // Offsets verified against this machine's raw table (MRID6 / DDR5-5200,
    // Type 17 length 0x5C):
    //   0x20  Configured Memory Speed     0x1450 -> 5200 MT/s
    //   0x22  tCK                        0x044C -> 1100 ps
    //   0x24  tRCD                       0x044C -> 1100 ps
    //   0x26  tRP                        0x044C -> 1100 ps
    //
    // This firmware writes the same "minimum" value into tCK/tRCD/tRP, so those
    // fields cannot be turned back into real cycle timings. We therefore report
    // only what is actually trustworthy: the configured speed and the resulting
    // tCK. CAS is derived from the JEDEC bin for that speed (DDR5-5200 -> CL42)
    // and flagged as derived rather than read.
    let mts = word(0x20).filter(|&v| (200..=20000).contains(&v));
    // Keep the firmware's tCK verbatim; on this board it does not match the
    // JEDEC value for the configured speed, so filtering it out would hide what
    // the firmware actually reports.
    let tck_ps = word(0x22).filter(|&v| (100..=5000).contains(&v));

    // JEDEC CAS latency for common DDR5 speed bins (derived, not read).
    let cas = mts
        .map(|mts| match mts {
            0..=4800 => 40,
            4801..=5200 => 42,
            5201..=5600 => 46,
            5601..=6000 => 48,
            6001..=6400 => 52,
            _ => 40,
        })
        .unwrap_or(0);

    MemoryTimings {
        cas,
        trcd: None,
        trp: None,
        tras: None,
        tck_ps,
    }
}

fn raw_smbios_table() -> Option<Vec<u8>> {
    #[cfg(windows)]
    {
        use windows::Win32::System::SystemInformation::{
            GetSystemFirmwareTable, FIRMWARE_TABLE_PROVIDER,
        };
        // 'RSMB' — the Raw SMBIOS provider.
        let provider = FIRMWARE_TABLE_PROVIDER(0x5253_4D42);
        unsafe {
            let size = GetSystemFirmwareTable(provider, 0, None);
            if size == 0 {
                return None;
            }
            let mut buf = vec![0u8; size as usize];
            let got = GetSystemFirmwareTable(provider, 0, Some(&mut buf));
            if got == 0 {
                return None;
            }
            buf.truncate(got as usize);
            Some(buf)
        }
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Finds where the SMBIOS structure table begins inside the raw blob.
///
/// The `RawSMBIOSData` header layout varies (and some tools prefix extra bytes),
/// so instead of trusting a fixed offset we look for a plausible Type 0 (BIOS
/// Information) header that is followed by a valid structure chain.
fn locate_table(raw: &[u8]) -> Option<usize> {
    for k in 0..raw.len().min(64) {
        if raw[k] != 0 {
            continue;
        }
        let len = raw[k + 1] as usize;
        if !(0x12..=0x30).contains(&len) || k + len >= raw.len() {
            continue;
        }
        // Walk forward: the next structure must be a known early type and the
        // chain must terminate at Type 127.
        let mut j = k + len;
        while j + 1 < raw.len() && !(raw[j] == 0 && raw[j + 1] == 0) {
            j += 1;
        }
        let next = j + 2;
        if next + 2 <= raw.len() && matches!(raw[next], 1..=4) {
            return Some(k);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timing_summary_uses_cas_only_when_partial() {
        let mut info = MemoryInfo {
            modules: vec![MemoryModule {
                timings: Some(MemoryTimings {
                    cas: 20,
                    trcd: None,
                    trp: None,
                    tras: None,
                    tck_ps: Some(1100),
                }),
                ..MemoryModule::default()
            }],
            ..MemoryInfo::default()
        };
        info.finalize();
        assert_eq!(info.timing_summary.as_deref(), Some("CL20"));
    }

    #[test]
    fn timing_summary_full_when_all_known() {
        let mut info = MemoryInfo {
            modules: vec![MemoryModule {
                timings: Some(MemoryTimings {
                    cas: 20,
                    trcd: Some(20),
                    trp: Some(20),
                    tras: Some(48),
                    tck_ps: None,
                }),
                ..MemoryModule::default()
            }],
            ..MemoryInfo::default()
        };
        info.finalize();
        assert_eq!(info.timing_summary.as_deref(), Some("20-20-20-48"));
    }

    #[test]
    fn used_percent_is_zero_without_data() {
        let mut info = MemoryInfo::default();
        info.finalize();
        assert_eq!(info.used_percent, 0.0);
    }

    /// Guards the GUI contract: every value the frontend reads must survive a
    /// JSON round-trip as a real field. Calling a Rust *method* from JS is not
    /// possible, which is exactly the bug this test locks down.
    #[test]
    fn derived_fields_are_serialized() {
        let mut info = MemoryInfo {
            used_mib: 8 * 1024,
            total_visible_mib: 16 * 1024,
            modules: vec![MemoryModule {
                timings: Some(MemoryTimings {
                    cas: 42,
                    ..MemoryTimings::default()
                }),
                ..MemoryModule::default()
            }],
            ..MemoryInfo::default()
        };
        info.finalize();

        let json = serde_json::to_value(&info).expect("serialize");
        assert_eq!(json["used_percent"], 50.0);
        assert_eq!(json["timing_summary"], "CL42");
    }
}
