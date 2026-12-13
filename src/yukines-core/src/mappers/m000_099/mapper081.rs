//! Mapper 81 — CCL 4-in-1 latch.
//!
//! The board latches the
//! full write address and data value: A2-A3 pick the low 16 KiB PRG page while
//! the data byte selects the 8 KiB CHR page.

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

/// Mapper 81.
pub struct Mapper081 {
    addr: u16,
    data: u8,
}

impl Mapper081 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper081 {
        Mapper081 { addr: 0, data: 0 }
    }
}

impl Mapper for Mapper081 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        // latch.c: setprg16(0x8000, (latch.addr >> 2) & 3), setprg16(0xC000, ~0)
        if addr < 0xC000 {
            return prg_page(cart, i32::from((self.addr >> 2) & 3), 16384, addr);
        }
        prg_page(cart, -1, 16384, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0xC000 {
            return prg_page(cart, i32::from((self.addr >> 2) & 3), 16384, addr);
        }
        prg_page(cart, -1, 16384, addr)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.addr = addr;
        self.data = value;
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        // setchr8(latch.data & 3): the bank comes from the written VALUE
        chr_page(cart, i32::from(self.data & 3), 8192, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        write_chr(cart, usize::from(addr & 0x1FFF), value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u16(self.addr);
        w.write_u8(self.data);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.addr = r.read_u16()?;
        self.data = r.read_u8()?;
        Ok(())
    }
}
