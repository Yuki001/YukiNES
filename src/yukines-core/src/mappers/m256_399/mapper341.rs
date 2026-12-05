//! Mapper 341 — TJ-03 multicart (`asic_latch.c`).
//!
//! Split out of `mappers/nes2_latch_w1ba.rs`; submapper 1's `A7..A4 == $A`
//! address latch gate and the save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, horizontal_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 341.
pub struct Mapper341 {
    submapper: u8,
    /// `latch.addr` / `Latch_address`.
    addr: u16,
    prg: PrgMap,
    /// 8 KiB CHR bank (`setchr8`), driven by the latched address.
    chr8: i32,
}

impl Mapper341 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper341 {
        let mut board = Mapper341 {
            submapper: cart.submapper,
            addr: 0,
            prg: PrgMap::EMPTY,
            chr8: 0,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let bank = i32::from(self.addr >> 8);
        self.prg.set32(cart, bank);
        self.chr8 = bank;
        let bit = if self.submapper == 1 { 0x0800 } else { 0x0200 };
        cart.mirroring = horizontal_when(self.addr & bit != 0);
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }
}

impl Mapper for Mapper341 {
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
        let mut new_addr = addr;
        if self.submapper == 1 {
            // Address only latched when the new A7..A4 nibble is $A.
            if (addr & 0x00F0) != 0x00A0 {
                new_addr = self.addr;
            }
        }
        self.addr = new_addr;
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
