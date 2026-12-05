//! Mapper 285 — A65AS multicart (`asic_latch.c`).
//!
//! Split out of `mappers/nes2_latch_w1ba.rs`; the `$5000-$5FFF` DIP interface,
//! the reset-time DIP step, the `$6000-$7FFF` zero-page read and the
//! save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{
    chr8_read, chr8_write, horizontal_when, single_high_when, PrgMap,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 285.
pub struct Mapper285 {
    submapper: u8,
    /// `latch.addr` / `Latch_address`.
    addr: u16,
    /// `latch.data` / `Latch_data`.
    data: u8,
    /// DIP switch value (`pad`).
    pad: u8,
    prg: PrgMap,
}

impl Mapper285 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper285 {
        let mut board = Mapper285 {
            submapper: cart.submapper,
            addr: 0,
            data: 0,
            pad: cart.dip_switch,
            prg: PrgMap::EMPTY,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let data = self.data;
        if self.submapper == 1 {
            if data & 0x40 != 0 {
                let bank = i32::from(data >> 1 & 0x03) | i32::from(data >> 2 & !0x03);
                self.prg.set32(cart, bank);
            } else {
                self.prg.set16(
                    cart,
                    0x8000,
                    i32::from(data >> 1 & !0x07) | i32::from(data & 0x07),
                );
                self.prg.set16(cart, 0xC000, i32::from(data >> 1) | 0x07);
            }
        } else if data & 0x40 != 0 {
            self.prg.set32(cart, i32::from(data >> 1));
        } else {
            self.prg.set16(cart, 0x8000, i32::from(data));
            self.prg.set16(cart, 0xC000, i32::from(data) | 0x07);
        }
        cart.mirroring = if data & 0x80 != 0 {
            single_high_when(data & 0x20 != 0)
        } else if self.submapper == 1 {
            horizontal_when(data & 0x08 != 0)
        } else {
            horizontal_when(data & 0x20 != 0)
        };
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }

    /// `readPad`: decodes the DIP value from the address lines.
    fn read_pad(&self, addr: u16) -> u8 {
        let pad = self.pad;
        if addr & 0x80 != 0 {
            return if pad >= 20 { 4 | (pad % 20) } else { 0 };
        }
        if addr & 0x40 != 0 {
            return if pad >= 16 { 4 | (pad % 16) } else { 0 };
        }
        if addr & 0x20 != 0 {
            return if pad >= 12 { 4 | (pad % 12) } else { 0 };
        }
        if addr & 0x10 != 0 {
            return if pad >= 8 { 4 | (pad % 8) } else { 0 };
        }
        if pad >= 8 {
            0
        } else {
            pad & 0x07
        }
    }
}

impl Mapper for Mapper285 {
    fn has_exp_reads(&self) -> bool {
        true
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
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.pad = (self.pad + 1) % 24;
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

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if (0x5000..=0x5FFF).contains(&addr) {
            self.read_pad(addr)
        } else {
            ctx.open_bus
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
        w.write_u8(self.pad);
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
        self.prg.load(r)?;
        self.sync(cart);
        Ok(())
    }
}
