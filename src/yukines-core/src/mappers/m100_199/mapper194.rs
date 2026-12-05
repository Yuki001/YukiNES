//! Mapper 194 — MMC3 variant whose CHR RAM window is bank numbers 0-1.
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].

use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};

/// Mapper 194.
#[derive(Clone, Debug, Default)]
pub struct M194;

impl Mmc3Variant for M194 {
    fn uses_chr_ram(&mut self, _core: &Mmc3Core, bank: i32) -> bool {
        bank <= 1
    }
}
