//! Mapper 230 — 22-in-1 + Contra reset-based multicart.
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

/// Mapper 230.
pub struct Mapper230 {
    latche: u8,
    reset_flag: u8,
}

impl Mapper230 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper230 {
        let board = Mapper230 {
            latche: 0,
            reset_flag: 0,
        };
        board.update_mirror(cart);
        board
    }

    fn update_mirror(&self, cart: &mut CartData) {
        // reset forces vertical, otherwise latch bit 6 selects it
        cart.mirroring = if self.reset_flag != 0 || ((self.latche >> 6) & 1) != 0 {
            Mirroring::Vertical
        } else {
            Mirroring::Horizontal
        };
    }

    fn page(&self, addr: u16) -> i32 {
        if self.reset_flag != 0 {
            let b16 = if addr < 0xC000 {
                i32::from(self.latche & 7)
            } else {
                7
            };
            return b16 * 2 + i32::from((addr >> 13) & 1);
        }
        let bank = i32::from(self.latche & 0x1F) + 8;
        if (self.latche & 0x20) != 0 {
            bank * 2 + i32::from((addr >> 13) & 1)
        } else {
            (bank >> 1) * 4 + i32::from((addr >> 13) & 3)
        }
    }
}

impl Mapper for Mapper230 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    // M230Reset: toggles the reset flip-flop.
    fn reset(&mut self, cart: &mut CartData) {
        self.reset_flag ^= 1;
        self.update_mirror(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg_page(cart, self.page(addr), 8192, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg_page(cart, self.page(addr), 8192, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, _addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.latche = value;
        self.update_mirror(cart);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        // setchr8(0)
        chr_page(cart, 0, 8192, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        write_chr_page(cart, 0, 8192, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.latche);
        w.write_u8(self.reset_flag);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.latche = r.read_u8()?;
        self.reset_flag = r.read_u8()?;
        self.update_mirror(cart);
        Ok(())
    }
}
