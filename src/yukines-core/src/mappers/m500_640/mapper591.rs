//! Mapper 591 — 07027/810543 discrete latch multicart.
//!
//! A2/A3 both
//! set selects 32 KiB PRG (`A>>2`), otherwise mirrored 16 KiB (`A>>1`); the
//! whole address also selects the CHR bank and bit 3 drives the mirroring.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, vertical_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 591 (07027/810543).
pub struct Mapper591 {
    /// `Latch_address`.
    addr: u16,
    /// 8 KiB PRG pages for `$8000-$FFFF`.
    prg: PrgMap,
    /// 8 KiB CHR bank.
    chr8: i32,
}

impl Mapper591 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper591 {
        let mut board = Mapper591 {
            addr: 0,
            prg: PrgMap::EMPTY,
            chr8: 0,
        };
        board.sync(cart);
        board
    }

    /// Applies the latched address.
    fn sync(&mut self, cart: &mut CartData) {
        let addr = self.addr;
        if addr & 0x0C == 0x0C {
            self.prg.set32(cart, i32::from(addr >> 2));
        } else {
            let bank = i32::from(addr >> 1);
            self.prg.set16(cart, 0x8000, bank);
            self.prg.set16(cart, 0xC000, bank);
        }
        self.chr8 = i32::from(addr);
        cart.mirroring = vertical_when(addr & 0x08 != 0);
    }
}

impl Mapper for Mapper591 {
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
        self.addr = addr;
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr8_read(cart, self.chr8, addr & 0x1FFF)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        chr8_write(cart, self.chr8, true, addr & 0x1FFF, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u16(self.addr);
        self.prg.save(w);
        w.write_i32(self.chr8);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.addr = r.read_u16()?;
        self.prg.load(r)?;
        self.chr8 = r.read_i32()?;
        self.sync(cart);
        Ok(())
    }
}
