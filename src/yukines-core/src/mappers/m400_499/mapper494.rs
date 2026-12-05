//! Mapper 494 — CH512K/OK-103 multicart (`asic_latch.c`, DIP open bus).
//!
//! Split out of `mappers/nes2_latch_w1ba.rs`; the address-only latch, the
//! DIP-gated open bus on `$8000-$FFFF` reads, the reset DIP step and the
//! save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, horizontal_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 494.
pub struct Mapper494 {
    /// `latch.addr` / `Latch_address` (the only latched value).
    addr: u16,
    /// DIP switch value (`pad`).
    pad: u8,
    prg: PrgMap,
    /// 8 KiB CHR bank (`setchr8`).
    chr8: i32,
}

impl Mapper494 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper494 {
        let mut board = Mapper494 {
            addr: 0,
            pad: cart.dip_switch,
            prg: PrgMap::EMPTY,
            chr8: 0,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let addr = self.addr;
        if addr & 0x0100 != 0 {
            if addr & 0x0001 != 0 {
                self.prg.set16(cart, 0x8000, i32::from(addr >> 2));
                self.prg.set16(cart, 0xC000, i32::from(addr >> 2));
            } else {
                self.prg.set32(cart, i32::from(addr >> 3));
            }
        } else {
            self.prg.set16(cart, 0x8000, i32::from(addr >> 2));
            self.prg.set16(cart, 0xC000, i32::from(addr >> 2) | 0x07);
        }
        self.chr8 = i32::from((addr >> 5) & 0x07) | i32::from((addr >> 1) & 0x08);
        cart.mirroring = horizontal_when(addr & 0x0002 != 0);
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }

    fn intercept(&self, open_bus: u8) -> Option<u8> {
        // Keyed on the *latched write address*, not on the address being read.
        (self.addr & 0x0100 == 0 && self.addr & 0x0001 != 0 && self.pad & 1 != 0)
            .then_some(open_bus)
    }
}

impl Mapper for Mapper494 {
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
        self.pad = cart.dip_switch;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.pad = self.pad.wrapping_add(1);
        self.addr = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if let Some(byte) = self.intercept(ctx.open_bus) {
            return byte;
        }
        self.mapped_read(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if let Some(byte) = self.intercept(ctx.open_bus) {
            return byte;
        }
        self.mapped_read(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        self.addr = addr;
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.mapped_read(cart, addr)
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr8_read(cart, self.chr8, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        chr8_write(cart, self.chr8, true, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u16(self.addr);
        w.write_u8(self.pad);
        w.write_i32(self.chr8);
        self.prg.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.addr = r.read_u16()?;
        self.pad = r.read_u8()?;
        self.chr8 = r.read_i32()?;
        self.prg.load(r)?;
        self.sync(cart);
        Ok(())
    }
}
