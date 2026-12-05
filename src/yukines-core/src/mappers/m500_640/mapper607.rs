//! Mapper 607 — 4705 discrete latch multicart.
//!
//! A
//! `$6000-$7FFF` register (`reg`) picks the PRG mode and mirroring, the write
//! data picks the low bank bits, and `reg & 0x0C` makes `$8000-$FFFF` reads
//! return open bus.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, horizontal_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 607 (4705).
pub struct Mapper607 {
    /// `$5000-$7FFF` register (`reg`).
    reg: u8,
    /// `Latch_data`.
    data: u8,
    /// 8 KiB PRG pages for `$8000-$FFFF`.
    prg: PrgMap,
}

impl Mapper607 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper607 {
        let mut board = Mapper607 {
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
        if reg & 0x10 != 0 {
            let base = i32::from(reg) << 3 & !0x07;
            self.prg.set16(cart, 0x8000, base | i32::from(data & 0x07));
            self.prg.set16(cart, 0xC000, base | 0x07);
        } else {
            let bank = i32::from(reg) << 3 & 0x04 | i32::from(data >> 1 & 0x03);
            self.prg.set32(cart, bank);
        }
        cart.mirroring = horizontal_when(reg & 0x20 != 0);
    }

    /// Open-bus reply while the register disables the PRG chip.
    fn intercept(&self, open_bus: u8) -> Option<u8> {
        (self.reg & 0x0C != 0).then_some(open_bus)
    }
}

impl Mapper for Mapper607 {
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

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if let Some(byte) = self.intercept(ctx.open_bus) {
            return byte;
        }
        self.prg.read(cart, addr).unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if let Some(byte) = self.intercept(ctx.open_bus) {
            return byte;
        }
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
