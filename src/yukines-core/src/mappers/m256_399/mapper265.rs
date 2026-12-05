//! Mapper 265 — BMC-T-262 multicart (`latch.c`).
//!
//! Split out of `mappers/nes2_latch_w1ba.rs`; latch timing, `$6000-$7FFF`
//! open-bus policy and save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, vertical_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 265.
pub struct Mapper265 {
    /// `latch.addr` / `Latch_address`.
    addr: u16,
    /// `latch.data` / `Latch_data`.
    data: u8,
    prg: PrgMap,
}

impl Mapper265 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper265 {
        let mut board = Mapper265 {
            addr: 0,
            data: 0,
            prg: PrgMap::EMPTY,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let addr = self.addr;
        let bank = i32::from((addr >> 3) & 0x60)
            | i32::from((addr >> 2) & 0x18)
            | i32::from(self.data & 0x07);
        if addr & 0x80 != 0 {
            if bank == 0 {
                self.prg.set32(cart, 0);
            } else {
                self.prg.set16(cart, 0x8000, bank);
                self.prg.set16(cart, 0xC000, bank);
            }
        } else {
            self.prg.set16(cart, 0x8000, bank);
            self.prg.set16(cart, 0xC000, bank | 0x07);
        }
        cart.mirroring = vertical_when(addr & 0x02 == 0);
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }
}

impl Mapper for Mapper265 {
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
        if self.addr & 0x2000 == 0 {
            self.addr = addr;
        }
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
