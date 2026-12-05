//! Mapper 74 — MMC3 with 2 KiB CHR RAM at banks 8/9.
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].

use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};

/// Mapper 74.
#[derive(Clone, Debug, Default)]
pub struct M74;

impl Mmc3Variant for M74 {
    fn uses_chr_ram(&mut self, _core: &Mmc3Core, bank: i32) -> bool {
        bank == 8 || bank == 9
    }
}
