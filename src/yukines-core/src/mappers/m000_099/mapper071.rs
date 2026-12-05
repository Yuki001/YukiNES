//! iNES mapper 71: Camerica BF9093/BF9097 — UxROM-style 16 KiB PRG banking
//! with an optional switchable single-screen mirroring register (submapper 1).
//!
//! Split out of `mappers/basic.rs`; behaviour and save-state layout are
//! unchanged.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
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

/// Mapper 71: Camerica BF9093/BF9097.
pub struct Mapper071 {
    prg_bank: i32,
    mirror_reg: i32,
}

impl Mapper071 {
    pub fn new() -> Self {
        Mapper071 {
            prg_bank: 0,
            mirror_reg: 0,
        }
    }

    fn apply_mirroring(&self, cart: &mut CartData) {
        if cart.submapper == 1 {
            cart.mirroring = if (self.mirror_reg & 0x10) != 0 {
                Mirroring::SingleHigh
            } else {
                Mirroring::SingleLow
            };
        }
    }
}

impl Default for Mapper071 {
    fn default() -> Self {
        Self::new()
    }
}

impl Mapper for Mapper071 {
    fn wram_enabled(&self) -> bool {
        false
    }
    fn power_on(&mut self, cart: &mut CartData) {
        self.prg_bank = 0;
        self.mirror_reg = 0;
        self.apply_mirroring(cart);
    }
    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = (cart.prg.len() / 16384).max(1) as i32;
        let bank = if addr < 0xC000 {
            self.prg_bank.rem_euclid(banks)
        } else {
            banks - 1
        };
        prg_at(cart, (bank as usize * 16384) | (addr & 0x3FFF) as usize)
    }
    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = (cart.prg.len() / 16384).max(1) as i32;
        let bank = if addr < 0xC000 {
            self.prg_bank.rem_euclid(banks)
        } else {
            banks - 1
        };
        prg_at(cart, (bank as usize * 16384) | (addr & 0x3FFF) as usize)
    }
    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (addr & 0xF000) == 0x9000 {
            if cart.submapper == 1 {
                self.mirror_reg = value as i32;
                self.apply_mirroring(cart);
            }
            return;
        }
        self.prg_bank = value as i32;
    }
    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr_at(cart, (addr & 0x1FFF) as usize)
    }
    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &PpuBusCtx) {
        chr_set(cart, (addr & 0x1FFF) as usize, val);
    }
    fn save_state(&self, w: &mut StateWriter) {
        w.write_i32(self.prg_bank);
        w.write_i32(self.mirror_reg);
    }
    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.prg_bank = r.read_i32()?;
        self.mirror_reg = r.read_i32()?;
        self.apply_mirroring(cart);
        Ok(())
    }
}
