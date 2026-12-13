//! Mapper 27 — World Hero / Mihunche ROM latch board.
//!
//! Every write
//! latches the CPU address (or the data byte at `$8000`) and drives both the
//! single-screen mirroring bit and the 4 KiB CHR bank.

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

/// Mapper 27.
pub struct Mapper027 {
    latche: u16,
    mirror_written: bool,
}

impl Mapper027 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper027 {
        Mapper027 {
            latche: 0,
            mirror_written: false,
        }
    }
}

impl Mapper for Mapper027 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg_page(cart, -1, 32768, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg_page(cart, -1, 32768, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.latche = if addr == 0x8000 { u16::from(value) } else { addr };
        self.mirror_written = true;
        cart.mirroring = if (self.latche & 1) != 0 {
            Mirroring::SingleHigh
        } else {
            Mirroring::SingleLow
        };
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let bank = i32::from(self.latche & 1);
        if cart.chr.len() == 8192 {
            chr_page(cart, bank, 4096, addr)
        } else {
            chr_page(cart, bank, 8192, addr)
        }
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        write_chr(cart, usize::from(addr & 0x1FFF), value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u16(self.latche);
        w.write_bool(self.mirror_written);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.latche = r.read_u16()?;
        self.mirror_written = r.read_bool()?;
        if self.mirror_written {
            cart.mirroring = if (self.latche & 1) != 0 {
                Mirroring::SingleHigh
            } else {
                Mirroring::SingleLow
            };
        }
        Ok(())
    }
}
