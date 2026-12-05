//! Mapper 301 — K-3003 multicart (`asic_latch.c`).
//!
//! Split out of `mappers/nes2_latch_w1ba.rs`; the `$5000-$5FFF` bank register,
//! the reset-button `half` selector, the `RAM[0x100] = 0` reset poke and the
//! save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, horizontal_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// CPU RAM byte the mapper 301 reset circuit clears (`RAM[0x100] = 0`).
const RESET_RAM_POKES: [u16; 1] = [0x0100];

/// Mapper 301.
pub struct Mapper301 {
    /// `latch.addr` / `Latch_address`.
    addr: u16,
    /// `latch.data` / `Latch_data`.
    data: u8,
    /// `half` reset selector.
    half: bool,
    /// `reg` (`regs[0]`), written at `$5000-$5FFF`.
    reg: u8,
    prg: PrgMap,
}

impl Mapper301 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper301 {
        let mut board = Mapper301 {
            addr: 0,
            data: 0,
            half: false,
            reg: 0,
            prg: PrgMap::EMPTY,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let half = i32::from(self.half);
        let reg = i32::from(self.reg);
        let base = (half << 5 & 0x20) | (reg << 3 & 0x18);
        self.prg
            .set16(cart, 0x8000, base | i32::from(self.data & 0x07));
        self.prg.set16(cart, 0xC000, base | 0x07);
        cart.mirroring = horizontal_when(reg & 0x04 != 0);
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }
}

impl Mapper for Mapper301 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn reset_cpu_ram_pokes(&self) -> &'static [u16] {
        &RESET_RAM_POKES
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.addr = 0;
        self.data = 0;
        self.half = false;
        self.reg = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.half = !self.half;
        self.reg = 0;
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

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (0x5000..=0x5FFF).contains(&addr) {
            self.reg = value;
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
        w.write_u16(self.addr);
        w.write_u8(self.data);
        w.write_bool(self.half);
        w.write_u8(self.reg);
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
        self.half = r.read_bool()?;
        self.reg = r.read_u8()?;
        self.prg.load(r)?;
        self.sync(cart);
        Ok(())
    }
}
