//! Mapper 606 — New Star T4IN1 discrete latch multicart.
//!
//! A
//! `$6000-$7FFF` register (`reg`) holds the mode bits, while the write data
//! latches the low PRG bank bits and the mirroring. The register is write
//! protected while `reg & 0x10` is set.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{
    chr8_read, chr8_write, horizontal_when, single_high_when, PrgMap,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 606 (New Star T4IN1).
pub struct Mapper606 {
    /// `$5000-$7FFF` register (`reg`).
    reg: u8,
    /// `Latch_data`.
    data: u8,
    /// 8 KiB PRG pages for `$8000-$FFFF`.
    prg: PrgMap,
}

impl Mapper606 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper606 {
        let mut board = Mapper606 {
            reg: 0,
            data: 0,
            prg: PrgMap::EMPTY,
        };
        board.sync(cart);
        board
    }

    /// Applies the register and latch.
    fn sync(&mut self, cart: &mut CartData) {
        let reg = self.reg;
        let data = self.data;
        if reg & 0x80 != 0 {
            let bank = i32::from(reg >> 2 & 0x08)
                | i32::from(reg >> 4 & 0x04)
                | i32::from(data & 0x03);
            self.prg.set32(cart, bank);
            cart.mirroring = single_high_when(data & 0x10 != 0);
        } else {
            let base = i32::from(reg >> 1 & 0x10) | i32::from(reg >> 3 & 0x08);
            self.prg.set16(cart, 0x8000, base | i32::from(data & 0x07));
            self.prg.set16(cart, 0xC000, base | 0x07);
            cart.mirroring = horizontal_when(data & 0x10 != 0);
        }
    }
}

impl Mapper for Mapper606 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.reg = 0;
        self.data = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg = 0;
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
        if self.reg & 0x10 == 0 {
            self.reg = value;
            self.sync(cart);
        }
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
