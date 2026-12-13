//! Mapper 62 — "700-in-1" address latch.
//!
//! The written address
//! supplies the 14-bit outer/mode latch (A13 = 32 KiB mode, A7 = mirroring,
//! A0-A4 = CHR outer bank) while the data byte only carries the low CHR bits.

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

fn write_chr(cart: &mut CartData, index: usize, value: u8) {
    if cart.chr_is_ram && index < cart.chr.len() {
        cart.chr[index] = value;
    }
}

/// Mapper 62.
pub struct Mapper062 {
    mode: u16,
    bank: u8,
}

impl Mapper062 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper062 {
        let mut board = Mapper062 { mode: 0, bank: 0 };
        board.reset(cart);
        board
    }
}

impl Mapper for Mapper062 {
    fn power_on(&mut self, cart: &mut CartData) {
        self.reset(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.mode = 0;
        self.bank = 0;
        cart.mirroring = Mirroring::Vertical;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return 0xFF;
        }
        let b = i32::from(self.mode & 0x40) | (i32::from(self.mode >> 8) & 0x3F);
        if (self.mode & 0x20) != 0 {
            return prg_page(cart, b, 16384, addr);
        }
        prg_page(cart, b >> 1, 32768, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return 0xFF;
        }
        let b = i32::from(self.mode & 0x40) | (i32::from(self.mode >> 8) & 0x3F);
        if (self.mode & 0x20) != 0 {
            return prg_page(cart, b, 16384, addr);
        }
        prg_page(cart, b >> 1, 32768, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.mode = addr & 0x3FFF;
        self.bank = value & 3;
        cart.mirroring = if ((self.mode >> 7) & 1) != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let bank = (i32::from(self.mode & 0x1F) << 2) | i32::from(self.bank & 3);
        chr_page(cart, bank, 8192, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        write_chr(cart, usize::from(addr & 0x1FFF), value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u16(self.mode);
        w.write_u8(self.bank);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.mode = r.read_u16()?;
        self.bank = r.read_u8()?;
        cart.mirroring = if self.mode & 0x80 != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
        Ok(())
    }
}
