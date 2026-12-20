//! Mapper 579 — T-215 multicart (`asic_latch.c`, address lock).
//!
//! Split out of `mappers/nes2_latch_w1ba.rs`; the `A9` lock that keeps only
//! `A2-A4` updating, the AND-type bus conflict, the CHR-ROM write protection
//! and the save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, horizontal_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 579.
pub struct Mapper579 {
    /// `latch.addr` / `Latch_address` (the only latched value).
    addr: u16,
    prg: PrgMap,
    /// False while the board maps CHR-ROM.
    chr_writable: bool,
    has_ram: bool,
}

impl Mapper579 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper579 {
        let mut board = Mapper579 {
            addr: 0,
            prg: PrgMap::EMPTY,
            chr_writable: true,
            has_ram: cart.mapper_number == 751,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let prg = i32::from(self.addr >> 2 & 0x1F);
        if self.addr & 0x0200 != 0 {
            let low = if self.has_ram {
                prg & !i32::from(self.addr & 1)
            } else {
                prg
            };
            self.prg.set16(cart, 0x8000, low);
            self.prg.set16(cart, 0xC000, prg | 0x07);
        } else if self.addr & 0x0001 != 0 {
            self.prg.set32(cart, prg >> 1);
        } else {
            self.prg.set16(cart, 0x8000, prg);
            self.prg.set16(cart, 0xC000, prg);
        }
        self.chr_writable = self.addr & 0x80 == 0;
        cart.mirroring = horizontal_when(self.addr & 0x0002 != 0);
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }
}

impl Mapper for Mapper579 {
    fn wram_enabled(&self) -> bool {
        self.has_ram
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
        // Once A9 is set only A2-A4 keep updating.
        self.addr = if self.addr & 0x0200 != 0 {
            (addr & 0x001C) | (self.addr & !0x001C)
        } else {
            addr
        };
        self.sync(cart);
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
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
