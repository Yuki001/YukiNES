//! Mapper 296's outer banking and alternate mapper modes.

use crate::error::{EmuError, EmuResult};
use crate::mappers::common::nes2_mmc1::Nes2Mmc1Core;
use crate::savestate::{StateReader, StateWriter};
use crate::vt::VtRegFile;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Mmc3,
    Mmc1,
    Unrom,
    Cnrom,
}

pub(super) struct Mapper296 {
    pub mode: Mode,
    pub mmc1: Nes2Mmc1Core,
    pub latch: u8,
}

impl Default for Mapper296 {
    fn default() -> Self {
        Self {
            mode: Mode::Mmc3,
            mmc1: Nes2Mmc1Core::new(true, true),
            latch: 0,
        }
    }
}

impl Mapper296 {
    pub fn sync_registers(&mut self, regs: &mut VtRegFile) {
        self.mode = match regs.reg4100[0x1D] & 3 {
            0 => Mode::Mmc3,
            1 => Mode::Mmc1,
            2 => Mode::Unrom,
            _ => Mode::Cnrom,
        };
        let (lo, hi) = match self.mode {
            Mode::Mmc1 => (
                (self.mmc1.chr_bank(0) as u8) << 2,
                (self.mmc1.chr_bank(1) as u8) << 2,
            ),
            Mode::Cnrom => (self.latch << 3, (self.latch << 3) | 4),
            _ => return,
        };
        regs.reg2000[0x12..=0x17].copy_from_slice(&[hi, hi | 1, hi | 2, hi | 3, lo, lo | 2]);
    }

    pub fn prg16(&self) -> Option<[u32; 2]> {
        match self.mode {
            Mode::Mmc1 => Some([self.mmc1.prg_bank(0) as u32, self.mmc1.prg_bank(1) as u32]),
            Mode::Unrom => Some([u32::from(self.latch), 0xFF]),
            _ => None,
        }
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.write_bytes(&self.mmc1.reg);
        w.write_u8(self.mmc1.buffer);
        w.write_u8(self.mmc1.shift);
        w.write_u8(self.mmc1.filter);
        w.write_u8(self.latch);
    }

    pub fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        r.read_into(&mut self.mmc1.reg)?;
        self.mmc1.buffer = r.read_u8()?;
        self.mmc1.shift = r.read_u8()?;
        self.mmc1.filter = r.read_u8()?;
        self.latch = r.read_u8()?;
        if self.mmc1.shift >= 5 {
            return Err(EmuError::corrupt_state(
                "Invalid Mapper 296 MMC1 shift count.",
            ));
        }
        Ok(())
    }
}
