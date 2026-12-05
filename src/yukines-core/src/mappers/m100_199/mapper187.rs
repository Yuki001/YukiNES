//! Mapper 187 — MMC3 with EXPREGS PRG modes and protection.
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

const PROT_187: [u8; 4] = [0x83, 0x83, 0x42, 0x00];

/// Mapper 187.
#[derive(Clone, Debug, Default)]
pub struct M187;

impl Mmc3Variant for M187 {
    fn has_exp_reads(&self) -> bool {
        true
    }

    fn cpu_read_override(
        &mut self,
        core: &Mmc3Core,
        cart: &CartData,
        addr: u16,
    ) -> Option<u8> {
        if addr >= 0x8000 && (core.exp[0] & 0x80) != 0 {
            let bank = i32::from(core.exp[0]) & 0x1F;
            if (core.exp[0] & 0x20) != 0 {
                let b = if (core.exp[0] & 0x40) != 0 {
                    bank >> 2
                } else {
                    bank >> 1
                };
                return Some(prg_bank(cart, b, 32768, addr));
            }
            return Some(prg_bank(cart, bank, 16384, addr));
        }
        None
    }

    fn p_wrap(&self, _core: &Mmc3Core, v: i32) -> i32 {
        v & 0x3F
    }

    fn c_wrap(&mut self, core: &Mmc3Core, phys: i32, v: i32) -> i32 {
        if (phys & 0x1000) == ((core.bank_select & 0x80) << 5) {
            v | 0x100
        } else {
            v
        }
    }

    fn write_wram(&mut self, core: &mut Mmc3Core, _cart: &mut CartData, addr: u16, value: u8) {
        if addr == 0x6000 {
            core.exp[0] = value;
        }
    }

    fn write_exp(&mut self, core: &mut Mmc3Core, _cart: &mut CartData, addr: u16, value: u8) {
        // M187WriteLo covers $5000-$6FFF
        if addr == 0x5000 {
            core.exp[0] = value;
        }
    }

    fn read_exp(&mut self, core: &Mmc3Core, _cart: &CartData, addr: u16) -> u8 {
        if addr < 0x6000 {
            PROT_187[usize::from(core.exp[1] & 3)]
        } else {
            0xFF
        }
    }

    fn cmd_write(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        match addr {
            0x8000 => {
                core.exp[1] = 1;
                core.default_cmd_write(cart, addr, value);
            }
            0x8001 => {
                if core.exp[1] != 0 {
                    core.default_cmd_write(cart, addr, value);
                }
            }
            _ => core.default_cmd_write(cart, addr, value),
        }
    }
}
