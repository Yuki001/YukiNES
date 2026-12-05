//! iNES mapper 94: HVC-UN1ROM — UxROM variant whose 16 KiB PRG bank comes
//! from latch bits 2+.
//!
//! Split out of `mappers/basic.rs`; behaviour and save-state layout are
//! unchanged.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

#[inline]
fn prg_at(cart: &CartData, index: usize) -> u8 {
    if cart.prg.is_empty() {
        0
    } else {
        cart.prg[index % cart.prg.len()]
    }
}

#[inline]
fn chr_at(cart: &CartData, index: usize) -> u8 {
    if cart.chr.is_empty() {
        0
    } else {
        cart.chr[index % cart.chr.len()]
    }
}

#[inline]
fn chr_set(cart: &mut CartData, index: usize, value: u8) {
    if cart.chr_is_ram && !cart.chr.is_empty() {
        let len = cart.chr.len();
        cart.chr[index % len] = value;
    }
}

/// Mapper 94: HVC-UN1ROM.
pub struct Mapper094 {
    reg: i32,
}

impl Mapper094 {
    pub fn new() -> Self {
        Mapper094 { reg: 0 }
    }
}

impl Default for Mapper094 {
    fn default() -> Self {
        Self::new()
    }
}

impl Mapper for Mapper094 {
    fn wram_enabled(&self) -> bool {
        false
    }
    fn power_on(&mut self, _cart: &mut CartData) {
        self.reg = 0;
    }
    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = (cart.prg.len() / 16384).max(1) as i32;
        let bank = if addr < 0xC000 {
            (self.reg >> 2).rem_euclid(banks)
        } else {
            banks - 1
        };
        prg_at(cart, (bank as usize * 16384) | (addr & 0x3FFF) as usize)
    }
    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = (cart.prg.len() / 16384).max(1) as i32;
        let bank = if addr < 0xC000 {
            (self.reg >> 2).rem_euclid(banks)
        } else {
            banks - 1
        };
        prg_at(cart, (bank as usize * 16384) | (addr & 0x3FFF) as usize)
    }
    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        let value = value & self.cpu_read(cart, addr, ctx); // UN1ROM bus conflict
        self.reg = value as i32;
    }
    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr_at(cart, (addr & 0x1FFF) as usize)
    }
    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &PpuBusCtx) {
        chr_set(cart, (addr & 0x1FFF) as usize, val);
    }
    fn save_state(&self, w: &mut StateWriter) {
        w.write_i32(self.reg);
    }
    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.reg = r.read_i32()?;
        Ok(())
    }
}
