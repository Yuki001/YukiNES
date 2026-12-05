//! Mapper 625 — ET-20 discrete latch multicart.
//!
//! The PRG bank
//! is built from data bits 0-6 plus address bit 5 (with the `0x40`/`0x20` swap)
//! and A3 locks the address latch while freezing the low data bits.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, vertical_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 625 (ET-20).
pub struct Mapper625 {
    /// `Latch_address`.
    addr: u16,
    /// `Latch_data`.
    data: u8,
    /// 8 KiB PRG pages for `$8000-$FFFF`.
    prg: PrgMap,
}

impl Mapper625 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper625 {
        let mut board = Mapper625 {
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
        let mut prg = i32::from(data >> 1 & 0x40)
            | i32::from(addr << 5 & 0x20)
            | i32::from(data & 0x1F);
        if prg & 0x40 != 0 {
            prg ^= 0x20;
        }
        if addr & 0x08 != 0 {
            self.prg.set16(cart, 0x8000, prg);
            self.prg.set16(cart, 0xC000, prg | 0x07);
        } else if data & 0x20 != 0 {
            self.prg.set16(cart, 0x8000, prg);
            self.prg.set16(cart, 0xC000, prg);
        } else {
            self.prg.set32(cart, prg >> 1);
        }
        cart.mirroring = vertical_when(data & 0x40 != 0);
    }
}

impl Mapper for Mapper625 {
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
        // A3 of the latch locks the address and freezes the low data bits.
        let mut new_addr = addr;
        let mut new_value = value;
        if self.addr & 0x0008 != 0 {
            new_addr = self.addr;
            new_value = (self.data & !0x07) | (value & 0x07);
        }
        self.addr = new_addr;
        self.data = new_value;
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
