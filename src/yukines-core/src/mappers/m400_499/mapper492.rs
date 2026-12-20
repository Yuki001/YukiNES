//! Mapper 492 — K-3069/12-28 multicart (`asic_latch.c`).
//!
//! Split out of `mappers/nes2_latch_w1ba.rs`; PRG and CHR banks are both
//! decoded from the write address and the save-state round-trip is unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, horizontal_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 492.
pub struct Mapper492 {
    /// `latch.addr` / `Latch_address` (the only latched value).
    addr: u16,
    prg: PrgMap,
    /// 8 KiB CHR bank (`setchr8`).
    chr8: i32,
}

impl Mapper492 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper492 {
        let mut board = Mapper492 {
            addr: 0,
            prg: PrgMap::EMPTY,
            chr8: 0,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let addr = if cart.mapper_number == 748 {
            self.addr & 0x3F
        } else {
            self.addr
        };
        if addr & 0x20 != 0 {
            self.prg.set32(cart, i32::from(addr >> 4));
        } else {
            self.prg.set16(cart, 0x8000, i32::from(addr >> 3));
            self.prg.set16(cart, 0xC000, i32::from(addr >> 3));
        }
        self.chr8 = i32::from((addr >> 1) & 0x03) | i32::from((addr >> 2) & 0x0C);
        cart.mirroring = horizontal_when(addr & 0x01 != 0);
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }
}

impl Mapper for Mapper492 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.addr = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.addr = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.mapped_read(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.mapped_read(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        self.addr = addr;
        self.sync(cart);
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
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
        self.chr8 = r.read_i32()?;
        self.prg.load(r)?;
        self.sync(cart);
        Ok(())
    }
}
