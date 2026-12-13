//! Mapper 41 — Caltron 9-in-1.
//!
//! The board has no
//! WRAM: `$6000-$67FF` writes are the game-select latch and the register data is
//! taken from the address lines.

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

/// Mapper 41.
pub struct Mapper041 {
    mainreg: u8,
    chrreg: u8,
    mirror: i32,
}

impl Mapper041 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper041 {
        Mapper041 {
            mainreg: 0,
            chrreg: 0,
            mirror: 0,
        }
    }

    fn update_mirror(&self, cart: &mut CartData) {
        cart.mirroring = if self.mirror != 0 {
            Mirroring::Vertical
        } else {
            Mirroring::Horizontal
        };
    }
}

impl Mapper for Mapper041 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    // the board has no WRAM; $6000-$67FF writes are the game-select latch
    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        self.cpu_write(cart, addr, value, ctx);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg_page(cart, i32::from(self.mainreg & 7), 32768, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg_page(cart, i32::from(self.mainreg & 7), 32768, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        if (0x6000..=0x67FF).contains(&addr) {
            self.mainreg = addr as u8;
            self.mirror = i32::from(((addr >> 5) & 1) ^ 1);
            self.chrreg = (self.chrreg & 3) | (((addr >> 1) & 0xC) as u8);
            self.update_mirror(cart);
        } else if addr >= 0x8000 && (self.mainreg & 0x4) != 0 {
            self.chrreg = (self.chrreg & 0xC) | (addr & 3) as u8;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr_page(cart, i32::from(self.chrreg), 8192, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        write_chr(cart, usize::from(addr & 0x1FFF), value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.mainreg);
        w.write_u8(self.chrreg);
        w.write_i32(self.mirror);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.mainreg = r.read_u8()?;
        self.chrreg = r.read_u8()?;
        self.mirror = r.read_i32()?;
        Ok(())
    }
}
