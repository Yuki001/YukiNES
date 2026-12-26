//! Mapper 575 / 732 — W-03 multicart.
//!
//! Split out of `mappers/nes2_latch_w1ba.rs`; both PRG and CHR banks are
//! decoded from the write address and the save-state round-trip is unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, horizontal_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 575.
pub struct Mapper575 {
    /// `latch.addr` / `Latch_address` (the only latched value).
    addr: u16,
    prg: PrgMap,
    /// 8 KiB CHR bank (`setchr8`).
    chr8: i32,
}

impl Mapper575 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper575 {
        let mut board = Mapper575 {
            addr: 0,
            prg: PrgMap::EMPTY,
            chr8: 0,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        if self.addr & 0x06 == 0x06 {
            self.prg.set32(cart, i32::from(self.addr >> 1));
        } else {
            self.prg.set16(cart, 0x8000, i32::from(self.addr));
            self.prg.set16(cart, 0xC000, i32::from(self.addr));
        }
        self.chr8 = i32::from(self.addr);
        cart.mirroring = horizontal_when(self.addr & 0x08 != 0);
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }
}

impl Mapper for Mapper575 {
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

    fn peek_cpu_wram(&self, cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        if cart.mapper_number == 732 {
            ctx.open_bus
        } else {
            0
        }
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
