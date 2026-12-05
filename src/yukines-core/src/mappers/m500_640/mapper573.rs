//! Mapper 573 — 5068 multicart (`asic_latch.c`, open bus + address lock).
//!
//! Split out of `mappers/nes2_latch_w1ba.rs`; the `A5` address lock, the
//! AND-type bus conflict, the large-ROM open bus read and the save-state
//! round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 573.
pub struct Mapper573 {
    /// `latch.addr` / `Latch_address`.
    addr: u16,
    /// `latch.data` / `Latch_data`.
    data: u8,
    prg: PrgMap,
}

impl Mapper573 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper573 {
        let mut board = Mapper573 {
            addr: 0,
            data: 0,
            prg: PrgMap::EMPTY,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let base = i32::from(self.addr) << 3;
        if self.addr & 0x02 != 0 {
            self.prg
                .set16(cart, 0x8000, (base & 0x10) | i32::from(self.data & 0x0F));
            self.prg.set16(cart, 0xC000, (base & 0x10) | 0x0F);
        } else {
            self.prg
                .set16(cart, 0x8000, (base & 0x18) | i32::from(self.data & 0x07));
            self.prg.set16(cart, 0xC000, (base & 0x18) | 0x07);
        }
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }

    fn intercept(&self, cart: &CartData, open_bus: u8) -> Option<u8> {
        // Keyed on the *latched write address*, not on the address being read.
        (cart.prg_bank_count(16384) > 8 && self.addr & 0x0010 != 0).then_some(open_bus)
    }
}

impl Mapper for Mapper573 {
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

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if let Some(byte) = self.intercept(cart, ctx.open_bus) {
            return byte;
        }
        self.mapped_read(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if let Some(byte) = self.intercept(cart, ctx.open_bus) {
            return byte;
        }
        self.mapped_read(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        let rom = self.mapped_read(cart, addr);
        // Once A5 is set, only the inner bank bits can change.
        let new_addr = if self.addr & 0x0020 != 0 {
            self.addr
        } else {
            addr
        };
        self.addr = new_addr;
        self.data = value & rom;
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
