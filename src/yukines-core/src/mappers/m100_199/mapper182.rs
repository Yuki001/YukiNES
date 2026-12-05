//! Mapper 182 — Scrambled write-address decoding.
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

const LUT_ADDRESS: [u16; 8] = [0xA001, 0xA000, 0x8000, 0xC000, 0x8001, 0xC001, 0xE000, 0xE001];
const LUT_INDEX: [u8; 8] = [0, 3, 1, 5, 6, 7, 2, 4];

/// Mapper 182.
#[derive(Clone, Debug, Default)]
pub struct M182;

impl M182 {
    fn prg_and(core: &Mmc3Core) -> i32 {
        if (core.exp[1] & 0x20) != 0 {
            0x1F
        } else {
            0x0F
        }
    }

    fn prg_or(core: &Mmc3Core) -> i32 {
        (if (core.exp[1] & 0x02) != 0 { 0x10 } else { 0 })
            | (if (core.exp[1] & 0x10) != 0 { 0x20 } else { 0 })
    }

    fn chr_and(core: &Mmc3Core) -> i32 {
        if (core.exp[1] & 0x40) != 0 {
            0xFF
        } else {
            0x7F
        }
    }

    fn chr_or(core: &Mmc3Core) -> i32 {
        (if (core.exp[1] & 0x02) != 0 { 0x80 } else { 0 })
            | (if (core.exp[1] & 0x10) != 0 { 0x100 } else { 0 })
    }
}

impl Mmc3Variant for M182 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn p_wrap(&self, core: &Mmc3Core, v: i32) -> i32 {
        let and = Self::prg_and(core);
        (v & and) | (Self::prg_or(core) & !and)
    }

    fn c_wrap(&mut self, core: &Mmc3Core, _phys: i32, v: i32) -> i32 {
        let and = Self::chr_and(core);
        (v & and) | (Self::chr_or(core) & !and)
    }

    fn cpu_read_override(
        &mut self,
        core: &Mmc3Core,
        cart: &CartData,
        addr: u16,
    ) -> Option<u8> {
        if (core.exp[0] & 0x80) != 0 {
            if (core.exp[0] & 0x20) != 0 {
                return Some(prg_bank(cart, i32::from(core.exp[0]) >> 1, 32768, addr));
            }
            return Some(prg_bank(cart, i32::from(core.exp[0]), 16384, addr));
        }
        None
    }

    fn write_wram(&mut self, core: &mut Mmc3Core, _cart: &mut CartData, addr: u16, value: u8) {
        // writeReg: locked once reg[1] bit 0 is set; no WRAM on this board
        if (core.exp[1] & 0x01) == 0 {
            core.exp[usize::from(addr & 3)] = value;
        }
    }

    fn cpu_write_override(
        &mut self,
        core: &mut Mmc3Core,
        cart: &mut CartData,
        addr: u16,
        value: u8,
    ) -> bool {
        let na = LUT_ADDRESS[((addr >> 12) & 6) as usize | usize::from(addr & 1)];
        let nv = if (addr & 0xE001) == 0xA000 {
            LUT_INDEX[(value & 7) as usize]
        } else {
            value
        };
        if na < 0xC000 {
            core.default_cmd_write(cart, na, nv);
        } else {
            core.irq_write(na, nv);
        }
        true
    }
}
