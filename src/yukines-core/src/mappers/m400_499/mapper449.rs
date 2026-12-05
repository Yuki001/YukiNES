//! Mapper 449 — 22-in-1 King Series multicart (`asic_latch.c`).
//!
//! Split out of `mappers/nes2_latch_w1ba.rs`; the three DIP interfaces
//! (submapper 0 address substitution, 1 `$5000` read, 2 `$6000` selector), the
//! submapper 0 CHR-ROM write protection, the reset DIP step and the save-state
//! round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, horizontal_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 449.
pub struct Mapper449 {
    submapper: u8,
    /// `latch.addr` / `Latch_address`.
    addr: u16,
    /// `latch.data` / `Latch_data`.
    data: u8,
    /// DIP switch value (`pad`).
    pad: u8,
    /// Submapper 2's `$6000-$7FFF` DIP gate.
    pad_select: u8,
    prg: PrgMap,
    /// 8 KiB CHR bank (`setchr8`).
    chr8: i32,
    /// False while the board maps CHR-ROM.
    chr_writable: bool,
}

impl Mapper449 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper449 {
        let mut board = Mapper449 {
            submapper: cart.submapper,
            addr: 0,
            data: 0,
            pad: cart.dip_switch,
            pad_select: 0,
            prg: PrgMap::EMPTY,
            chr8: 0,
            chr_writable: true,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let addr = self.addr;
        let prg = i32::from((addr >> 2) & 0x1F)
            | i32::from((addr >> 3) & 0x20)
            | i32::from((addr >> 4) & 0x40);
        if addr & 0x0080 != 0 {
            if addr & 0x0001 != 0 {
                self.prg.set32(cart, prg >> 1);
            } else {
                self.prg.set16(cart, 0x8000, prg);
                self.prg.set16(cart, 0xC000, prg);
            }
        } else {
            self.prg.set16(cart, 0x8000, prg);
            self.prg.set16(cart, 0xC000, prg | 0x07);
        }
        self.chr8 = i32::from(self.data);
        self.chr_writable = !(self.submapper == 0 && addr & 0x80 != 0);
        cart.mirroring = horizontal_when(addr & 0x0002 != 0);
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }

    fn intercept(&self, cart: &CartData, addr: u16) -> Option<u8> {
        // The reference keys these on the *latched write address*, not on the
        // address being read.
        if self.submapper == 0 {
            return (self.addr & 0x0200 != 0)
                .then(|| {
                    self.prg
                        .read(cart, (addr & !0x0F) | u16::from(self.pad & 0x0F))
                })
                .flatten();
        }
        if self.submapper == 2 {
            return (self.pad_select & 1 != 0)
                .then(|| {
                    self.prg
                        .read(cart, (addr & !0x0003) | u16::from(self.pad & 0x03))
                })
                .flatten();
        }
        None
    }
}

impl Mapper for Mapper449 {
    fn has_exp_reads(&self) -> bool {
        self.submapper == 1
    }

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
        self.data = 0;
        self.pad = cart.dip_switch;
        self.pad_select = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.pad = self.pad.wrapping_add(1);
        self.pad_select = 0;
        self.addr = 0;
        self.data = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if let Some(byte) = self.intercept(cart, addr) {
            return byte;
        }
        self.mapped_read(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if let Some(byte) = self.intercept(cart, addr) {
            return byte;
        }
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

    fn cpu_write_wram(&mut self, cart: &mut CartData, _addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if self.submapper == 2 {
            self.pad_select = value;
            self.sync(cart);
        }
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if self.submapper == 1 && (0x5000..=0x5FFF).contains(&addr) {
            self.pad
        } else {
            ctx.open_bus
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr8_read(cart, self.chr8, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        chr8_write(cart, self.chr8, self.chr_writable, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u16(self.addr);
        w.write_u8(self.data);
        w.write_u8(self.pad);
        w.write_u8(self.pad_select);
        w.write_i32(self.chr8);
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
        self.pad = r.read_u8()?;
        self.pad_select = r.read_u8()?;
        self.chr8 = r.read_i32()?;
        self.chr_writable = r.read_bool()?;
        self.prg.load(r)?;
        self.sync(cart);
        Ok(())
    }
}
