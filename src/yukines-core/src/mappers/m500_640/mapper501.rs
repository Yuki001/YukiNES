//! Mapper 501 — Yhc-001 multicart (`latch.c`, 4 KiB low window).
//!
//! Split out of `mappers/nes2_latch_w1ba.rs`; the read-only 4 KiB
//! `$7000-$7FFF` window, the `$6000-$6FFF` bank base (with the `regs[1]` bit 7
//! write gate), the open bus below `$7000` and the save-state round-trip are
//! unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, single_high_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 501.
pub struct Mapper501 {
    /// `latch.data` / `Latch_data`.
    data: u8,
    /// `regs[0]` (bank base); `regs[1]` is only read for its write gate.
    reg: u8,
    /// `regs[1]`, the `$6000-$6FFF` write gate.
    gate: u8,
    prg: PrgMap,
}

impl Mapper501 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper501 {
        let mut board = Mapper501 {
            data: 0,
            reg: 0,
            gate: 0,
            prg: PrgMap::EMPTY,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.prg.set4(cart, 0);
        self.prg.set32(
            cart,
            (i32::from(self.reg) << 2) + i32::from(self.data & 0x07),
        );
        cart.mirroring = single_high_when(self.data & 0x10 != 0);
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }
}

impl Mapper for Mapper501 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.data = 0;
        self.reg = 0;
        self.gate = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg = 0;
        self.gate = 0;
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
        self.data = value;
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        // `$7000-$7FFF` is a 4 KiB read-only PRG window.
        if addr >= 0x7000 {
            self.mapped_read(cart, addr)
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x7000 && self.gate & 0x80 == 0 {
            if addr & 1 == 0 {
                self.reg = value;
            } else {
                self.gate = value;
            }
            self.sync(cart);
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr8_read(cart, 0, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        chr8_write(cart, 0, true, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.data);
        w.write_u8(self.reg);
        w.write_u8(self.gate);
        self.prg.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.data = r.read_u8()?;
        self.reg = r.read_u8()?;
        self.gate = r.read_u8()?;
        self.prg.load(r)?;
        self.sync(cart);
        Ok(())
    }
}
