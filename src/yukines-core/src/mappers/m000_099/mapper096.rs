//! Mapper 96 — Oeka Kids "Polo" (PPU-address-latched CHR).
//!
//! The board carries
//! 32 KiB of banked CHR RAM; the low 4 KiB page follows the last nametable row
//! the PPU fetched, which the `ppu_clock` hook latches.
//!
//! `$8000-$FFFF` writes are subject to a discrete-board bus conflict with the
//! currently mapped PRG byte.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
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

/// Mapper 96.
pub struct Mapper096 {
    reg: u8,
    ppu_latch: u8,
}

impl Mapper096 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper096 {
        // Oeka Kids boards carry 32 KiB of banked CHR RAM. iNES 1.0 cannot
        // declare that size, so expand the loader's generic 8 KiB allocation.
        if cart.chr_is_ram && cart.chr.len() < 32768 {
            cart.chr = vec![0u8; 32768];
            cart.chr_ram_size = cart.chr.len();
        }
        cart.mirroring = Mirroring::SingleLow;
        Mapper096 {
            reg: 0,
            ppu_latch: 0,
        }
    }

    fn chr_bank(&self, addr: u16) -> i32 {
        if addr < 0x1000 {
            i32::from(self.reg & 4) | i32::from(self.ppu_latch)
        } else {
            i32::from(self.reg & 4) | 3
        }
    }
}

impl Mapper for Mapper096 {
    fn power_on(&mut self, cart: &mut CartData) {
        self.reg = 0;
        self.ppu_latch = 0;
        cart.mirroring = Mirroring::SingleLow;
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.power_on(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg_page(cart, i32::from(self.reg & 3), 32768, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg_page(cart, i32::from(self.reg & 3), 32768, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        // discrete board bus conflict
        let open = prg_page(cart, i32::from(self.reg & 3), 32768, addr);
        self.reg = value & open;
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let bank = self.chr_bank(addr);
        chr_page(cart, bank, 4096, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if !cart.chr_is_ram {
            return;
        }
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 4096);
        let index = (self.chr_bank(addr).rem_euclid(banks) * 4096) as usize
            | usize::from(addr & 0xFFF);
        if index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }

    // PPU hook: latch NT select bits while rendering
    fn ppu_clock(&mut self, _cart: &mut CartData, addr_bus: u16, _ctx: &PpuBusCtx) {
        // Attribute fetches ($23C0-$23FF etc.) do not drive the latch.
        if (addr_bus & 0x3000) == 0x2000 && (addr_bus & 0x03FF) < 0x03C0 {
            self.ppu_latch = ((addr_bus >> 8) & 3) as u8;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.reg);
        w.write_u8(self.ppu_latch);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.reg = r.read_u8()?;
        self.ppu_latch = r.read_u8()?;
        Ok(())
    }
}
