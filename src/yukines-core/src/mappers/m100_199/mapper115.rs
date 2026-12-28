//! Mapper 115 — KN-658 board.
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].

use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant, positive_modulo};
use crate::rom::{CartData, RomQuirk};

fn prg_bank(cart: &CartData, bank: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index = (positive_modulo(bank, banks) * size as i32) as usize
        | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

/// Mapper 115.
#[derive(Clone, Debug, Default)]
pub struct M115 {
    direct_prg: bool,
}

impl M115 {
    fn prg_or(core: &Mmc3Core) -> i32 {
        (i32::from(core.exp[0]) & 0xF) | ((i32::from(core.exp[0]) >> 2) & 0x10)
    }
}

impl Mmc3Variant for M115 {
    fn peek_prg_override(
        &self,
        core: &Mmc3Core,
        cart: &CartData,
        addr: u16,
    ) -> Option<u8> {
        if addr >= 0x8000 && (core.exp[0] & 0x80) != 0 {
            let prg_or = Self::prg_or(core);
            if (core.exp[0] & 0x20) != 0 {
                return Some(prg_bank(cart, prg_or >> 1, 32768, addr));
            }
            return Some(prg_bank(cart, prg_or, 16384, addr));
        }
        None
    }

    fn p_wrap(&self, core: &Mmc3Core, v: i32) -> i32 {
        if self.direct_prg {
            v & core.prg_and
        } else {
            (v & 0x1F) | ((Self::prg_or(core) << 1) & !0x1F)
        }
    }

    fn c_wrap(&mut self, core: &Mmc3Core, _phys: i32, v: i32) -> i32 {
        v | (i32::from(core.exp[1]) << 8)
    }

    fn write_wram(&mut self, core: &mut Mmc3Core, _cart: &mut CartData, addr: u16, value: u8) {
        core.exp[usize::from(addr & 3)] = value;
    }

    fn read_wram(&self, core: &Mmc3Core, _cart: &CartData, addr: u16, _open_bus: u8) -> u8 {
        if (addr & 3) == 2 {
            core.exp[2]
        } else {
            0xFF
        }
    }

    fn on_power_on(&mut self, core: &mut Mmc3Core, cart: &mut CartData) {
        // The bilingual Rockman 5 expansion uses direct six-bit PRG
        // selection in MMC3 mode. Its low 256 KiB has no reset vector.
        self.direct_prg = cart.quirk == RomQuirk::DirectMmc3Prg;
        core.exp[2] = 0;
    }

    fn on_reset(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        // M115Reset only advances the protection value; it does not
        // reset the MMC3 register file.
        core.exp[2] = core.exp[2].wrapping_add(1);
    }
}
