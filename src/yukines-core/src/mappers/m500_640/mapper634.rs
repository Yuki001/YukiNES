//! Mapper 634 — 125 discrete data-latch multicart.
//!
//! The write
//! data is the bank register (bit 7 selects 32 KiB `data >> 4`, otherwise
//! mirrored 16 KiB), the whole byte selects CHR and bit 0 drives the mirroring.
//! Power-on/reset force `data = 0x80`.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, horizontal_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Power-on/reset latch value.
const RESET_DATA: u8 = 0x80;

/// Mapper 634 (125).
pub struct Mapper634 {
    /// `Latch_data`.
    data: u8,
    /// 8 KiB PRG pages for `$8000-$FFFF`.
    prg: PrgMap,
    /// 8 KiB CHR bank.
    chr8: i32,
}

impl Mapper634 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper634 {
        let mut board = Mapper634 {
            data: 0,
            prg: PrgMap::EMPTY,
            chr8: 0,
        };
        board.sync(cart);
        board
    }

    /// Applies the latched data.
    fn sync(&mut self, cart: &mut CartData) {
        let data = self.data;
        let bank = i32::from(data >> 4);
        if data & 0x80 != 0 {
            self.prg.set32(cart, bank);
        } else {
            self.prg.set16(cart, 0x8000, bank);
            self.prg.set16(cart, 0xC000, bank);
        }
        self.chr8 = i32::from(data);
        cart.mirroring = horizontal_when(data & 0x01 != 0);
    }
}

impl Mapper for Mapper634 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.data = RESET_DATA;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.data = RESET_DATA;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        self.data = value;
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
        w.write_u8(self.data);
        self.prg.save(w);
        w.write_i32(self.chr8);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.data = r.read_u8()?;
        self.prg.load(r)?;
        self.chr8 = r.read_i32()?;
        self.sync(cart);
        Ok(())
    }
}
