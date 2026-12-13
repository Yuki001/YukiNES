//! Mapper 60 — 4-in-1 reset-select multicart.
//!
//! There are no
//! registers at all: both the 16 KiB PRG and the 8 KiB CHR window follow one
//! game index, which the reset button advances.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn prg_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index = (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

fn chr_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.chr.len() as i32 / size as i32);
    let index = (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.chr.get(index).copied().unwrap_or(0)
}

fn write_chr(cart: &mut CartData, index: usize, value: u8) {
    if cart.chr_is_ram && index < cart.chr.len() {
        cart.chr[index] = value;
    }
}

/// Mapper 60.
pub struct Mapper060 {
    game: i32,
}

impl Mapper060 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper060 {
        Mapper060 { game: 0 }
    }
}

impl Mapper for Mapper060 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg_page(cart, self.game, 16384, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg_page(cart, self.game, 16384, addr)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    // M60Reset: the reset button selects the next game
    fn reset(&mut self, _cart: &mut CartData) {
        self.game = (self.game + 1) & 3;
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr_page(cart, self.game, 8192, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        write_chr(cart, usize::from(addr & 0x1FFF), value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_i32(self.game);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.game = r.read_i32()?;
        Ok(())
    }
}
