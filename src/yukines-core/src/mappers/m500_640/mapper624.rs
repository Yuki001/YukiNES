//! Mapper 624 — KL-08/KL-09B discrete latch multicart.
//!
//! Bit 0
//! selects mirrored 16 KiB PRG (`A>>1`) instead of 32 KiB (`A>>2`), bit 4
//! drives the mirroring, and while A5 of the latch is set the DIP switches
//! replace the low nibble of the read address.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, vertical_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 624 (KL-08/KL-09B).
pub struct Mapper624 {
    /// `Latch_address`.
    addr: u16,
    /// DIP switch value (`pad`).
    pad: u8,
    /// 8 KiB PRG pages for `$8000-$FFFF`.
    prg: PrgMap,
    /// 8 KiB CHR bank.
    chr8: i32,
}

impl Mapper624 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper624 {
        let mut board = Mapper624 {
            addr: 0,
            pad: cart.dip_switch,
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
            let bank = i32::from(addr >> 1);
            self.prg.set16(cart, 0x8000, bank);
            self.prg.set16(cart, 0xC000, bank);
        } else {
            self.prg.set32(cart, i32::from(addr >> 2));
        }
        self.chr8 = i32::from(addr >> 1);
        cart.mirroring = vertical_when(addr & 0x10 != 0);
    }

    /// DIP-substituted PRG read while A5 of the latch is set.
    fn intercept(&self, cart: &CartData, addr: u16) -> Option<u8> {
        (self.addr & 0x0020 != 0)
            .then(|| self.prg.read(cart, (addr & !0x0F) | u16::from(self.pad & 0x0F)))
            .flatten()
    }
}

impl Mapper for Mapper624 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.pad = value;
        self.sync(cart);
        true
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.addr = 0;
        self.pad = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.pad = self.pad.wrapping_add(1);
        self.addr = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if let Some(byte) = self.intercept(cart, addr) {
            return byte;
        }
        self.prg.read(cart, addr).unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if let Some(byte) = self.intercept(cart, addr) {
            return byte;
        }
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
        w.write_u8(self.pad);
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
        self.pad = r.read_u8()?;
        self.prg.load(r)?;
        self.chr8 = r.read_i32()?;
        self.sync(cart);
        Ok(())
    }
}
