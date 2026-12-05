//! Mapper 250 — Data-line-connected MMC3.
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].

use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::rom::CartData;

/// Mapper 250.
#[derive(Clone, Debug, Default)]
pub struct M250;

impl M250 {
    fn remap(addr: u16) -> u16 {
        (addr & 0xE000) | ((addr & 0x400) >> 10)
    }
}

impl Mmc3Variant for M250 {
    fn cpu_write_override(
        &mut self,
        core: &mut Mmc3Core,
        cart: &mut CartData,
        addr: u16,
        _value: u8,
    ) -> bool {
        let na = Self::remap(addr);
        let nv = (addr & 0xFF) as u8;
        if na < 0xC000 {
            core.default_cmd_write(cart, na, nv);
        } else {
            core.irq_write(na, nv);
        }
        true
    }
}
