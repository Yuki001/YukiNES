//! Mapper 612 — K-3004 discrete latch multicart.
//!
//! The
//! `$6000-$7FFF` register (`reg`) supplies the PRG base (`reg << 3`), the write
//! data the low three bits, and every reset steps the register. The header
//! mirroring is kept.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 612 (K-3004).
pub struct Mapper612 {
    /// `$5000-$7FFF` register (`reg`).
    reg: u8,
    /// `Latch_data`.
    data: u8,
    /// 8 KiB PRG pages for `$8000-$FFFF`.
    prg: PrgMap,
    /// Mirroring from the iNES header.
    header_mirroring: Mirroring,
}

impl Mapper612 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper612 {
        let mut board = Mapper612 {
            reg: 0,
            data: 0,
            prg: PrgMap::EMPTY,
            header_mirroring: cart.mirroring,
        };
        board.sync(cart);
        board
    }

    /// Applies the register and latch.
    fn sync(&mut self, cart: &mut CartData) {
        let base = i32::from(self.reg) << 3;
        self.prg.set16(cart, 0x8000, base | i32::from(self.data & 0x07));
        self.prg.set16(cart, 0xC000, base | 0x07);
        cart.mirroring = self.header_mirroring;
    }
}

impl Mapper for Mapper612 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.reg = 0;
        self.data = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg = self.reg.wrapping_add(1);
        self.data = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        self.data = value;
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, _addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.reg = value;
        self.sync(cart);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr8_read(cart, 0, addr & 0x1FFF)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        chr8_write(cart, 0, true, addr & 0x1FFF, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.reg);
        w.write_u8(self.data);
        self.prg.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.reg = r.read_u8()?;
        self.data = r.read_u8()?;
        self.prg.load(r)?;
        self.sync(cart);
        Ok(())
    }
}
