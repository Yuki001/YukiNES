//! Mapper 192 — MMC3 variant whose CHR RAM window is bank numbers 8-11.
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].

use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};

/// Mapper 192.
#[derive(Clone, Debug, Default)]
pub struct M192;

impl Mmc3Variant for M192 {
    fn uses_chr_ram(&mut self, _core: &Mmc3Core, bank: i32) -> bool {
        (8..=0xB).contains(&bank)
    }
}
