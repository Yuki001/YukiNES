//! Mapper 46 — Rumble Station 23-in-1.
//!
//! The board has no
//! WRAM: `$6000-$7FFF` writes latch the PRG select and `$8000-$FFFF` writes latch
//! both the 128 KiB PRG block and the CHR outer bank.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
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

/// Mapper 46.
pub struct Mapper046 {
    reg0: u8,
    reg1: u8,
}

impl Mapper046 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper046 {
        Mapper046 { reg0: 0, reg1: 0 }
    }
}

impl Mapper for Mapper046 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    // M46Write0 ($6000-$7FFF): the board has no WRAM
    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, _addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.reg0 = value;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return 0xFF;
        }
        let bank = i32::from(self.reg1 & 1) + (i32::from(self.reg0 & 0xF) << 1);
        prg_page(cart, bank, 32768, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return 0xFF;
        }
        let bank = i32::from(self.reg1 & 1) + (i32::from(self.reg0 & 0xF) << 1);
        prg_page(cart, bank, 32768, addr)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, value: u8, _ctx: &CpuBusCtx) {
        // M46Write1 ($8000-$FFFF)
        self.reg1 = value;
    }

    fn reset(&mut self, _cart: &mut CartData) {
        self.reg0 = 0;
        self.reg1 = 0;
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let bank = i32::from((self.reg1 >> 4) & 7) + (i32::from(self.reg0 & 0xF0) >> 1);
        chr_page(cart, bank, 8192, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        write_chr(cart, usize::from(addr & 0x1FFF), value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.reg0);
        w.write_u8(self.reg1);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.reg0 = r.read_u8()?;
        self.reg1 = r.read_u8()?;
        Ok(())
    }
}
