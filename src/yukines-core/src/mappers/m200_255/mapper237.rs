//! Mapper 237 — Teletubbies 58-in-1 latch.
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

/// Mapper 237.
pub struct Mapper237 {
    reg: [u8; 2],
    dip: u8,
}

impl Mapper237 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper237 {
        Mapper237 {
            reg: [0; 2],
            dip: 0,
        }
    }
}

impl Mapper for Mapper237 {
    fn power_on(&mut self, cart: &mut CartData) {
        self.reg.fill(0);
        self.dip = cart.dip_switch & 3;
        cart.mirroring = Mirroring::Vertical;
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg.fill(0);
        self.dip = self.dip.wrapping_add(1) & 3;
        cart.mirroring = Mirroring::Vertical;
    }

    fn set_dip_switch(&mut self, _cart: &mut CartData, value: u8) -> bool {
        self.dip = value & 3;
        true
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if (self.reg[0] & 2) == 0 && (self.reg[0] & 1) != 0 {
            return self.dip & 3;
        }
        let bank = i32::from(self.reg[1] & 0x07);
        let b = i32::from(self.reg[1] & 0x18) | (i32::from(self.reg[0] & 0x04) << 3);
        let mode = i32::from((self.reg[1] & 0xC0) >> 6);
        if addr < 0xC000 {
            return prg_page(cart, b | (bank & !(mode & 1)), 16384, addr);
        }
        let fixed_bank = if (mode & 0x02) != 0 {
            bank | (mode & 0x01)
        } else {
            0x07
        };
        prg_page(cart, b | fixed_bank, 16384, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (self.reg[0] & 0x02) == 0 {
            self.reg[0] = (addr & 0x0F) as u8;
            self.reg[1] = (self.reg[1] & 0x07) | (value & 0xF8);
        }
        self.reg[1] = (self.reg[1] & 0xF8) | (value & 0x07);
        cart.mirroring = if ((self.reg[1] & 0x20) >> 5) != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr_page(cart, 0, 8192, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        write_chr_page(cart, 0, 8192, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.reg);
        w.write_u8(self.dip);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.reg)?;
        self.dip = r.read_u8()?;
        cart.mirroring = if self.reg[1] & 0x20 != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
        Ok(())
    }
}
