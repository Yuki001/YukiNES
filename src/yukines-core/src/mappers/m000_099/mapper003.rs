//! iNES mapper 3: CNROM — fixed PRG-ROM with an 8 KiB switchable CHR bank.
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

/// Mapper 3: CNROM.
pub struct MapperCnrom {
    bank: i32,
}

impl MapperCnrom {
    pub fn new() -> Self {
        MapperCnrom { bank: 0 }
    }
}

impl Default for MapperCnrom {
    fn default() -> Self {
        Self::new()
    }
}

impl Mapper for MapperCnrom {
    fn power_on(&mut self, _cart: &mut CartData) {
        self.bank = 0;
    }
    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let mask = if cart.prg.len() >= 32768 { 0x7FFF } else { 0x3FFF };
        prg_at(cart, (addr & mask) as usize)
    }
    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let mask = if cart.prg.len() >= 32768 { 0x7FFF } else { 0x3FFF };
        prg_at(cart, (addr & mask) as usize)
    }
    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, mut value: u8, ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            let len = cart.wram.len();
            if len > 0 {
                cart.wram[(addr & 0x1FFF) as usize % len] = value;
            }
            return;
        }
        if cart.submapper == 2 {
            value &= self.cpu_read(cart, addr, ctx);
        }
        self.bank = value as i32;
    }
    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let banks = (cart.chr.len() / 8192).max(1) as i32;
        chr_at(cart, (addr & 0x1FFF) as usize + self.bank.rem_euclid(banks) as usize * 8192)
    }
    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &PpuBusCtx) {
        if !cart.chr_is_ram {
            return;
        }
        let banks = (cart.chr.len() / 8192).max(1) as i32;
        chr_set(
            cart,
            (addr & 0x1FFF) as usize + self.bank.rem_euclid(banks) as usize * 8192,
            val,
        );
    }
    fn save_state(&self, w: &mut StateWriter) {
        w.write_i32(self.bank);
    }
    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.bank = r.read_i32()?;
        Ok(())
    }
}
