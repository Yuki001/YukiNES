//! Mapper 564 — bd23.pcb multicart (`asic_latch.c`).
//!
//! Split out of `mappers/nes2_latch_w1ba.rs`; the lock bit that freezes the mode
//! bits of the data latch and the save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{
    chr8_read, chr8_write, horizontal_when, single_high_when, PrgMap,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 564.
pub struct Mapper564 {
    /// `latch.data` / `Latch_data` (the address latch is never used).
    data: u8,
    prg: PrgMap,
}

impl Mapper564 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper564 {
        let mut board = Mapper564 {
            data: 0,
            prg: PrgMap::EMPTY,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let d = i32::from(self.data);
        self.prg.set32(cart, d);
        cart.mirroring = if self.data & 0x20 != 0 {
            single_high_when(self.data & 0x10 != 0)
        } else {
            horizontal_when(self.data & 0x10 != 0)
        };
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }
}

impl Mapper for Mapper564 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.data = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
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
        // After the lock bit is set, only the mode-specific inner bits of the
        // data latch keep being written.
        self.data = if self.data & 0x20 != 0 {
            if self.data & 0x08 != 0 {
                (self.data & 0x28) | (value & !0x28)
            } else {
                (self.data & 0x2C) | (value & !0x2C)
            }
        } else {
            value
        };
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
        w.write_u8(self.data);
        self.prg.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.data = r.read_u8()?;
        self.prg.load(r)?;
        self.sync(cart);
        Ok(())
    }
}
