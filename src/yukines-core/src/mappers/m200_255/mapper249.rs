//! Mapper 249 — Scrambled-bank multicart.
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].

use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::rom::CartData;

/// Mapper 249.
#[derive(Clone, Debug, Default)]
pub struct M249;

impl Mmc3Variant for M249 {
    fn p_wrap(&self, core: &Mmc3Core, v: i32) -> i32 {
        if (core.exp[0] & 0x2) == 0 {
            return v;
        }
        let mut x = v;
        if x < 0x20 {
            x = (x & 1) | ((x >> 3) & 2) | ((x >> 1) & 4) | ((x << 2) & 8) | ((x << 2) & 0x10);
        } else {
            x -= 0x20;
            x = (x & 3)
                | ((x >> 1) & 4)
                | ((x >> 4) & 8)
                | ((x >> 2) & 0x10)
                | ((x << 3) & 0x20)
                | ((x << 2) & 0xC0);
        }
        x
    }

    fn c_wrap(&mut self, core: &Mmc3Core, _phys: i32, v: i32) -> i32 {
        if (core.exp[0] & 0x2) != 0 {
            return (v & 3)
                | ((v >> 1) & 4)
                | ((v >> 4) & 8)
                | ((v >> 2) & 0x10)
                | ((v << 3) & 0x20)
                | ((v << 2) & 0xC0);
        }
        v
    }

    fn write_exp(&mut self, core: &mut Mmc3Core, _cart: &mut CartData, addr: u16, value: u8) {
        if addr == 0x5000 {
            core.exp[0] = value;
        }
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn read_exp(&mut self, _core: &Mmc3Core, _cart: &CartData, _addr: u16) -> u8 {
        0xFF
    }

    fn on_power_on(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.exp[0] = 0;
    }
}
