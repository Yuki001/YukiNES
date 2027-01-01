//! iNES mapper 7: AxROM — 32 KiB switchable PRG bank plus single-screen
//! mirroring selected by the latch.
//!
//! Split out of `mappers/basic.rs`; behaviour and save-state layout are
//! unchanged.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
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

/// Mapper 7: AxROM.
pub struct MapperAxrom {
    reg: i32,
    work_ram: bool,
}

impl MapperAxrom {
    pub fn new() -> Self {
        MapperAxrom {
            reg: 0,
            work_ram: false,
        }
    }

    pub(crate) fn for_cart(cart: &CartData) -> Self {
        Self {
            work_ram: cart.quirk == RomQuirk::FixedWorkRam
                || (cart.nes2 && cart.prg_ram_size + cart.prg_ram_save_size == 8192),
            ..Self::new()
        }
    }

    fn latch(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        let mut value = value;
        if cart.submapper == 2 {
            value &= self.cpu_read(cart, addr, ctx);
        }
        self.reg = value as i32;
        self.apply_mirroring(cart);
    }

    fn apply_mirroring(&self, cart: &mut CartData) {
        cart.mirroring = if (self.reg & 0x10) != 0 {
            Mirroring::SingleHigh
        } else {
            Mirroring::SingleLow
        };
    }
}

impl Default for MapperAxrom {
    fn default() -> Self {
        Self::new()
    }
}

impl Mapper for MapperAxrom {
    fn observes_ppu_bus(&self) -> bool {
        false
    }

    // A populated RAM socket takes $6000-$7FFF out of the latch window.
    fn wram_enabled(&self) -> bool {
        self.work_ram
    }
    fn power_on(&mut self, cart: &mut CartData) {
        self.reg = 0;
        self.apply_mirroring(cart);
    }
    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        self.latch(cart, addr, value, ctx);
    }
    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        if !self.work_ram {
            self.latch(cart, addr, value, ctx);
        }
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
    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            let len = cart.wram.len();
            if len > 0 {
                cart.wram[(addr & 0x1FFF) as usize % len] = value;
            }
            return;
        }
        self.latch(cart, addr, value, ctx);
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
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.reg = r.read_i32()?;
        self.apply_mirroring(cart);
        Ok(())
    }
}
