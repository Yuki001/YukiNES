//! Mapper 47 — Super Spike V'Ball + Nintendo World Cup.
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].

use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::rom::CartData;

/// Mapper 47.
#[derive(Clone, Debug, Default)]
pub struct M47 {
    /// NES 2.0 submapper (0 = legacy behaviour).
    pub submapper: u8,
}

impl Mmc3Variant for M47 {
    fn p_wrap(&self, core: &Mmc3Core, v: i32) -> i32 {
        (v & 0xF) | (i32::from(core.exp[0]) << 4)
    }

    fn c_wrap(&mut self, core: &Mmc3Core, _phys: i32, v: i32) -> i32 {
        (v & 0x7F) | (i32::from(core.exp[0]) << 7)
    }

    fn write_wram(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        if self.submapper == 0 || (core.exp[0] & 0x80) == 0 {
            core.exp[0] = value;
        }
        let index = usize::from(addr & 0x1FFF);
        if index < cart.wram.len() {
            cart.wram[index] = value;
        }
    }

    fn on_power_on(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.exp[0] = 0;
    }

    fn on_reset(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.exp[0] = 0;
    }
}
