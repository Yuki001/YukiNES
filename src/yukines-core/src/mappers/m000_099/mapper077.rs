//! Mapper 77 — IREM 74HC161/32-style board (Napoleon Senki).
//!
//! The board carries
//! its own 6 KiB CHR RAM, independent of `CartData::chr`.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 77.
pub struct Mapper077 {
    latche: u8,
    // allocates a separate 6 KiB CHR RAM (not part of `Cart.Chr`).
    chr_ram: Vec<u8>,
}

impl Mapper077 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper077 {
        Mapper077 {
            latche: 0,
            chr_ram: vec![0u8; 6 * 1024],
        }
    }

    fn prg_read(&self, cart: &CartData, addr: u16) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 32768);
        let b = i32::from(self.latche & 7) % banks;
        cart.prg
            .get((b * 32768) as usize | usize::from(addr & 0x7FFF))
            .copied()
            .unwrap_or(0)
    }
}

impl Mapper for Mapper077 {
    crate::mappers::private_ram!(chr_ram);

    fn power_on(&mut self, _cart: &mut CartData) {
        self.latche = 0;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.prg_read(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.prg_read(cart, addr)
    }

    /// The discrete board has a PRG-ROM bus conflict.
    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        let rom = self.prg_read(cart, addr);
        self.latche = value & rom;
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        if addr < 0x0800 {
            let banks = i32::max(1, cart.chr.len() as i32 / 2048);
            let b = i32::from(self.latche >> 4) % banks;
            return cart
                .chr
                .get((b * 2048) as usize | usize::from(addr & 0x7FF))
                .copied()
                .unwrap_or(0);
        }
        if addr < 0x1000 {
            return self.chr_ram[usize::from(addr & 0x7FF)]; // 2 KiB CHR RAM at $0800
        }
        self.chr_ram[0x800 + usize::from(addr & 0xFFF)] // 4 KiB CHR RAM at $1000
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        let _ = &cart;
        let addr = addr & 0x1FFF;
        if addr < 0x0800 {
            return; // CHR ROM window, writes ignored
        }
        if addr < 0x1000 {
            self.chr_ram[usize::from(addr & 0x7FF)] = value;
        } else {
            self.chr_ram[0x800 + usize::from(addr & 0xFFF)] = value;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.latche);
        w.write_bytes(&self.chr_ram);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.latche = r.read_u8()?;
        r.read_into(&mut self.chr_ram)?;
        Ok(())
    }
}
