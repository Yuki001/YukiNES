//! Mapper 232 — Camerica/Codemasters "Quattro" multicart.
//!

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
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

/// Mapper 232.
pub struct Mapper232 {
    bank: u8,
    preg: u8,
    swapped: bool,
}

impl Mapper232 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper232 {
        Mapper232 {
            bank: 0,
            preg: 0,
            swapped: !cart.nes2 || cart.submapper == 1,
        }
    }

    fn page(&self, addr: u16) -> i32 {
        // The alternate PCB interchanges the two outer PRG address lines.
        let bbank = i32::from(if self.swapped {
            ((self.bank & 0x10) >> 2) | (self.bank & 8)
        } else {
            (self.bank & 0x18) >> 1
        });
        let b16 = if addr < 0xC000 {
            bbank | i32::from(self.preg & 3)
        } else {
            bbank | 3
        };
        b16 * 2 + i32::from((addr >> 13) & 1)
    }
}

impl Mapper for Mapper232 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg_page(cart, self.page(addr), 8192, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg_page(cart, self.page(addr), 8192, addr)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0xC000 {
            self.bank = value; // $8000-$BFFF
        } else {
            self.preg = value; // $C000-$FFFF
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr_page(cart, 0, 8192, addr)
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
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.bank = r.read_u8()?;
        self.preg = r.read_u8()?;
        Ok(())
    }
}
