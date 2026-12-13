//! Mapper 238 — UNL-603-5052.
//!
//! The board is an
//! MMC3 with a 128 KiB PRG mask plus a protection latch: both `$6000-$7FFF` and
//! `$5000-$5FFF` accesses store the 2-bit protection code (through the
//! `0x00/0x02/0x02/0x03` LUT), which is also what those windows read back.

use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::rom::CartData;

const M238_LUT: [u8; 4] = [0x00, 0x02, 0x02, 0x03];

/// Mapper 238.
#[derive(Clone, Debug, Default)]
pub struct M238;

impl Mmc3Variant for M238 {
    // $6000-7FFF is the prot register
    fn wram_enabled(&self) -> bool {
        false
    }

    fn p_wrap(&self, _core: &Mmc3Core, v: i32) -> i32 {
        // GenMMC3_Init(128, 256): PRGmask8 &= (128 >> 13) - 1
        v & 0x0F
    }

    fn read_exp(&mut self, core: &Mmc3Core, _cart: &CartData, _addr: u16) -> u8 {
        core.exp[0]
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn write_exp(&mut self, core: &mut Mmc3Core, _cart: &mut CartData, _addr: u16, value: u8) {
        core.exp[0] = M238_LUT[usize::from(value & 3)];
    }

    fn read_wram(&self, core: &Mmc3Core, _cart: &CartData, _addr: u16, _open_bus: u8) -> u8 {
        core.exp[0]
    }

    fn write_wram(&mut self, core: &mut Mmc3Core, _cart: &mut CartData, _addr: u16, value: u8) {
        core.exp[0] = M238_LUT[usize::from(value & 3)];
    }
}
