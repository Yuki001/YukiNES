//! Mapper 482 — K-1079 multicart (`latch.c`).
//!
//! Split out of `mappers/nes2_latch_w1ba.rs`; the `$8000`-read DIP substitution,
//! the power-on DIP clear, the reset DIP step and the save-state round-trip are
//! unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, horizontal_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 482.
pub struct Mapper482 {
    /// `latch.addr` / `Latch_address`.
    addr: u16,
    /// `latch.data` / `Latch_data`.
    data: u8,
    /// DIP switch value (`pad`).
    pad: u8,
    prg: PrgMap,
}

impl Mapper482 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper482 {
        let mut board = Mapper482 {
            addr: 0,
            data: 0,
            pad: cart.dip_switch,
            prg: PrgMap::EMPTY,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let d = i32::from(self.data);
        if d & 0x80 != 0 {
            self.prg.set16(cart, 0x8000, d & 0x3F);
            self.prg.set16(cart, 0xC000, d & 0x3F);
        } else {
            self.prg.set32(cart, d >> 1 & 0x1F);
        }
        cart.mirroring = horizontal_when(d & 0x40 != 0);
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }

    fn intercept(&self) -> Option<u8> {
        // Keyed on the *latched write address*, not on the address being read.
        ((self.addr & 0x0003) == 0x0003).then_some(self.pad & 0x07)
    }
}

impl Mapper for Mapper482 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.pad = value;
        self.sync(cart);
        true
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.addr = 0;
        self.data = 0;
        self.pad = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.pad = self.pad.wrapping_add(1);
        self.data = 0;
        self.addr = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if let Some(byte) = self.intercept() {
            return byte;
        }
        self.mapped_read(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if let Some(byte) = self.intercept() {
            return byte;
        }
        self.mapped_read(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        self.addr = addr;
        self.data = value;
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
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
        w.write_u8(self.pad);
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
        self.pad = r.read_u8()?;
        self.prg.load(r)?;
        self.sync(cart);
        Ok(())
    }
}
