//! Mapper 502 — Yhc-002 multicart (`latch.c`, 4 KiB low window).
//!
//! Split out of `mappers/nes2_latch_w1ba.rs`; the `regs[1]` size/mode mask, the
//! read-only 4 KiB `$7000-$7FFF` window, the open bus below `$7000` and the
//! save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{
    chr8_read, chr8_write, single_high_when, vertical_when, PrgMap,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 502.
pub struct Mapper502 {
    /// `latch.data` / `Latch_data`.
    data: u8,
    /// `regs[0]` (bank base) and `regs[1]` (size/mode/mirroring).
    regs: [u8; 2],
    prg: PrgMap,
}

impl Mapper502 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper502 {
        let mut board = Mapper502 {
            data: 0,
            regs: [0; 2],
            prg: PrgMap::EMPTY,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let mask = (8i32 << (i32::from(self.regs[1]) >> 4 & 0x03)) - 1;
        self.prg.set4(cart, 0);
        if self.regs[1] & 0x06 != 0 {
            self.prg.set32(
                cart,
                (i32::from(self.regs[0]) << 2) + (i32::from(self.data) & (mask >> 1)),
            );
        } else {
            self.prg.set16(
                cart,
                0x8000,
                (i32::from(self.regs[0]) << 3) + (i32::from(self.data) & mask),
            );
            self.prg
                .set16(cart, 0xC000, (i32::from(self.regs[0]) << 3) + mask);
        }
        cart.mirroring = if self.regs[1] & 0x02 != 0 {
            single_high_when(self.data & 0x10 != 0)
        } else {
            vertical_when(self.regs[1] & 0x01 != 0)
        };
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }
}

impl Mapper for Mapper502 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.data = 0;
        self.regs = [0; 2];
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.regs = [0; 2];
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
        self.data = value;
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        // `$7000-$7FFF` is a 4 KiB read-only PRG window.
        if addr >= 0x7000 {
            self.mapped_read(cart, addr)
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x7000 && self.regs[1] & 0x80 == 0 {
            self.regs[usize::from(addr & 1)] = value;
            self.sync(cart);
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr8_read(cart, 0, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        chr8_write(cart, 0, true, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.data);
        w.write_bytes(&self.regs);
        self.prg.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.data = r.read_u8()?;
        r.read_into(&mut self.regs)?;
        self.prg.load(r)?;
        self.sync(cart);
        Ok(())
    }
}
