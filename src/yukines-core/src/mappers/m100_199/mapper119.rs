//! Mapper 119 — TQROM (CHR ROM plus 8 KiB CHR RAM).
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].

use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};

/// Mapper 119.
#[derive(Clone, Debug, Default)]
pub struct M119 {
    ram_select: bool,
}

impl Mmc3Variant for M119 {
    const TXROM_WRAM: bool = true;

    fn c_wrap(&mut self, _core: &Mmc3Core, _phys: i32, v: i32) -> i32 {
        self.ram_select = (v & 0x40) != 0;
        v & 0x3F
    }

    fn uses_chr_ram(&mut self, _core: &Mmc3Core, _bank: i32) -> bool {
        self.ram_select
    }
}
