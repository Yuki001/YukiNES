//! Mapper 400 — 8BIT-XMAS multicart (`asic_latch.c`).
//!
//! Split out of `mappers/nes2_latch_w1ba.rs`; the `$C000-$FFFF`-only latch
//! window, the `$6000/$6800/$7000/$7800` register page, the power-on `regs[3]`
//! value and the save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, horizontal_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 400.
pub struct Mapper400 {
    /// `latch.addr` / `Latch_address`.
    addr: u16,
    /// `latch.data` / `Latch_data`.
    data: u8,
    /// `regs[4]`; only `regs[2]` (high bank base) and `regs[3]` (mirroring bit
    /// 5) affect the mapping, but the `$6000-$7FFF` handler latches all four.
    regs: [u8; 4],
    prg: PrgMap,
    /// 8 KiB CHR bank (`setchr8`).
    chr8: i32,
}

impl Mapper400 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper400 {
        let mut board = Mapper400 {
            addr: 0,
            data: 0,
            regs: [0; 4],
            prg: PrgMap::EMPTY,
            chr8: 0,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.prg.set16(
            cart,
            0x8000,
            i32::from(self.regs[2] & !0x07) | i32::from(self.data & 0x07),
        );
        self.prg
            .set16(cart, 0xC000, i32::from(self.regs[3] & !0x07) | 0x07);
        self.chr8 = i32::from(self.data >> 5);
        cart.mirroring = horizontal_when(self.regs[3] & 0x20 != 0);
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }
}

impl Mapper for Mapper400 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.addr = 0;
        self.data = 0;
        self.regs = [0; 4];
        self.regs[3] = 0x80;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.regs = [0; 4];
        self.regs[3] = 0x80;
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
        if !(0xC000..=0xFFFF).contains(&addr) {
            return;
        }
        self.addr = addr;
        self.data = value;
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.mapped_read(cart, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr & 0x07FF == 0 {
            self.regs[usize::from((addr >> 11) & 3)] = value;
            self.sync(cart);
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
        w.write_u8(self.data);
        w.write_bytes(&self.regs);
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
        self.data = r.read_u8()?;
        r.read_into(&mut self.regs)?;
        self.chr8 = r.read_i32()?;
        self.prg.load(r)?;
        self.sync(cart);
        Ok(())
    }
}
