//! Mapper 49 — Super HIK 4-in-1 / BMC Street Fighter multicart.
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].

use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant, positive_modulo};
use crate::rom::CartData;

fn prg_bank(cart: &CartData, bank: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index = (positive_modulo(bank, banks) * size as i32) as usize
        | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

/// Mapper 49.
#[derive(Clone, Debug, Default)]
pub struct M49 {
    /// NES 2.0 submapper.
    pub submapper: u8,
    prg32_mode: bool,
    prg32_bank: i32,
}

impl M49 {
    /// Creates the board.
    pub fn new(cart: &CartData) -> M49 {
        let mut board = M49 {
            submapper: cart.submapper,
            prg32_mode: false,
            prg32_bank: 0,
        };
        board.reset_outer();
        board
    }

    fn update_mode(&mut self, core: &Mmc3Core) {
        self.prg32_mode = (core.exp[0] & 1) == 0;
        self.prg32_bank = i32::from(core.exp[0] >> 4) & 15;
    }

    fn reset_outer(&mut self) {
        // the outer register starts at $41 for submapper 1
        self.prg32_mode = self.submapper == 1;
        self.prg32_bank = if self.submapper == 1 { 4 } else { 0 };
    }
}

impl Mmc3Variant for M49 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn read_wram(&self, _core: &Mmc3Core, _cart: &CartData, _addr: u16, _open_bus: u8) -> u8 {
        0xFF
    }

    fn write_wram(&mut self, core: &mut Mmc3Core, _cart: &mut CartData, addr: u16, value: u8) {
        let mut v = value;
        if self.submapper == 1 && (addr & 0x800) != 0 {
            v = (core.exp[0] & 0xC1) | (v & !0xC1);
        }
        core.exp[0] = v;
        self.update_mode(core);
    }

    fn peek_prg_override(
        &self,
        _core: &Mmc3Core,
        cart: &CartData,
        addr: u16,
    ) -> Option<u8> {
        if addr >= 0x8000 && self.prg32_mode {
            return Some(prg_bank(cart, self.prg32_bank, 32768, addr));
        }
        None
    }

    fn p_wrap(&self, core: &Mmc3Core, v: i32) -> i32 {
        (v & 0xF) | ((i32::from(core.exp[0]) & 0xC0) >> 2)
    }

    fn c_wrap(&mut self, core: &Mmc3Core, _phys: i32, v: i32) -> i32 {
        (v & 0x7F) | ((i32::from(core.exp[0]) & 0xC0) << 1)
    }

    fn on_power_on(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.exp[0] = if self.submapper == 1 { 0x41 } else { 0 };
        self.update_mode(core);
    }

    fn on_reset(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.exp[0] = if self.submapper == 1 { 0x41 } else { 0 };
        self.update_mode(core);
    }

    fn on_state_loaded(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        self.update_mode(core);
    }
}
