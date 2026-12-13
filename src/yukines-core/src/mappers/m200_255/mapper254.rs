//! Mapper 254 — PRG-bank-XORed WRAM reads.
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].

use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::rom::CartData;

/// Mapper 254.
#[derive(Clone, Debug, Default)]
pub struct M254;

impl Mmc3Variant for M254 {
    fn on_reset(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.exp[..2].fill(0);
    }

    fn read_wram(&self, core: &Mmc3Core, cart: &CartData, addr: u16, _open_bus: u8) -> u8 {
        let v = cart
            .wram
            .get(usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0);
        if core.exp[0] != 0 {
            v
        } else {
            v ^ core.exp[1]
        }
    }

    fn cmd_write(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        match addr {
            0x8000 => core.exp[0] = 0xFF,
            0xA001 => core.exp[1] = value,
            _ => {}
        }
        core.default_cmd_write(cart, addr, value);
    }
}
