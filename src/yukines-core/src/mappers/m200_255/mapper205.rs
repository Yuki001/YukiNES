//! Mapper 205 — BMC-JC-016-2 multicart.
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].

use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::rom::CartData;

/// Mapper 205.
#[derive(Clone, Debug, Default)]
pub struct M205;

impl Mmc3Variant for M205 {
    fn p_wrap(&self, core: &Mmc3Core, v: i32) -> i32 {
        let mask = if (core.exp[0] & 0x02) != 0 { 0x0F } else { 0x1F };
        (i32::from(core.exp[0]) << 4) | (v & mask)
    }

    fn c_wrap(&mut self, core: &Mmc3Core, _phys: i32, v: i32) -> i32 {
        let mask = if (core.exp[0] & 0x02) != 0 { 0x7F } else { 0xFF };
        (i32::from(core.exp[0]) << 7) | (v & mask)
    }

    fn write_wram(&mut self, core: &mut Mmc3Core, _cart: &mut CartData, _addr: u16, value: u8) {
        core.exp[0] = value;
    }

    fn on_power_on(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.exp[0] = 0;
    }

    fn on_reset(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.exp[0] = 0;
    }
}
