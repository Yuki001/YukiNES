//! Mapper 277 — UNROM/NROM multicart (`latch.c`).
//!
//! Split out of `mappers/nes2_latch_w1ba.rs`; latch timing, `$6000-$7FFF`
//! open-bus policy and save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, horizontal_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 277.
pub struct Mapper277 {
    /// `latch.data` / `Latch_data` (only the data byte is latched).
    data: u8,
    prg: PrgMap,
    /// Header mirroring, used while the board is in UNROM mode.
    header_mirroring: Mirroring,
}

impl Mapper277 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper277 {
        let mut board = Mapper277 {
            data: 0,
            prg: PrgMap::EMPTY,
            header_mirroring: cart.mirroring,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let data = self.data;
        let bank = i32::from(data);
        if data & 0x01 == 0 && data & 0x08 != 0 {
            self.prg.set16(cart, 0x8000, bank & !1);
            self.prg.set16(cart, 0xC000, bank | 1);
        } else if data & 0x08 != 0 {
            self.prg.set16(cart, 0x8000, bank);
            self.prg.set16(cart, 0xC000, bank);
        } else {
            self.prg.set16(cart, 0x8000, bank);
            self.prg.set16(cart, 0xC000, bank | 0x07);
        }
        cart.mirroring = if data & 0x08 != 0 {
            horizontal_when(data & 0x10 != 0)
        } else {
            self.header_mirroring
        };
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }
}

impl Mapper for Mapper277 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.data = 0x08;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.data = 0x08;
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
        if self.data & 0x20 == 0 {
            self.data = value;
            self.sync(cart);
        }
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
