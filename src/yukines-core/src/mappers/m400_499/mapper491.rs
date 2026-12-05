//! Mapper 491 — Sane Ting 5-in-1 multicart (`asic_latch.c`).
//!
//! Split out of `mappers/nes2_latch_w1ba.rs`; only the write address drives the
//! board, and the save-state round-trip is unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, horizontal_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 491.
pub struct Mapper491 {
    /// `latch.addr` / `Latch_address`.
    addr: u16,
    /// `latch.data` / `Latch_data` (CHR bank only).
    data: u8,
    prg: PrgMap,
    /// 8 KiB CHR bank (`setchr8`).
    chr8: i32,
}

impl Mapper491 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper491 {
        let mut board = Mapper491 {
            addr: 0,
            data: 0,
            prg: PrgMap::EMPTY,
            chr8: 0,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        if self.addr & 0x08 != 0 {
            self.prg.set16(cart, 0x8000, i32::from(self.addr));
            self.prg.set16(cart, 0xC000, i32::from(self.addr));
        } else {
            self.prg.set32(cart, i32::from(self.addr >> 1));
        }
        self.chr8 = i32::from(self.data);
        cart.mirroring = horizontal_when(self.addr & 0x10 != 0);
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }
}

impl Mapper for Mapper491 {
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
        self.addr = addr;
        self.data = value;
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
        w.write_u8(self.data);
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
        self.data = r.read_u8()?;
        self.chr8 = r.read_i32()?;
        self.prg.load(r)?;
        self.sync(cart);
        Ok(())
    }
}
