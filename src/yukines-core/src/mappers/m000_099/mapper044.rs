//! Mapper 44 — Kaijuu Monogatari multicart.
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].

use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::rom::CartData;

/// Mapper 44.
#[derive(Clone, Debug, Default)]
pub struct M44;

impl Mmc3Variant for M44 {
    fn p_wrap(&self, core: &Mmc3Core, v: i32) -> i32 {
        let mask = if core.exp[0] >= 6 { 0x1F } else { 0x0F };
        (v & mask) | (i32::from(core.exp[0]) << 4)
    }

    fn c_wrap(&mut self, core: &Mmc3Core, _phys: i32, v: i32) -> i32 {
        let v = if core.exp[0] < 6 { v & 0x7F } else { v };
        v | (i32::from(core.exp[0]) << 7)
    }

    fn cmd_write(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        if addr >= 0xA000 && (addr & 1) != 0 {
            core.exp[0] = value & 7;
        } else {
            core.default_cmd_write(cart, addr, value);
        }
    }

    fn on_power_on(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.exp[0] = 0;
    }

    fn on_reset(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.exp[0] = 0;
    }
}
