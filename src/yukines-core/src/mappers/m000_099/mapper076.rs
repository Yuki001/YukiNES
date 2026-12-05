//! Mapper 76 — Nihon-Bussan variant with 2 KiB CHR units.
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].

use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};

/// Mapper 76.
#[derive(Clone, Debug, Default)]
pub struct M76;

impl Mmc3Variant for M76 {
    fn map_chr_override(&mut self, core: &Mmc3Core, addr: u16) -> Option<(i32, bool)> {
        let unit = (addr >> 11) as usize;
        let bank2 = if (core.bank_select & 0x80) == 0 {
            i32::from(core.regs[2 + unit])
        } else {
            let reg = unit >> 1;
            (i32::from(core.regs[reg]) & !1) | (unit as i32 & 1)
        };
        Some((bank2 * 2 + i32::from((addr >> 10) & 1), false))
    }
}
