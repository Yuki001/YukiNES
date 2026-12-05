//! Mapper 454 — 110-in-1 multicart (`latch.c`).
//!
//! Split out of `mappers/nes2_latch_w1ba.rs`; the `A8`-locked data-only latch
//! path, the NROM/UNROM bank arithmetic, the CHR-ROM write protection and the
//! save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, horizontal_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 454.
pub struct Mapper454 {
    /// `latch.addr` / `Latch_address`.
    addr: u16,
    /// `latch.data` / `Latch_data`.
    data: u8,
    prg: PrgMap,
    /// False while NROM mode maps CHR-ROM.
    chr_writable: bool,
}

impl Mapper454 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper454 {
        let mut board = Mapper454 {
            addr: 0,
            data: 0,
            prg: PrgMap::EMPTY,
            chr_writable: true,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let addr = self.addr;
        let prg = i32::from((addr >> 3) & 0x20) | i32::from((addr >> 2) & 0x1F);
        let cpu_a14 = i32::from(addr & 0x01);
        let nrom = i32::from((addr >> 7) & 0x01);
        let unrom = i32::from((addr >> 8) & 0x01);
        let low = ((prg & !cpu_a14) & !(0x07 * unrom)) | (i32::from(self.data) * unrom);
        let high = ((prg | cpu_a14) & !(0x1F * (1 - nrom) * (1 - unrom))) | (0x07 * unrom);
        self.prg.set16(cart, 0x8000, low);
        self.prg.set16(cart, 0xC000, high);
        self.chr_writable = addr & 0x80 == 0;
        cart.mirroring = horizontal_when((addr >> 1) & 1 != 0);
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }
}

impl Mapper for Mapper454 {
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
        if self.addr & 0x0100 != 0 {
            self.data = value & 0x07;
        } else {
            self.data = value;
            self.addr = addr;
        }
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr8_read(cart, 0, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        chr8_write(cart, 0, self.chr_writable, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u16(self.addr);
        w.write_u8(self.data);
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
        self.data = r.read_u8()?;
        self.chr_writable = r.read_bool()?;
        self.prg.load(r)?;
        self.sync(cart);
        Ok(())
    }
}
