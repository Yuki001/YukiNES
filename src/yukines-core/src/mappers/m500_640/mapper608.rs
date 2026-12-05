//! Mapper 608 — A-23 discrete latch multicart.
//!
//! The address
//! is latched only while the incoming A4 is low and A3 is high, `A<<3` selects
//! the PRG base with the data supplying the low three bits, and bit 2 drives
//! the mirroring.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, vertical_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 608 (A-23).
pub struct Mapper608 {
    /// `Latch_address`.
    addr: u16,
    /// `Latch_data`.
    data: u8,
    /// 8 KiB PRG pages for `$8000-$FFFF`.
    prg: PrgMap,
}

impl Mapper608 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper608 {
        let mut board = Mapper608 {
            addr: 0,
            data: 0,
            prg: PrgMap::EMPTY,
        };
        board.sync(cart);
        board
    }

    /// Applies the latches.
    fn sync(&mut self, cart: &mut CartData) {
        let addr = self.addr;
        let data = self.data;
        let base = i32::from(addr) << 3;
        self.prg.set16(cart, 0x8000, base | i32::from(data & 0x07));
        self.prg.set16(cart, 0xC000, base | 0x07);
        cart.mirroring = vertical_when(addr & 0x04 != 0);
    }
}

impl Mapper for Mapper608 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.addr = 0;
        self.data = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.addr = 0;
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
        // Address latched only with incoming A4 low and A3 high.
        let mut new_addr = addr;
        if !(addr & 0x0010 == 0 && addr & 0x0008 != 0) {
            new_addr = self.addr;
        }
        self.addr = new_addr;
        self.data = value;
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr8_read(cart, 0, addr & 0x1FFF)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        chr8_write(cart, 0, true, addr & 0x1FFF, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u16(self.addr);
        w.write_u8(self.data);
        self.prg.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.addr = r.read_u16()?;
        self.data = r.read_u8()?;
        self.prg.load(r)?;
        self.sync(cart);
        Ok(())
    }
}
