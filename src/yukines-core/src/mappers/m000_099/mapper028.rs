//! iNES mapper 28: Action 53 / INL-ROM multicart.
//!
//! Split out of
//! `mappers/misc1.rs` with unchanged behaviour and save-state layout.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 28.
pub struct Mapper028 {
    reg: u8,
    chr: u8,
    prg: u8,
    mode: u8,
    outer: u8,
    prg_lo: i32,
    prg_hi: i32,
}

impl Mapper028 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper028 {
        let mut board = Mapper028 {
            reg: 0,
            chr: 0,
            prg: 15, // power-on/reset default
            mode: 0,
            outer: 63,
            prg_lo: 0,
            prg_hi: 0,
        };
        board.sync(cart);
        board
    }

    // hardware M28Reset
    fn console_reset(&mut self, cart: &mut CartData) {
        self.outer = 63;
        self.prg = 15;
        self.sync(cart);
    }

    // Mirror bit is latchable from data bit4 only while mode bit1 is clear.
    fn mirror(&mut self, cart: &mut CartData, value: u8) {
        if (self.mode & 2) == 0 {
            self.mode = (self.mode & 0xFE) | ((value >> 4) & 1);
        }
        self.sync_mirror(cart);
    }

    fn sync_mirror(&self, cart: &mut CartData) {
        cart.mirroring = match self.mode & 3 {
            0 => Mirroring::SingleLow,
            1 => Mirroring::SingleHigh,
            2 => Mirroring::Vertical,
            _ => Mirroring::Horizontal,
        };
    }

    fn sync(&mut self, _cart: &mut CartData) {
        let outb = i32::from(self.outer) << 1;
        let prg = i32::from(self.prg);
        let (lo, hi) = match self.mode & 0x3C {
            // 32K modes
            0x00 | 0x04 => (outb, outb | 1),
            0x10 | 0x14 => {
                let b = (outb & !2) | ((prg << 1) & 2);
                (b, b | 1)
            }
            0x20 | 0x24 => {
                let b = (outb & !6) | ((prg << 1) & 6);
                (b, b | 1)
            }
            0x30 | 0x34 => {
                let b = (outb & !14) | ((prg << 1) & 14);
                (b, b | 1)
            }
            // bottom fixed modes
            0x08 => (outb, outb | (prg & 1)),
            0x18 => (outb, (outb & !2) | (prg & 3)),
            0x28 => (outb, (outb & !6) | (prg & 7)),
            0x38 => (outb, (outb & !14) | (prg & 15)),
            // top fixed modes
            0x0C => (outb | (prg & 1), outb | 1),
            0x1C => ((outb & !2) | (prg & 3), outb | 1),
            0x2C => ((outb & !6) | (prg & 7), outb | 1),
            _ => ((outb & !14) | (prg & 15), outb | 1),
        };
        self.prg_lo = lo;
        self.prg_hi = hi;
    }
}

impl Mapper for Mapper028 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.console_reset(cart);
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x5000 {
            self.reg = value & 0x81;
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = if addr < 0xC000 {
            self.prg_lo
        } else {
            self.prg_hi
        };
        cart.prg
            .get((bank.rem_euclid(banks) * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = if addr < 0xC000 {
            self.prg_lo
        } else {
            self.prg_hi
        };
        cart.prg
            .get((bank.rem_euclid(banks) * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, _addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match self.reg {
            0x00 => {
                self.chr = value & 3;
                self.mirror(cart, value);
                self.sync(cart);
            }
            0x01 => {
                self.prg = value & 15;
                self.mirror(cart, value);
                self.sync(cart);
            }
            0x80 => {
                self.mode = value & 63;
                self.sync_mirror(cart);
                self.sync(cart);
            }
            0x81 => {
                self.outer = value & 63;
                self.sync(cart);
            }
            _ => {}
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 8192);
        let bank = i32::from(self.chr).rem_euclid(banks);
        cart.chr
            .get((bank * 8192) as usize | usize::from(addr))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if cart.chr_is_ram {
            let addr = addr & 0x1FFF;
            let banks = i32::max(1, cart.chr.len() as i32 / 8192);
            let index = (i32::from(self.chr).rem_euclid(banks) * 8192) as usize | usize::from(addr);
            if index < cart.chr.len() {
                cart.chr[index] = value;
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.reg);
        w.write_u8(self.chr);
        w.write_u8(self.prg);
        w.write_u8(self.mode);
        w.write_u8(self.outer);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.reg = r.read_u8()?;
        self.chr = r.read_u8()?;
        self.prg = r.read_u8()?;
        self.mode = r.read_u8()?;
        self.outer = r.read_u8()?;
        self.sync_mirror(cart);
        self.sync(cart);
        Ok(())
    }
}
