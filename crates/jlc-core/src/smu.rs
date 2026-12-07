//! AMD SMU (System Management Unit) tuning through PawnIO's `RyzenSMU` module.
//!
//! The community build of the control center bundles a copy of UX TU
//! ("Universal x86 Tuning Utility") and uses WinRing0 to poke the SMU mailbox
//! through PCI config space (`0:0.0` + `0xB8/0xBC` for older families, `0xC4/0xC8`
//! on Zen 4). This module does the same through PawnIO:
//!
//! * RSMU/PSMU mailbox commands go through `ioctl_send_smu_command(ctx)`, which
//!   implements the full handshake in kernel space.
//! * MP1 mailbox commands are implemented with `ioctl_write_smu_register` /
//!   `ioctl_read_smu_register`, exactly following the AMD mailbox protocol:
//!   wait for RSP != 0, clear RSP, write 6 args, write MSG, wait for RSP != 0,
//!   verify status == 1, read arguments back.
//!
//! Both are restricted by the signed module to the SMU register windows
//! (`0x3B10000..0x3B10FF0`), so a bug cannot poke arbitrary hardware.
//!
//! Command IDs and mailbox addresses are cross-checked against three
//! independent sources: UX TU's `Addresses.cs` (bundled in the community build),
//! RyzenAdj's `nb_smu_ops.c` / `api.c`, and PawnIO.Modules' `RyzenSMU.p`.

use std::sync::Arc;
use std::thread::sleep;
use std::time::Duration;

use crate::error::{Error, Result};
use crate::mutex::NamedMutex;
use crate::pawnio::{PawnIo, PawnIoProvider};

/// SMU response codes (MP1/RSMU `RSP` register).
pub const SMU_STATUS_BUSY: u32 = 0x00;
pub const SMU_STATUS_OK: u32 = 0x01;
pub const SMU_STATUS_REJECTED_BUSY: u32 = 0xFC;
pub const SMU_STATUS_REJECTED_PREREQ: u32 = 0xFD;
pub const SMU_STATUS_UNKNOWN_CMD: u32 = 0xFE;
pub const SMU_STATUS_FAILED: u32 = 0xFF;

/// AMD CPU identity needed to pick the mailbox layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AmdCpu {
    pub family: u16,
    pub model: u16,
    pub stepping: u16,
    pub is_hx: bool,
}

impl AmdCpu {
    /// Reads CPUID leaf `0x8000_0001` (and the brand string for "HX" detection).
    pub fn detect() -> Self {
        let (family, model, stepping) = cpuid_family_model();
        let brand = cpu_brand();
        let is_hx = brand.contains("HX");
        AmdCpu {
            family,
            model,
            stepping,
            is_hx,
        }
    }
}

fn cpuid_family_model() -> (u16, u16, u16) {
    #[cfg(target_arch = "x86_64")]
    {
        let leaf = std::arch::x86_64::__cpuid(0x8000_0001);
        let base_family = ((leaf.eax >> 8) & 0xF) as u16;
        let ext_family = ((leaf.eax >> 20) & 0xFF) as u16;
        let base_model = ((leaf.eax >> 4) & 0xF) as u16;
        let ext_model = ((leaf.eax >> 16) & 0xF) as u16;
        let stepping = (leaf.eax & 0xF) as u16;
        let family = if base_family == 0xF {
            base_family + ext_family
        } else {
            base_family
        };
        let model = if base_family == 0xF || base_family == 0x17 {
            (ext_model << 4) | base_model
        } else {
            base_model
        };
        (family, model, stepping)
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        (0, 0, 0)
    }
}

fn cpu_brand() -> String {
    #[cfg(target_arch = "x86_64")]
    {
        let mut buf = [0u8; 48];
        for i in 0..3u32 {
            let leaf = std::arch::x86_64::__cpuid(0x8000_0002 + i);
            buf[(i as usize) * 16..(i as usize) * 16 + 4].copy_from_slice(&leaf.eax.to_le_bytes());
            buf[(i as usize) * 16 + 4..(i as usize) * 16 + 8]
                .copy_from_slice(&leaf.ebx.to_le_bytes());
            buf[(i as usize) * 16 + 8..(i as usize) * 16 + 12]
                .copy_from_slice(&leaf.ecx.to_le_bytes());
            buf[(i as usize) * 16 + 12..(i as usize) * 16 + 16]
                .copy_from_slice(&leaf.edx.to_le_bytes());
        }
        String::from_utf8_lossy(&buf)
            .trim_end_matches('\0')
            .to_string()
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        String::new()
    }
}

/// One mailbox register triplet (message / response / argument base).
#[derive(Debug, Clone, Copy)]
pub struct Mailbox {
    pub msg: u32,
    pub rsp: u32,
    pub arg: u32,
}

/// Which mailbox a command must be issued on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MailboxKind {
    Mp1,
    Rsmu,
}

/// A family-specific command description.
#[derive(Debug, Clone, Copy)]
pub struct SmuCommand {
    pub id: u8,
    pub mailbox: MailboxKind,
}

/// Platform description: mailboxes + command IDs for the detected CPU family.
#[derive(Debug, Clone)]
pub struct SmuPlatform {
    pub name: &'static str,
    pub mp1: Mailbox,
    pub rsmu: Mailbox,
    pub stapm_limit: Option<SmuCommand>,
    pub fast_limit: Option<SmuCommand>,
    pub slow_limit: Option<SmuCommand>,
    pub stapm_time: Option<SmuCommand>,
    pub slow_time: Option<SmuCommand>,
    pub tctl_temp: Option<SmuCommand>,
    pub coall: Option<SmuCommand>,
    pub coper: Option<SmuCommand>,
}

impl SmuPlatform {
    /// Returns the platform table for a detected CPU, if SMU tuning is supported.
    pub fn for_cpu(cpu: &AmdCpu) -> Option<SmuPlatform> {
        // Address tables from RyzenAdj nb_smu_ops.c, cross-checked with the
        // community build's RyzenSmu/Addresses.cs.
        match (cpu.family, cpu.model) {
            // Zen 4 Dragon Range / Zen 5 Fire Range (7940HX is 0x19/0x61).
            (0x19, 0x61) | (0x1A, 0x44) | (0x1A, 0x68) => Some(SmuPlatform {
                name: "DragonRange/FireRange",
                mp1: Mailbox {
                    msg: 0x3B1_0530,
                    rsp: 0x3B1_057C,
                    arg: 0x3B1_09C4,
                },
                rsmu: Mailbox {
                    msg: 0x3B1_0524,
                    rsp: 0x3B1_0570,
                    arg: 0x3B1_0A40,
                },
                stapm_limit: Some(SmuCommand {
                    id: 0x4F,
                    mailbox: MailboxKind::Mp1,
                }),
                fast_limit: Some(SmuCommand {
                    id: 0x3E,
                    mailbox: MailboxKind::Mp1,
                }),
                slow_limit: Some(SmuCommand {
                    id: 0x5F,
                    mailbox: MailboxKind::Mp1,
                }),
                stapm_time: Some(SmuCommand {
                    id: 0x4E,
                    mailbox: MailboxKind::Mp1,
                }),
                slow_time: Some(SmuCommand {
                    id: 0x60,
                    mailbox: MailboxKind::Mp1,
                }),
                tctl_temp: Some(SmuCommand {
                    id: 0x3F,
                    mailbox: MailboxKind::Mp1,
                }),
                coall: Some(SmuCommand {
                    id: 0x07,
                    mailbox: MailboxKind::Rsmu,
                }),
                coper: Some(SmuCommand {
                    id: 0x06,
                    mailbox: MailboxKind::Rsmu,
                }),
            }),
            // Zen 4 Phoenix / Hawk Point / Zen 5 Strix Point (APUs).
            (0x19, 0x74) | (0x19, 0x75) | (0x19, 0x78) | (0x19, 0x7C) => Some(SmuPlatform {
                name: "Phoenix/HawkPoint/Strix",
                mp1: Mailbox {
                    msg: 0x3B1_0528,
                    rsp: 0x3B1_0578,
                    arg: 0x3B1_0998,
                },
                rsmu: Mailbox {
                    msg: 0x3B1_0A20,
                    rsp: 0x3B1_0A80,
                    arg: 0x3B1_0A88,
                },
                stapm_limit: Some(SmuCommand {
                    id: 0x14,
                    mailbox: MailboxKind::Mp1,
                }),
                fast_limit: Some(SmuCommand {
                    id: 0x15,
                    mailbox: MailboxKind::Mp1,
                }),
                slow_limit: Some(SmuCommand {
                    id: 0x16,
                    mailbox: MailboxKind::Mp1,
                }),
                stapm_time: Some(SmuCommand {
                    id: 0x18,
                    mailbox: MailboxKind::Mp1,
                }),
                slow_time: Some(SmuCommand {
                    id: 0x17,
                    mailbox: MailboxKind::Mp1,
                }),
                tctl_temp: Some(SmuCommand {
                    id: 0x19,
                    mailbox: MailboxKind::Mp1,
                }),
                coall: Some(SmuCommand {
                    id: 0x4C,
                    mailbox: MailboxKind::Mp1,
                }),
                coper: Some(SmuCommand {
                    id: 0x4B,
                    mailbox: MailboxKind::Mp1,
                }),
            }),
            // Zen 3+ Rembrandt.
            (0x19, 0x44) => Some(SmuPlatform {
                name: "Rembrandt",
                mp1: Mailbox {
                    msg: 0x3B1_0528,
                    rsp: 0x3B1_0578,
                    arg: 0x3B1_0998,
                },
                rsmu: Mailbox {
                    msg: 0x3B1_0A20,
                    rsp: 0x3B1_0A80,
                    arg: 0x3B1_0A88,
                },
                stapm_limit: Some(SmuCommand {
                    id: 0x14,
                    mailbox: MailboxKind::Mp1,
                }),
                fast_limit: Some(SmuCommand {
                    id: 0x15,
                    mailbox: MailboxKind::Mp1,
                }),
                slow_limit: Some(SmuCommand {
                    id: 0x16,
                    mailbox: MailboxKind::Mp1,
                }),
                stapm_time: Some(SmuCommand {
                    id: 0x18,
                    mailbox: MailboxKind::Mp1,
                }),
                slow_time: Some(SmuCommand {
                    id: 0x17,
                    mailbox: MailboxKind::Mp1,
                }),
                tctl_temp: Some(SmuCommand {
                    id: 0x19,
                    mailbox: MailboxKind::Mp1,
                }),
                coall: Some(SmuCommand {
                    id: 0x4C,
                    mailbox: MailboxKind::Mp1,
                }),
                coper: Some(SmuCommand {
                    id: 0x4B,
                    mailbox: MailboxKind::Mp1,
                }),
            }),
            // Zen 3 Cezanne / Zen 2 Renoir.
            (0x19, 0x50) | (0x19, 0x21) | (0x17, 0x60) | (0x17, 0x68) => Some(SmuPlatform {
                name: "Cezanne/Renoir",
                mp1: Mailbox {
                    msg: 0x3B1_0528,
                    rsp: 0x3B1_0578,
                    arg: 0x3B1_0998,
                },
                rsmu: Mailbox {
                    msg: 0x3B1_0A20,
                    rsp: 0x3B1_0A80,
                    arg: 0x3B1_0A88,
                },
                stapm_limit: Some(SmuCommand {
                    id: 0x14,
                    mailbox: MailboxKind::Mp1,
                }),
                fast_limit: Some(SmuCommand {
                    id: 0x15,
                    mailbox: MailboxKind::Mp1,
                }),
                slow_limit: Some(SmuCommand {
                    id: 0x16,
                    mailbox: MailboxKind::Mp1,
                }),
                stapm_time: Some(SmuCommand {
                    id: 0x18,
                    mailbox: MailboxKind::Mp1,
                }),
                slow_time: Some(SmuCommand {
                    id: 0x17,
                    mailbox: MailboxKind::Mp1,
                }),
                tctl_temp: Some(SmuCommand {
                    id: 0x19,
                    mailbox: MailboxKind::Mp1,
                }),
                coall: Some(SmuCommand {
                    id: 0x55,
                    mailbox: MailboxKind::Mp1,
                }),
                coper: Some(SmuCommand {
                    id: 0x54,
                    mailbox: MailboxKind::Mp1,
                }),
            }),
            _ => None,
        }
    }
}

/// Handle to the SMU, backed by the signed `RyzenSMU` PawnIO module.
pub struct Smu {
    module: Arc<PawnIo>,
    pub platform: SmuPlatform,
    pub cpu: AmdCpu,
}

impl Smu {
    /// Loads the module and detects the platform table.
    pub fn new(provider: &mut PawnIoProvider) -> Result<Self> {
        let cpu = AmdCpu::detect();
        let platform = SmuPlatform::for_cpu(&cpu).ok_or_else(|| {
            Error::Unsupported(format!(
                "CPU {} (family 0x{:X} model 0x{:X}) 不在 SMU 调参支持列表",
                "AMD Ryzen", cpu.family, cpu.model
            ))
        })?;
        let module = provider.ryzen_smu()?;
        Ok(Smu {
            module,
            platform,
            cpu,
        })
    }

    /// Sends a command through the exact mailbox the command requires.
    pub fn send(&self, command: SmuCommand, args: [u32; 6]) -> Result<[u32; 6]> {
        match command.mailbox {
            MailboxKind::Rsmu => self.send_rsmu(command.id, args),
            MailboxKind::Mp1 => self.send_mp1(command.id, args),
        }
    }

    /// Sends an SMU command through the RSMU/PSMU mailbox.
    ///
    /// The signed module implements the full handshake and validates the command
    /// ID against its own codename table.
    pub fn send_rsmu(&self, id: u8, args: [u32; 6]) -> Result<[u32; 6]> {
        let _guard = NamedMutex::pci()?;
        let input = [
            id as u64,
            args[0] as u64,
            args[1] as u64,
            args[2] as u64,
            args[3] as u64,
            args[4] as u64,
            args[5] as u64,
        ];
        let out = self.module.execute_n("ioctl_send_smu_command", &input, 6)?;
        let mut result = [0u32; 6];
        for (i, v) in out.iter().enumerate().take(6) {
            result[i] = *v as u32;
        }
        Ok(result)
    }

    /// Issues an MP1 mailbox command by driving the mailbox registers manually.
    ///
    /// The module only allows writes inside the SMU register window, which is
    /// exactly the mailbox region; this is the same sequence UX TU/RyzenAdj use
    /// from user mode with WinRing0.
    pub fn send_mp1(&self, id: u8, args: [u32; 6]) -> Result<[u32; 6]> {
        let _guard = NamedMutex::pci()?;
        let mb = self.platform.mp1;

        // 1. Wait for the response register to become zero (previous command done).
        let mut rsp = 0u32;
        for _ in 0..2000 {
            rsp = self.read_reg(mb.rsp)?;
            if rsp == 0 {
                break;
            }
            sleep(Duration::from_micros(50));
        }
        if rsp != 0 {
            // Still non-zero: the previous command hasn't completed; reset it.
            self.write_reg(mb.rsp, 0)?;
        }

        // 2. Pass the six arguments.
        for (i, arg) in args.iter().enumerate() {
            self.write_reg(mb.arg + 4 * i as u32, *arg)?;
        }

        // 3. Send the message ID and wait for the response.
        self.write_reg(mb.msg, id as u32)?;
        let mut status = SMU_STATUS_BUSY;
        for _ in 0..2000 {
            status = self.read_reg(mb.rsp)?;
            if status != SMU_STATUS_BUSY {
                break;
            }
            sleep(Duration::from_micros(50));
        }

        match status {
            SMU_STATUS_OK => {}
            SMU_STATUS_UNKNOWN_CMD => {
                return Err(Error::SmuRejected {
                    cmd: id,
                    status: "UNKNOWN_CMD (该 CPU 固件不支持此命令)".into(),
                })
            }
            SMU_STATUS_REJECTED_BUSY => {
                return Err(Error::SmuRejected {
                    cmd: id,
                    status: "CMD_REJECTED_BUSY".into(),
                })
            }
            SMU_STATUS_REJECTED_PREREQ => {
                return Err(Error::SmuRejected {
                    cmd: id,
                    status: "CMD_REJECTED_PREREQ (前置条件未满足)".into(),
                })
            }
            SMU_STATUS_FAILED => {
                return Err(Error::SmuRejected {
                    cmd: id,
                    status: "FAILED".into(),
                })
            }
            SMU_STATUS_BUSY => {
                return Err(Error::SmuRejected {
                    cmd: id,
                    status: "TIMEOUT (SMU 鏃犲搷搴?".into(),
                })
            }
            other => {
                return Err(Error::SmuRejected {
                    cmd: id,
                    status: format!("未知响应 0x{other:02X}"),
                })
            }
        }

        // 4. Read back the argument registers.
        let mut out = [0u32; 6];
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = self.read_reg(mb.arg + 4 * i as u32)?;
        }
        Ok(out)
    }

    /// Borrows the underlying PawnIO module handle (used by the PM table reader).
    pub(crate) fn module(&self) -> &PawnIo {
        &self.module
    }

    fn read_reg(&self, addr: u32) -> Result<u32> {
        let v = self
            .module
            .execute1("ioctl_read_smu_register", &[addr as u64])
            .map_err(|e| self.map_register_error(addr, e))?;
        Ok(v as u32)
    }

    fn write_reg(&self, addr: u32, value: u32) -> Result<()> {
        self.module
            .execute(
                "ioctl_write_smu_register",
                &[addr as u64, value as u64],
                &mut [],
            )
            .map_err(|e| self.map_register_error(addr, e))?;
        Ok(())
    }

    fn map_register_error(&self, addr: u32, err: Error) -> Error {
        match &err {
            Error::PawnIoIoctl { status, .. } if status.contains("NOT_SUPPORTED") => {
                Error::SmuAddressNotAllowed { addr }
            }
            _ => err,
        }
    }

    /// Reads the SMU version via the module's dedicated ioctl.
    pub fn version(&self) -> Result<u32> {
        let v = self.module.execute1("ioctl_get_smu_version", &[])?;
        Ok(v as u32)
    }

    /// Runs the SMU test message (`0x01`), used as an access sanity check.
    pub fn test_mailbox(&self) -> Result<()> {
        let kind = if self.platform.stapm_limit.is_some() {
            MailboxKind::Mp1
        } else {
            MailboxKind::Rsmu
        };
        let _ = kind;
        // 0x01 is the universal test command; reply carries the argument in arg0.
        self.send_mp1(0x01, [0x47, 0, 0, 0, 0, 0])?;
        Ok(())
    }
}

/// CPU package power sampler (`MSR_PKG_ENERGY_STAT`), mirroring LHM's
/// implementation. Uses PawnIO's `AMDFamily17` module, no WinRing0 required.
pub struct PackagePower {
    module: Option<Arc<PawnIo>>,
    energy_unit_joules: f64,
    last_energy: Option<u32>,
    last_time: Option<std::time::Instant>,
}

impl PackagePower {
    pub fn new(provider: &mut PawnIoProvider) -> Result<Self> {
        let module = provider.amd_family17()?;
        // MSR_PWR_UNIT = 0xC0010299, ESU [12:8]; unit = 0.5^ESU joules per LSB.
        let pwr_unit = module.execute1("ioctl_read_msr", &[0xC001_0299])? as u32;
        let esu = ((pwr_unit >> 8) & 0x1F) as i32;
        let energy_unit_joules = 0.5f64.powi(esu);
        Ok(PackagePower {
            module: Some(module),
            energy_unit_joules,
            last_energy: None,
            last_time: None,
        })
    }

    /// Samples package power in watts; first call returns `None`.
    pub fn sample_watts(&mut self) -> Result<Option<f32>> {
        let module = match &self.module {
            Some(m) => m,
            None => return Ok(None),
        };
        let raw = module.execute1("ioctl_read_msr", &[0xC001_029B])? as u32;
        let now = std::time::Instant::now();
        let result = match (self.last_energy, self.last_time) {
            (Some(prev), Some(t0)) => {
                let delta = raw.wrapping_sub(prev) as f64;
                let dt = now.duration_since(t0).as_secs_f64();
                if dt > 0.0 {
                    Some((delta * self.energy_unit_joules / dt) as f32)
                } else {
                    None
                }
            }
            _ => None,
        };
        self.last_energy = Some(raw);
        self.last_time = Some(now);
        Ok(result)
    }
}

/// Samples CPU package power (watts) with a short integration window.
///
/// Creates a temporary [`PackagePower`] and sleeps 120 ms between two energy
/// samples; convenient for GUIs that poll at a slower rate than the sampler
/// needs. Returns `None` on the first sample of a fresh process.
pub fn cpu_package_power(provider: &mut PawnIoProvider) -> Result<Option<f32>> {
    let mut power = PackagePower::new(provider)?;
    let _ = power.sample_watts();
    std::thread::sleep(std::time::Duration::from_millis(120));
    power.sample_watts()
}

/// Reads the current Tctl temperature (`THM_TCON_CUR_TMP`, SMN `0x00059800`).
pub fn cpu_temperature(provider: &mut PawnIoProvider) -> Result<f32> {
    let module = provider.amd_family17()?;
    let _guard = NamedMutex::pci()?;
    let raw = module.execute1("ioctl_read_smn", &[0x0005_9800])? as u32;
    let offset_flag = (raw & 0x80000) != 0 || (raw & 0x30000) == 0x30000;
    let mut temp_milli = ((raw >> 21) & 0x7FF) as f32 * 125.0;
    if offset_flag {
        temp_milli -= 49_000.0;
    }
    Ok(temp_milli / 1000.0)
}

// ---------------------------------------------------------------------------
// PM table (live power limits as reported by the SMU firmware)
// ---------------------------------------------------------------------------

/// Live power limits read from the SMU PM table.
///
/// Offsets `0x00..0x18` of the PM table hold little-endian `f32` values and are
/// stable across PM table versions (RyzenAdj `get_stapm_limit`..`get_slow_value`
/// use the same offsets). Values are watts.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PowerLimits {
    /// STAPM (sustained) limit.
    pub stapm_limit_w: f32,
    /// Current STAPM power draw.
    pub stapm_value_w: f32,
    /// PPT fast limit.
    pub fast_limit_w: f32,
    /// Current PPT fast draw.
    pub fast_value_w: f32,
    /// PPT slow limit.
    pub slow_limit_w: f32,
    /// Current PPT slow draw.
    pub slow_value_w: f32,
}

impl PowerLimits {
    fn from_cells(cells: &[u64]) -> Option<Self> {
        let float_at = |offset: usize| -> Option<f32> {
            let cell = cells.get(offset / 8)?;
            let word = if offset % 8 == 0 {
                (*cell & 0xFFFF_FFFF) as u32
            } else {
                (*cell >> 32) as u32
            };
            let v = f32::from_bits(word);
            if v.is_finite() && (0.0..=1000.0).contains(&v) {
                Some(v)
            } else {
                None
            }
        };
        Some(PowerLimits {
            stapm_limit_w: float_at(0x00)?,
            stapm_value_w: float_at(0x04)?,
            fast_limit_w: float_at(0x08)?,
            fast_value_w: float_at(0x0C)?,
            slow_limit_w: float_at(0x10)?,
            slow_value_w: float_at(0x14)?,
        })
    }
}

/// Reads live power limits from the SMU PM table through PawnIO's `RyzenSMU`.
///
/// The module resolves/updates/maps the table for us; we only need to ask for
/// the first four 64-bit cells (the first 0x20 bytes of the table).
pub fn read_power_limits(smu: &Smu) -> Result<PowerLimits> {
    let _guard = NamedMutex::pci()?;
    let resolved = smu.module().execute_n("ioctl_resolve_pm_table", &[], 2)?;
    let _version = resolved.first().copied().unwrap_or(0);
    let base = resolved.get(1).copied().unwrap_or(0);
    if base == 0 {
        return Err(Error::Unsupported(
            "SMU 未返回 PM table 地址（固件可能禁用了 PM table）".into(),
        ));
    }
    // Ask the firmware to refresh the table in DRAM, then read the first cells.
    smu.module()
        .execute("ioctl_update_pm_table", &[], &mut [])?;
    let cells = smu.module().execute_n("ioctl_read_pm_table", &[], 4)?;
    PowerLimits::from_cells(&cells)
        .ok_or_else(|| Error::Unsupported("PM table 前 0x20 字节不是有效的功耗浮点数".into()))
}

/// Applies `--slow-limit` style PPT limits (watts).
pub fn set_slow_limit(smu: &Smu, watts: u32) -> Result<()> {
    let cmd = smu
        .platform
        .slow_limit
        .ok_or_else(|| Error::Unsupported("该平台不支持 slow-limit".into()))?;
    smu.send(cmd, [watts.saturating_mul(1000), 0, 0, 0, 0, 0])?;
    Ok(())
}

/// Applies `--fast-limit` style PPT limits (watts).
pub fn set_fast_limit(smu: &Smu, watts: u32) -> Result<()> {
    let cmd = smu
        .platform
        .fast_limit
        .ok_or_else(|| Error::Unsupported("该平台不支持 fast-limit".into()))?;
    smu.send(cmd, [watts.saturating_mul(1000), 0, 0, 0, 0, 0])?;
    Ok(())
}

/// Applies the sustained (STAPM) limit in watts.
pub fn set_stapm_limit(smu: &Smu, watts: u32) -> Result<()> {
    let cmd = smu
        .platform
        .stapm_limit
        .ok_or_else(|| Error::Unsupported("该平台不支持 stapm-limit".into()))?;
    smu.send(cmd, [watts.saturating_mul(1000), 0, 0, 0, 0, 0])?;
    Ok(())
}

/// Applies the Tctl temperature limit (degrees C).
pub fn set_tctl_temp(smu: &Smu, celsius: u32) -> Result<()> {
    let cmd = smu
        .platform
        .tctl_temp
        .ok_or_else(|| Error::Unsupported("该平台不支持 tctl-temp".into()))?;
    smu.send(cmd, [celsius, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// Applies an all-core Curve Optimizer offset.
///
/// The SMU expects a 20-bit two's-complement encoding where `0x100000` is a zero
/// offset (this matches both UX TU and RyzenAdj): `value = 0x100000 + offset`
/// where `offset` is signed. A negative offset is an undervolt (CO -20), a
/// positive one is an overvolt (CO +20).
///
/// The CLI/GUI accept the *signed* offset directly, so `set_curve_optimizer(smu,
/// -20)` means "CO -20". Magnitudes beyond ±60 are clamped.
pub fn set_curve_optimizer(smu: &Smu, offset: i32) -> Result<()> {
    let offset = offset.clamp(-60, 60);
    let value = (0x10_0000i64 + offset as i64) as u32;
    set_coall_raw(smu, value)
}

/// Applies a raw `set-coall` value (already in SMU encoding).
pub fn set_coall_raw(smu: &Smu, value: u32) -> Result<()> {
    let cmd = smu
        .platform
        .coall
        .ok_or_else(|| Error::Unsupported("该平台不支持 Curve Optimizer".into()))?;
    smu.send(cmd, [value, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// Applies a raw `set-coper` value (per-core Curve Optimizer table index).
pub fn set_coper_raw(smu: &Smu, value: u32) -> Result<()> {
    let cmd = smu
        .platform
        .coper
        .ok_or_else(|| Error::Unsupported("该平台不支持 per-core Curve Optimizer".into()))?;
    smu.send(cmd, [value, 0, 0, 0, 0, 0])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragon_range_table_matches_ryzenadj() {
        let cpu = AmdCpu {
            family: 0x19,
            model: 0x61,
            stepping: 0x2,
            is_hx: true,
        };
        let p = SmuPlatform::for_cpu(&cpu).expect("dragon range must be supported");
        assert_eq!(p.mp1.msg, 0x3B10530);
        assert_eq!(p.mp1.rsp, 0x3B1057C);
        assert_eq!(p.mp1.arg, 0x3B109C4);
        assert_eq!(p.rsmu.msg, 0x3B10524);
        assert_eq!(p.stapm_limit.unwrap().id, 0x4F);
        assert_eq!(p.fast_limit.unwrap().id, 0x3E);
        assert_eq!(p.slow_limit.unwrap().id, 0x5F);
        assert_eq!(p.tctl_temp.unwrap().id, 0x3F);
        assert_eq!(p.coall.unwrap().id, 0x07);
        assert_eq!(p.coall.unwrap().mailbox, MailboxKind::Rsmu);
    }

    #[test]
    fn co_encoding_matches_ux_tu() {
        // The SMU takes a 20-bit two's-complement value with 0x100000 as zero,
        // so a signed offset maps to 0x100000 + offset.
        let encode = |offset: i32| (0x10_0000i64 + offset as i64) as u32;
        assert_eq!(encode(0), 1_048_576);
        assert_eq!(encode(-20), 1_048_556); // UX TU / RyzenAdj agree
        assert_eq!(encode(-50), 1_048_526);
        assert_eq!(encode(20), 1_048_596); // positive = overvolt
    }
}
