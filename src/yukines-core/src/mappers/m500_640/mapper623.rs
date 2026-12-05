//! Mapper 623 — J-2083 discrete latch multicart.
//!
//! A
//! `$5000-$5FFF` register (`reg`) with bit 3 set selects mirrored 16 KiB PRG
//! (`data & 0x0F`), otherwise 32 KiB (`data >> 1`). The header mirroring is
//! kept.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 623 (J-2083).
pub struct Mapper623 {
    /// `$5000-$5FFF` register (`reg`).
    reg: u8,
    /// `Latch_data`.
    data: u8,
    /// 8 KiB PRG pages for `$8000-$FFFF`.
    prg: PrgMap,
    /// Mirroring from the iNES header.
    header_mirroring: Mirroring,
}

impl Mapper623 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper623 {
        let mut board = Mapper623 {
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
        let reg = self.reg;
        let data = self.data;
        if reg & 0x08 != 0 {
            self.prg.set16(cart, 0x8000, i32::from(data & 0x0F));
            self.prg.set16(cart, 0xC000, i32::from(data & 0x0F) | 0x07);
        } else {
            self.prg.set32(cart, i32::from(data >> 1));
        }
        cart.mirroring = self.header_mirroring;
    }
}

impl Mapper for Mapper623 {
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
