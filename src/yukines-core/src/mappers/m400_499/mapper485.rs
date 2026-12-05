//! Mapper 485 — 0359 multicart (`latch.c`).
//!
//! Split out of `mappers/nes2_latch_w1ba.rs`; the `$5000-$5FFF` base register,
//! the data latch handler and the save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 485.
pub struct Mapper485 {
    /// `latch.data` / `Latch_data` (the address latch is never used).
    data: u8,
    /// `reg` (`regs[0]`), written at `$5000-$5FFF`.
    reg: u8,
    prg: PrgMap,
}

impl Mapper485 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper485 {
        let mut board = Mapper485 {
            data: 0,
            reg: 0,
            prg: PrgMap::EMPTY,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let d = i32::from(self.data);
        let reg = i32::from(self.reg);
        if d & 0x20 != 0 {
            self.prg.set16(cart, 0x8000, (d & 0x1F) | (reg << 5));
            self.prg.set16(cart, 0xC000, (d & 0x1F) | (reg << 5));
        } else {
            self.prg.set32(cart, (d >> 1 & 0x0F) | (reg << 4));
        }
        cart.mirroring = match (d & 0x80 != 0, d & 0x40 != 0) {
            (true, true) => Mirroring::SingleHigh,
            (true, false) => Mirroring::Horizontal,
            (false, true) => Mirroring::Vertical,
            (false, false) => Mirroring::SingleLow,
        };
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }
}

impl Mapper for Mapper485 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.data = 0;
        self.reg = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg = 0;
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
        self.data = value;
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (0x5000..=0x5FFF).contains(&addr) {
            self.reg = value;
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
        self.prg.load(r)?;
        self.sync(cart);
        Ok(())
    }
}
