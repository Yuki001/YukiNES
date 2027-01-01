//! iNES mapper 11: Color Dreams — 32 KiB PRG latch in bits 0-3 and 8 KiB CHR
//! latch in bits 4-7.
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

/// Mapper 11: Color Dreams.
pub struct MapperColorDreams {
    reg: i32,
}

impl MapperColorDreams {
    pub fn new() -> Self {
        MapperColorDreams { reg: 0 }
    }
}

impl Default for MapperColorDreams {
    fn default() -> Self {
        Self::new()
    }
}

impl Mapper for MapperColorDreams {
    fn observes_ppu_bus(&self) -> bool {
        false
    }

    // datalatch wram=0: no WRAM at $6000-$7FFF
    fn wram_enabled(&self) -> bool {
        false
    }
    fn power_on(&mut self, _cart: &mut CartData) {
        self.reg = 0;
    }
    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = (cart.prg.len() / 32768).max(1) as i32;
        let bank = (self.reg & 0x0F).rem_euclid(banks);
        prg_at(cart, (addr & 0x7FFF) as usize + bank as usize * 32768)
    }
    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = (cart.prg.len() / 32768).max(1) as i32;
        let bank = (self.reg & 0x0F).rem_euclid(banks);
        prg_at(cart, (addr & 0x7FFF) as usize + bank as usize * 32768)
    }
    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            let len = cart.wram.len();
            if len > 0 {
                cart.wram[(addr & 0x1FFF) as usize % len] = value;
            }
            return;
        }
        self.reg = value as i32;
    }
    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let banks = (cart.chr.len() / 8192).max(1) as i32;
        let bank = (self.reg >> 4).rem_euclid(banks);
        chr_at(cart, (addr & 0x1FFF) as usize + bank as usize * 8192)
    }
    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &PpuBusCtx) {
        if !cart.chr_is_ram {
            return;
        }
        let banks = (cart.chr.len() / 8192).max(1) as i32;
        let bank = (self.reg >> 4).rem_euclid(banks);
        chr_set(
            cart,
            (addr & 0x1FFF) as usize + bank as usize * 8192,
            val,
        );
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
