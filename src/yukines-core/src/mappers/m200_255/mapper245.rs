//! Mapper 245 — Yong Zhe Dou E Long.
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].

use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::rom::CartData;

/// Mapper 245.
#[derive(Clone, Debug, Default)]
pub struct M245 {
    /// `Cart.ChrIsRam` (the CHR-RAM boards keep the identity 8 KiB mapping).
    pub chr_is_ram: bool,
}

impl Mmc3Variant for M245 {
    fn c_wrap(&mut self, _core: &Mmc3Core, phys: i32, v: i32) -> i32 {
        if self.chr_is_ram {
            phys >> 10
        } else {
            v & 7
        }
    }

    fn p_wrap(&self, core: &Mmc3Core, v: i32) -> i32 {
        (v & 0x3F) | ((i32::from(core.exp[0]) & 2) << 5)
    }

    fn cmd_write(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        let old = core.bank_select;
        core.default_cmd_write(cart, addr, value);
        match addr & 0xE001 {
            0x8000 => {
                if ((old ^ core.bank_select) & 0x80) != 0 {
                    core.exp[0] = core.regs[5];
                }
            }
            0x8001 => {
                let index = (core.bank_select & 7) as usize;
                if index > 5 {
                    return;
                }
                core.exp[0] = if index < 2 { value | 1 } else { value };
            }
            _ => {}
        }
    }

    fn on_power_on(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.exp[0] = core.regs[5];
    }

    fn on_reset(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.exp[0] = core.regs[5];
    }
}
