//! Mapper 580 / 731 — ET-156 discrete latch multicart.
//!
//! The write
//! address is the register. Bit 0 selects 32 KiB (`A>>5`) or mirrored 16 KiB
//! (`A>>4`) PRG, bits 2-4 select the 8 KiB CHR bank and bit 1 drives the
//! mirroring.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, horizontal_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 580 (ET-156).
pub struct Mapper580 {
    /// `Latch_address`.
    addr: u16,
    /// 8 KiB PRG pages for `$8000-$FFFF`.
    prg: PrgMap,
    /// 8 KiB CHR bank.
    chr8: i32,
}

impl Mapper580 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper580 {
        let mut board = Mapper580 {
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
        if addr & 0x01 != 0 {
            self.prg.set32(cart, i32::from(addr >> 5));
            self.chr8 = i32::from(addr >> 3 & !0x03) | i32::from(addr >> 2 & 0x03);
        } else {
            let bank = i32::from(addr >> 4);
            self.prg.set16(cart, 0x8000, bank);
            self.prg.set16(cart, 0xC000, bank);
            self.chr8 = i32::from(addr >> 3 & !0x01) | i32::from(addr >> 2 & 0x01);
        }
        cart.mirroring = horizontal_when(addr & 0x02 != 0);
    }
}

impl Mapper for Mapper580 {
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

    fn peek_cpu_wram(&self, cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        if cart.mapper_number == 731 {
            ctx.open_bus
        } else {
            0
        }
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
