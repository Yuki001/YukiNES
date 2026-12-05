//! Mapper 197 — Sintax MMC3 variant with 2 KiB CHR units.
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].

use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::rom::CartData;

/// Mapper 197.
#[derive(Clone, Debug, Default)]
pub struct M197 {
    /// NES 2.0 submapper.
    pub submapper: u8,
}

impl M197 {
    fn apply(&self, banks: &mut [i32; 8], core: &Mmc3Core, source: i32, value: i32) {
        let target = match self.submapper {
            1 => match source {
                0x0800 => 0x0000,
                0x0C00 => 0x0800,
                0x1800 => 0x1000,
                0x1C00 => 0x1800,
                _ => -1,
            },
            2 => match source {
                0x0000 => 0x0000,
                0x0C00 => 0x0800,
                0x1000 => 0x1000,
                0x1C00 => 0x1800,
                _ => -1,
            },
            _ => match source {
                0x0000 => 0x0000,
                0x0400 => 0x0800,
                0x1000 => 0x1000,
                0x1400 => 0x1800,
                _ => -1,
            },
        };
        if target < 0 {
            return;
        }
        let mut value = value;
        if self.submapper == 3 {
            value |= (i32::from(core.exp[0]) << 7) & 0x100;
        }
        let slot = (target >> 10) as usize;
        banks[slot] = value * 2;
        banks[slot + 1] = value * 2 + 1;
    }
}

impl Mmc3Variant for M197 {
    fn map_chr_override(&mut self, core: &Mmc3Core, addr: u16) -> Option<(i32, bool)> {
        let mut banks = [0i32; 8];
        let cbase = (core.bank_select & 0x80) << 5;
        let r = core.regs;
        self.apply(&mut banks, core, cbase, i32::from(r[0]) & !1);
        self.apply(&mut banks, core, cbase ^ 0x400, i32::from(r[0]) | 1);
        self.apply(&mut banks, core, cbase ^ 0x800, i32::from(r[1]) & !1);
        self.apply(&mut banks, core, cbase ^ 0xC00, i32::from(r[1]) | 1);
        self.apply(&mut banks, core, cbase ^ 0x1000, i32::from(r[2]));
        self.apply(&mut banks, core, cbase ^ 0x1400, i32::from(r[3]));
        self.apply(&mut banks, core, cbase ^ 0x1800, i32::from(r[4]));
        self.apply(&mut banks, core, cbase ^ 0x1C00, i32::from(r[5]));
        Some((banks[(addr >> 10) as usize], false))
    }

    fn p_wrap(&self, core: &Mmc3Core, v: i32) -> i32 {
        if self.submapper == 3 {
            let mask = if (core.exp[0] & 8) == 0 { 0x1F } else { 0x0F };
            return (v & mask) | (i32::from(core.exp[0]) << 4);
        }
        v
    }

    fn write_wram(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        if self.submapper == 3 {
            if (core.a001b & 0x80) != 0 {
                core.exp[0] = value;
            }
            return;
        }
        let index = usize::from(addr & 0x1FFF);
        if index < cart.wram.len() {
            cart.wram[index] = value;
        }
    }

    fn on_power_on(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        if self.submapper == 3 {
            core.exp[0] = 0;
        }
    }

    fn on_reset(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        if self.submapper == 3 {
            core.exp[0] = 0;
        }
    }
}
