//! Mapper 439 — YS2309 multicart (`latch.c`).
//!
//! Split out of `mappers/nes2_latch_w1ba.rs`; the data-only latch handler, the
//! `$6000-$7FFF` register pair, the DIP value that answers that whole window,
//! the power-on `$FF` registers and the save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, horizontal_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 439.
pub struct Mapper439 {
    /// `latch.data` / `Latch_data` (the address latch is never used).
    data: u8,
    /// `regs[0]` / `regs[1]`, written at `$6000-$7FFF`.
    regs: [u8; 2],
    /// DIP switch value (`pad`).
    pad: u8,
    prg: PrgMap,
}

impl Mapper439 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper439 {
        let mut board = Mapper439 {
            data: 0,
            regs: [0; 2],
            pad: cart.dip_switch,
            prg: PrgMap::EMPTY,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let base = i32::from(self.regs[0] >> 1 & !0x07);
        self.prg
            .set16(cart, 0x8000, base | i32::from(self.data & 0x07));
        self.prg.set16(cart, 0xC000, base | 0x07);
        cart.mirroring = horizontal_when((self.data >> 7) & 1 != 0);
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }
}

impl Mapper for Mapper439 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.pad = value;
        self.sync(cart);
        true
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.data = 0;
        self.regs = [0xFF; 2];
        self.pad = cart.dip_switch;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.pad = self.pad.wrapping_add(1);
        self.regs = [0xFF; 2];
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
        self.data = if self.regs[0] & 0x80 == 0 {
            (self.data & !0x07) | (value & 0x07)
        } else {
            value
        };
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        // The board answers with the DIP value everywhere in the window.
        self.pad
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.regs[usize::from(addr & 1)] = value;
        self.sync(cart);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr8_read(cart, 0, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        chr8_write(cart, 0, true, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.data);
        w.write_bytes(&self.regs);
        w.write_u8(self.pad);
        self.prg.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.data = r.read_u8()?;
        r.read_into(&mut self.regs)?;
        self.pad = r.read_u8()?;
        self.prg.load(r)?;
        self.sync(cart);
        Ok(())
    }
}
