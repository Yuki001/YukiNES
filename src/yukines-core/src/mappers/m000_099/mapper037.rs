//! Mapper 37 — SMB + Tetris + Nintendo World Cup multicart.
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].

use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::rom::CartData;

/// Mapper 37.
#[derive(Clone, Debug, Default)]
pub struct M37;

impl Mmc3Variant for M37 {
    fn p_wrap(&self, core: &Mmc3Core, v: i32) -> i32 {
        let mask = if core.exp[0] != 2 { 0x7 } else { 0xF };
        (v & mask) | (i32::from(core.exp[0]) << 3)
    }

    fn c_wrap(&mut self, core: &Mmc3Core, _phys: i32, v: i32) -> i32 {
        (v & 0x7F) | (i32::from(core.exp[0]) << 6)
    }

    fn write_wram(&mut self, core: &mut Mmc3Core, _cart: &mut CartData, _addr: u16, value: u8) {
        core.exp[0] = (value & 6) >> 1;
    }

    fn on_power_on(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.exp[0] = 0;
    }

    fn on_reset(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.exp[0] = 0;
    }
}
