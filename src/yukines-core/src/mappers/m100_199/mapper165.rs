//! Mapper 165 — Fire Emblem FD/FE latch CHR.
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].

use crate::error::EmuResult;
use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 165.
#[derive(Clone, Debug)]
pub struct M165 {
    latch: i32,
}

impl M165 {
    /// Creates the board.
    pub fn new(_cart: &CartData) -> M165 {
        M165 { latch: 0xFD }
    }
}

impl Mmc3Variant for M165 {
    fn map_chr_override(&mut self, core: &Mmc3Core, addr: u16) -> Option<(i32, bool)> {
        let page = (addr >> 10) as i32;
        let reg = if page < 4 {
            if self.latch == 0xFD {
                0
            } else {
                1
            }
        } else if self.latch == 0xFD {
            2
        } else {
            4
        };
        let v = i32::from(core.regs[reg]);
        if v == 0 {
            return Some((page & 3, true)); // 4 KiB CHR RAM bank 0
        }
        Some(((v >> 2) * 4 + (page & 3), false))
    }

    fn ppu_hook(&mut self, _core: &Mmc3Core, addr: u16) {
        if (addr & 0x1FF0) == 0x1FD0 {
            self.latch = 0xFD;
        } else if (addr & 0x1FF0) == 0x1FE0 {
            self.latch = 0xFE;
        }
    }

    fn on_power_on(&mut self, _core: &mut Mmc3Core, _cart: &mut CartData) {
        self.latch = 0xFD;
    }

    fn save_extra(&self, w: &mut StateWriter) {
        w.write_i32(self.latch);
    }

    fn load_extra(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.latch = r.read_i32()?;
        Ok(())
    }
}
