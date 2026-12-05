//! Mapper 12 — MMC3 with an EXPREGS CHR-bank extension.
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].

use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::rom::CartData;

/// Mapper 12.
#[derive(Clone, Debug, Default)]
pub struct M12;

impl Mmc3Variant for M12 {
    fn has_exp_reads(&self) -> bool {
        true
    }

    fn c_wrap(&mut self, core: &Mmc3Core, phys: i32, v: i32) -> i32 {
        ((i32::from(core.exp[((phys & 0x1000) >> 12) as usize])) << 8) | v
    }

    fn write_exp(&mut self, core: &mut Mmc3Core, _cart: &mut CartData, addr: u16, value: u8) {
        if addr < 0x4100 {
            return;
        }
        core.exp[0] = value & 0x01;
        core.exp[1] = (value & 0x10) >> 4;
    }

    fn read_exp(&mut self, core: &Mmc3Core, _cart: &CartData, addr: u16) -> u8 {
        if addr >= 0x4100 {
            core.exp[2]
        } else {
            0xFF
        }
    }

    fn on_power_on(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.exp[0] = 0;
        core.exp[1] = 0;
        core.exp[2] = 1;
    }

    fn on_reset(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.exp[0] = 0;
        core.exp[1] = 0;
        core.exp[2] ^= 1;
    }
}
