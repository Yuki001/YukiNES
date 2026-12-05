//! Mapper 610 — J-2042 discrete latch multicart.
//!
//! A
//! `$5000-$5FFF` register (`reg`) selects 32 KiB vs. mirrored 16 KiB PRG plus
//! the mirroring, and the write data adds two CHR bank bits.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, horizontal_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 610 (J-2042).
pub struct Mapper610 {
    /// `$5000-$5FFF` register (`reg`).
    reg: u8,
    /// `Latch_data`.
    data: u8,
    /// 8 KiB PRG pages for `$8000-$FFFF`.
    prg: PrgMap,
    /// 8 KiB CHR bank.
    chr8: i32,
}

impl Mapper610 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper610 {
        let mut board = Mapper610 {
            reg: 0,
            data: 0,
            prg: PrgMap::EMPTY,
            chr8: 0,
        };
        board.sync(cart);
        board
    }

    /// Applies the register and latch.
    fn sync(&mut self, cart: &mut CartData) {
        let reg = self.reg;
        let data = self.data;
        if reg & 0x10 != 0 {
            let bank = i32::from(reg) << 1;
            self.prg.set16(cart, 0x8000, bank);
            self.prg.set16(cart, 0xC000, bank);
        } else {
            self.prg.set32(cart, i32::from(reg));
        }
        self.chr8 = i32::from(reg) << 2 | i32::from(data & 0x03);
        cart.mirroring = horizontal_when(reg & 0x08 != 0);
    }
}

impl Mapper for Mapper610 {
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

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if !(0x5000..=0x5FFF).contains(&addr) {
            return;
        }
        self.reg = value;
        self.sync(cart);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr8_read(cart, self.chr8, addr & 0x1FFF)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        chr8_write(cart, self.chr8, true, addr & 0x1FFF, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.reg);
        w.write_u8(self.data);
        self.prg.save(w);
        w.write_i32(self.chr8);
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
        self.chr8 = r.read_i32()?;
        self.sync(cart);
        Ok(())
    }
}
