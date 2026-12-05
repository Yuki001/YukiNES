//! Mapper 189 — MMC3 with a 32 KiB PRG mode driven by EXPREGS.
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].

use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant, positive_modulo};
use crate::rom::CartData;

fn prg_bank(cart: &CartData, bank: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index = (positive_modulo(bank, banks) * size as i32) as usize
        | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

/// Mapper 189.
#[derive(Clone, Debug, Default)]
pub struct M189;

impl Mmc3Variant for M189 {
    fn cpu_read_override(
        &mut self,
        core: &Mmc3Core,
        cart: &CartData,
        addr: u16,
    ) -> Option<u8> {
        if addr >= 0x8000 {
            return Some(prg_bank(cart, i32::from(core.exp[0]) & 7, 32768, addr));
        }
        None
    }

    fn write_wram(&mut self, core: &mut Mmc3Core, _cart: &mut CartData, addr: u16, value: u8) {
        if addr >= 0x4120 {
            core.exp[0] = value | (value >> 4);
        }
    }

    fn write_exp(&mut self, core: &mut Mmc3Core, _cart: &mut CartData, _addr: u16, value: u8) {
        // M189Write covers $4120-$7FFF
        core.exp[0] = value | (value >> 4);
    }
}
