//! Mapper 215 — UNL-8237 / UNL-8237A.
//!
//! The board layers a
//! per-game address/register permutation and protection LUT over a stock MMC3:
//! `$5000`/`$5001`/`$5002`/`$5007` hold the outer registers, `$5000-$5FFF` reads
//! return the protection table entry, and `exp[2]` selects the write permutation.
//!
//! Submapper 1 (8237A) widens the outer PRG/CHR bits by one.

use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::rom::CartData;

fn prg_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index = (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

const M215_REG_PERM: [[u8; 8]; 8] = [
    [0, 1, 2, 3, 4, 5, 6, 7],
    [0, 2, 6, 1, 7, 3, 4, 5],
    [0, 5, 4, 1, 7, 2, 6, 3], // unused
    [0, 6, 3, 7, 5, 2, 4, 1],
    [0, 2, 5, 3, 6, 1, 7, 4],
    [0, 1, 2, 3, 4, 5, 6, 7], // empty
    [0, 1, 2, 3, 4, 5, 6, 7], // empty
    [0, 1, 2, 3, 4, 5, 6, 7], // empty
];

const M215_ADR_PERM: [[u8; 8]; 8] = [
    [0, 1, 2, 3, 4, 5, 6, 7],
    [3, 2, 0, 4, 1, 5, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7], // unused
    [5, 0, 1, 2, 3, 7, 6, 4],
    [3, 1, 0, 5, 2, 4, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7], // empty
    [0, 1, 2, 3, 4, 5, 6, 7], // empty
    [0, 1, 2, 3, 4, 5, 6, 7], // empty
];

const M215_PROT: [[u8; 8]; 8] = [
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00], // 0 Super Hang-On
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x00], // 1 Monkey King
    [0x00, 0x00, 0x00, 0x00, 0x03, 0x04, 0x00, 0x00], // 2
    [0x00, 0x00, 0x00, 0x01, 0x00, 0x04, 0x05, 0x00], // 3
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00], // 4
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00], // 5
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00], // 6
    [0x00, 0x00, 0x00, 0x01, 0x02, 0x04, 0x0F, 0x00], // 7 (default)
];

/// Mapper 215.
#[derive(Clone, Debug, Default)]
pub struct M215 {
    /// NES 2.0 submapper (1 = 8237A).
    pub submapper: u8,
}

impl M215 {
    fn outer_prg(&self, core: &Mmc3Core) -> i32 {
        let mut outer = (i32::from(core.exp[1]) & 3) << 5;
        if self.submapper == 1 {
            outer |= (i32::from(core.exp[1]) & 8) << 4;
        }
        outer
    }
}

impl Mmc3Variant for M215 {
    // no WRAM on this board
    fn wram_enabled(&self) -> bool {
        false
    }

    fn read_wram(&self, _core: &Mmc3Core, _cart: &CartData, _addr: u16, _open_bus: u8) -> u8 {
        0xFF
    }

    // writes dropped
    fn write_wram(&mut self, _core: &mut Mmc3Core, _cart: &mut CartData, _addr: u16, _v: u8) {}

    fn has_exp_reads(&self) -> bool {
        true
    }

    // UNL8237ProtRead
    fn read_exp(&mut self, core: &Mmc3Core, _cart: &CartData, addr: u16) -> u8 {
        (M215_PROT[usize::from(core.exp[3] & 7)][usize::from(addr & 7)] & 0x0F) | 0x50
    }

    fn write_exp(&mut self, core: &mut Mmc3Core, _cart: &mut CartData, addr: u16, value: u8) {
        match addr & 0xF007 {
            0x5000 => core.exp[0] = value,
            0x5001 => core.exp[1] = value,
            0x5002 => core.exp[3] = value,
            0x5007 => core.exp[2] = value,
            _ => {}
        }
    }

    fn on_power_on(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        // power-on defaults (UNL8237Power)
        core.exp[0] = 0;
        core.exp[1] = 0x0F;
        core.exp[2] = 0;
        core.exp[3] = 7;
    }

    /// `UNL8237Reset`: the outer/protection registers go back to their
    /// power-on defaults (the MMC3 register file is reset by the board).
    fn on_reset(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.exp[0] = 0;
        core.exp[1] = 0x0F;
        core.exp[2] = 0;
        core.exp[3] = 7;
    }

    fn peek_prg_override(
        &self,
        core: &Mmc3Core,
        cart: &CartData,
        addr: u16,
    ) -> Option<u8> {
        if addr < 0x8000 {
            return None;
        }
        if (core.exp[0] & 0x80) != 0 {
            // NROM mode
            let outer = self.outer_prg(core);
            let bank = if (core.exp[0] & 0x40) != 0 {
                (outer >> 1) | (i32::from(core.exp[0]) & 0x7) | ((i32::from(core.exp[1]) & 0x10) >> 1)
            } else {
                (outer >> 1) | (i32::from(core.exp[0]) & 0xF)
            };
            if (core.exp[0] & 0x20) != 0 {
                return Some(prg_page(cart, bank >> 1, 32768, addr));
            }
            return Some(prg_page(cart, bank, 16384, addr));
        }
        None
    }

    fn p_wrap(&self, core: &Mmc3Core, v: i32) -> i32 {
        let outer = self.outer_prg(core);
        if (core.exp[0] & 0x40) != 0 {
            return outer | (v & 0x0F) | (i32::from(core.exp[1]) & 0x10);
        }
        outer | (v & 0x1F)
    }

    fn c_wrap(&mut self, core: &Mmc3Core, _phys: i32, v: i32) -> i32 {
        let outer = if self.submapper == 1 {
            (i32::from(core.exp[1]) & 0xE) << 7
        } else {
            (i32::from(core.exp[1]) & 0xC) << 6
        };
        if (core.exp[0] & 0x40) != 0 {
            return outer | (v & 0x7F) | ((i32::from(core.exp[1]) & 0x20) << 2);
        }
        outer | v
    }

    fn cpu_write_override(
        &mut self,
        core: &mut Mmc3Core,
        cart: &mut CartData,
        addr: u16,
        value: u8,
    ) -> bool {
        if addr < 0x8000 {
            return false;
        }
        let adr = M215_ADR_PERM[usize::from(core.exp[2] & 7)]
            [usize::from(((addr >> 12) & 6) | (addr & 1))];
        let na = (u16::from(adr & 1)) | (u16::from(adr & 6) << 12) | 0x8000;
        if adr < 4 {
            let mut dat = value;
            if adr == 0 {
                dat = (dat & 0xC0) | M215_REG_PERM[usize::from(core.exp[2] & 7)][usize::from(dat & 7)];
            }
            core.default_cmd_write(cart, na, dat);
        } else {
            core.irq_write(na, value);
        }
        true
    }
}
