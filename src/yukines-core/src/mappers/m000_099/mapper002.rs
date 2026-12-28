//! iNES mapper 2: UxROM — switchable 16 KiB PRG bank at `$8000`, fixed last
//! bank at `$C000`.
//!
//! Split out of `mappers/basic.rs`; behaviour and save-state layout are
//! unchanged.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::{CartData, RomQuirk};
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

/// Mapper 2: UxROM.
pub struct MapperUxrom {
    bank: i32,
}

impl MapperUxrom {
    pub fn new() -> Self {
        MapperUxrom { bank: 0 }
    }
}

impl Default for MapperUxrom {
    fn default() -> Self {
        Self::new()
    }
}

impl Mapper for MapperUxrom {
    fn reset(&mut self, cart: &mut CartData) {
        // Wolfling 1.1 copies code from $898D into zero page before
        // selecting a bank. Other UxROM latches survive the reset button.
        if cart.quirk == RomQuirk::ResetToFirstPrg {
            self.bank = 0;
        }
    }

    fn observes_ppu_bus(&self) -> bool {
        false
    }

    fn power_on(&mut self, _cart: &mut CartData) {
        self.bank = 0;
    }
    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = (cart.prg.len() / 16384).max(1) as i32;
        let bank = if addr < 0xC000 {
            self.bank.rem_euclid(banks)
        } else {
            banks - 1
        };
        let index = ((addr & 0x3FFF) as usize) + bank as usize * 16384;
        prg_at(cart, index)
    }
    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = (cart.prg.len() / 16384).max(1) as i32;
        let bank = if addr < 0xC000 {
            self.bank.rem_euclid(banks)
        } else {
            banks - 1
        };
        let index = ((addr & 0x3FFF) as usize) + bank as usize * 16384;
        prg_at(cart, index)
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
        chr_at(cart, (addr & 0x1FFF) as usize)
    }
    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &PpuBusCtx) {
        chr_set(cart, (addr & 0x1FFF) as usize, val);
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
