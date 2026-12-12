//! Shared state and capabilities for the VT console family.

use crate::bus::vt369::Vt369Bus;
use crate::rom::ConsoleKind;

pub mod palette;
pub(crate) mod ppu_ext;
pub mod vt1682;
pub(crate) mod vt32_apu;
pub(crate) mod vt32_cpu;
pub(crate) mod vt369_adpcm;
pub(crate) mod vt369_spu;

/// Required length of external VT369 firmware.
pub const VT369_BIOS_SIZE: usize = 4096;

/// Selects the VT369 sound coprocessor implementation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Vt369SoundMode {
    /// Execute the sound CPU firmware and emulate its hardware registers.
    #[default]
    Lle,
    /// Service supported sound firmware protocols through shared RAM.
    Hle,
}

pub(crate) fn vt369_rom_byte(prg: &[u8], addr: usize) -> u8 {
    prg.get(addr & (prg.len().next_power_of_two() - 1))
        .copied()
        .unwrap_or(0xFF)
}

pub(crate) fn vt369_outer8k(mapper: u16, regs: &VtRegFile) -> usize {
    if mapper == 425 {
        usize::from(regs.reg4100[0xE6]) << 12
    } else {
        0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VtCapabilities {
    pub ram_4k: bool,
    pub onebus_ppu: bool,
    pub bpp4_ext_palette: bool,
    pub vt03_palette: bool,
    pub vt32_palette: bool,
    pub vt369_palette: bool,
    pub dual_apu: bool,
    pub vt32_adpcm_alu: bool,
    pub vt369_spu_and_modes: bool,
}

impl VtCapabilities {
    pub const fn for_console(kind: ConsoleKind) -> Self {
        use ConsoleKind::{Vt02, Vt03, Vt09, Vt32, Vt369};
        Self {
            ram_4k: matches!(kind, Vt09 | Vt32 | Vt369),
            onebus_ppu: kind.is_onebus_vt(),
            bpp4_ext_palette: matches!(kind, Vt03 | Vt09 | Vt32 | Vt369),
            vt03_palette: matches!(kind, Vt03 | Vt09),
            vt32_palette: matches!(kind, Vt32),
            vt369_palette: matches!(kind, Vt369),
            dual_apu: matches!(kind, Vt02 | Vt03 | Vt09),
            vt32_adpcm_alu: matches!(kind, Vt32),
            vt369_spu_and_modes: matches!(kind, Vt369),
        }
    }
}

/// Source of a VT pattern-table access.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VtChrAccess {
    #[default]
    Cpu2007,
    Bg,
    Sprite,
}

/// Shared OneBus registers owned by the CPU bus.
pub struct VtRegFile {
    pub reg2000: [u8; 256],
    pub reg4100: [u8; 256],
    pub relative8k: u16,
    /// Nibble levels supplied by the four expansion-port inputs.
    pub gpio_inputs: [u8; 4],
    /// VT32's active opcode transform and the deferred write to $411E.
    pub(crate) vt32_encryption: Option<vt32_cpu::Vt32Encryption>,
    pub(crate) vt369: Option<Box<Vt369Bus>>,
}

// Debugging and equality describe the shared register file. The
// attached VT369 coprocessor has its own VTM4 state representation.
impl std::fmt::Debug for VtRegFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VtRegFile")
            .field("reg2000", &self.reg2000)
            .field("reg4100", &self.reg4100)
            .field("relative8k", &self.relative8k)
            .field("gpio_inputs", &self.gpio_inputs)
            .field("vt32_encryption", &self.vt32_encryption)
            .finish_non_exhaustive()
    }
}

impl PartialEq for VtRegFile {
    fn eq(&self, other: &Self) -> bool {
        self.reg2000 == other.reg2000
            && self.reg4100 == other.reg4100
            && self.relative8k == other.relative8k
            && self.gpio_inputs == other.gpio_inputs
            && self.vt32_encryption == other.vt32_encryption
    }
}

impl Eq for VtRegFile {}

impl Default for VtRegFile {
    fn default() -> Self {
        Self {
            reg2000: [0; 256],
            reg4100: [0; 256],
            relative8k: 0,
            gpio_inputs: [0; 4],
            vt32_encryption: None,
            vt369: None,
        }
    }
}

impl VtRegFile {
    pub(crate) fn for_console(kind: ConsoleKind) -> Self {
        Self {
            vt32_encryption: (kind == ConsoleKind::Vt32).then(vt32_cpu::Vt32Encryption::default),
            ..Self::default()
        }
    }

    pub(crate) fn read_gpio(&self, pair: usize) -> u8 {
        let mode = self.reg4100[0x0D] >> (pair * 4);
        let lo = if mode & 3 == 2 {
            self.gpio_inputs[pair * 2] & 15
        } else {
            15
        };
        let hi = if mode & 12 == 8 {
            self.gpio_inputs[pair * 2 + 1] & 15
        } else {
            15
        };
        lo | (hi << 4)
    }

    /// Refreshes the 12-bit PRG/CHR base after mapper and CPU register writes.
    pub fn update_relative8k(&mut self) {
        self.relative8k = self.reg4100[0x60] as u16 | (((self.reg4100[0x61] as u16) << 8) & 0x0F00);
    }
}
