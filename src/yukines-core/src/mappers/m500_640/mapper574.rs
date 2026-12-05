//! Mapper 574 — FC-40 multicart (`asic_latch.c`, partial address lock).
//!
//! Split out of `mappers/nes2_latch_w1ba.rs`; the `A7` lock that keeps only
//! `A0-A1` updating, the `A5`/`A6` bank granularity and the save-state
//! round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{
    chr8_read, chr8_write, horizontal_when, single_high_when, PrgMap,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 574.
pub struct Mapper574 {
    /// `latch.addr` / `Latch_address`.
    addr: u16,
    /// `latch.data` / `Latch_data`.
    data: u8,
    prg: PrgMap,
}

impl Mapper574 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper574 {
        let mut board = Mapper574 {
            addr: 0,
            data: 0,
            prg: PrgMap::EMPTY,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let a = i32::from(self.addr);
        let d = i32::from(self.data);
        if a & 0x40 != 0 {
            self.prg.set32(cart, (a >> 2 & !0x07) | (d & 0x07));
        } else if a & 0x20 != 0 {
            self.prg.set32(cart, (a >> 2 & !0x03) | (d & 0x03));
        } else {
            self.prg.set32(cart, (a >> 2 & !0x03) | (a & 0x03));
        }
        cart.mirroring = if a & 0x60 != 0 {
            single_high_when(d & 0x10 != 0)
        } else {
            horizontal_when(d & 0x10 != 0)
        };
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }
}

impl Mapper for Mapper574 {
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
        self.mapped_read(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.mapped_read(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        // After the lock bit is set only A0-A1 keep updating.
        self.addr = if self.addr & 0x0080 != 0 {
            (self.addr & !0x0003) | (addr & 0x0003)
        } else {
            addr
        };
        self.data = value;
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.mapped_read(cart, addr)
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr8_read(cart, 0, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        chr8_write(cart, 0, true, addr, value);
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
