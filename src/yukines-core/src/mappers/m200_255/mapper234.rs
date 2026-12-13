//! Mapper 234 — Maxi-15 (bank latched from PRG reads at $FF80/$FFE8).
//!

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn prg_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index =
        (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

fn chr_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.chr.len() as i32 / size as i32);
    let index =
        (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.chr.get(index).copied().unwrap_or(0)
}

fn write_chr_page(cart: &mut CartData, page: i32, size: usize, addr: u16, value: u8) {
    if !cart.chr_is_ram {
        return;
    }
    let banks = i32::max(1, cart.chr.len() as i32 / size as i32);
    let index =
        (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    if index < cart.chr.len() {
        cart.chr[index] = value;
    }
}

/// Mapper 234.
pub struct Mapper234 {
    bank: u8,
    preg: u8,
}

impl Mapper234 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper234 {
        Mapper234 { bank: 0, preg: 0 }
    }

    fn update_mirror(&self, cart: &mut CartData) {
        cart.mirroring = if ((self.bank >> 7) & 1) != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
    }
}

impl Mapper for Mapper234 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = if (self.bank & 0x40) != 0 {
            i32::from(self.bank & 0xE) | i32::from(self.preg & 1)
        } else {
            i32::from(self.bank & 0xF)
        };
        let r = prg_page(cart, bank, 32768, addr);
        // bank register latched on reads in $FF80-$FF9F
        if self.bank == 0 && (0xFF80..=0xFF9F).contains(&addr) {
            self.bank = r;
        } else if (0xFFE8..=0xFFF7).contains(&addr) {
            self.preg = r;
        }
        r
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = if (self.bank & 0x40) != 0 {
            i32::from(self.bank & 0xE) | i32::from(self.preg & 1)
        } else {
            i32::from(self.bank & 0xF)
        };
        prg_page(cart, bank, 32768, addr)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let bank = if (self.bank & 0x40) != 0 {
            (i32::from(self.bank & 0xE) << 2) | (i32::from(self.preg >> 4) & 7)
        } else {
            (i32::from(self.bank & 0xF) << 2) | (i32::from(self.preg >> 4) & 3)
        };
        chr_page(cart, bank, 8192, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        write_chr_page(cart, 0, 8192, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.bank);
        w.write_u8(self.preg);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.bank = r.read_u8()?;
        self.preg = r.read_u8()?;
        self.update_mirror(cart);
        Ok(())
    }
}
