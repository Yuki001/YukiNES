//! Mapper 581 — ET-82 discrete latch multicart.
//!
//! A6/A7 of the
//! latch only change on a falling edge of A5 (edge-triggered address latch),
//! bit 5 also decides 32 KiB vs. 16 KiB PRG and CHR-RAM protection, and bit 7
//! drives the mirroring.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, horizontal_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 581 (ET-82).
pub struct Mapper581 {
    /// `Latch_address`.
    addr: u16,
    /// True while the main CHR chip accepts writes (`SetupCartCHRMapping`).
    chr_writable: bool,
    /// 8 KiB PRG pages for `$8000-$FFFF`.
    prg: PrgMap,
}

impl Mapper581 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper581 {
        let mut board = Mapper581 {
            addr: 0,
            chr_writable: true,
            prg: PrgMap::EMPTY,
        };
        board.sync(cart);
        board
    }

    /// Applies the latched address.
    fn sync(&mut self, cart: &mut CartData) {
        let addr = self.addr;
        let prg = i32::from((addr >> 1) & 0x20) | i32::from(addr & 0x1F);
        if addr & 0x20 != 0 {
            self.prg.set32(cart, prg >> 1);
        } else {
            self.prg.set16(cart, 0x8000, prg);
            self.prg.set16(cart, 0xC000, prg | 0x07);
        }
        // `SetupCartCHRMapping(..., Latch_address & 0x20 ? 0 : 1)`.
        self.chr_writable = addr & 0x0020 == 0;
        cart.mirroring = horizontal_when(addr & 0x80 != 0);
    }
}

impl Mapper for Mapper581 {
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
        self.prg.read(cart, addr).unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        // A6/A7 only change on a falling edge of A5.
        let mut new_addr = addr;
        if !(self.addr & 0x0020 != 0 && addr & 0x0020 == 0) {
            new_addr = (addr & !0x00C0) | (self.addr & 0x00C0);
        }
        self.addr = new_addr;
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr8_read(cart, 0, addr & 0x1FFF)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        chr8_write(cart, 0, self.chr_writable, addr & 0x1FFF, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u16(self.addr);
        w.write_bool(self.chr_writable);
        self.prg.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.addr = r.read_u16()?;
        self.chr_writable = r.read_bool()?;
        self.prg.load(r)?;
        self.sync(cart);
        Ok(())
    }
}
