//! Mapper 340 — K-3036/K-3055 multicart (`asic_latch.c`).
//!
//! Split out of `mappers/nes2_latch_w1ba.rs`; the NROM-mode CHR-ROM write
//! protection, the submapper-dependent mirroring and the save-state
//! round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, horizontal_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 340.
pub struct Mapper340 {
    submapper: u8,
    /// `latch.addr` / `Latch_address`.
    addr: u16,
    /// `latch.data` / `Latch_data`.
    data: u8,
    prg: PrgMap,
    /// False while NROM mode maps CHR-ROM (`SetupCartCHRMapping(..., rom)`).
    chr_writable: bool,
}

impl Mapper340 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper340 {
        let mut board = Mapper340 {
            submapper: cart.submapper,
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
        let prg = i32::from((addr >> 2) & 0x20) | i32::from(addr & 0x1F);
        if addr & 0x20 != 0 {
            self.prg.set32(cart, prg >> 1);
            cart.mirroring = horizontal_when(addr & 0x04 != 0);
        } else {
            self.prg.set16(cart, 0x8000, prg);
            self.prg.set16(cart, 0xC000, prg | 0x07);
            let high = (addr & 0x40 != 0 && self.submapper != 1)
                || (addr & 0x08 == 0 && addr & 0x10 != 0 && self.submapper == 1);
            cart.mirroring = horizontal_when(high);
        }
        // NROM mode maps CHR-ROM: writes to CHR-RAM are protected.
        self.chr_writable = addr & 0x20 == 0;
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }
}

impl Mapper for Mapper340 {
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
