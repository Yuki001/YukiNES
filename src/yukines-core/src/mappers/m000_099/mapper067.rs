//! Mapper 67 — Sunsoft-3 / Fantasy Zone (16 KiB PRG layout, toggle IRQ latch).
//!

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 67.
pub struct Mapper067 {
    preg: u8,
    creg: [u8; 4],
    mirr: u8,
    sun_toggle: u8,
    irq_a: u8,
    irq_count: i16,
    irq_latch: i16,
    irq_asserted: bool,
}

impl Mapper067 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper067 {
        let board = Mapper067 {
            preg: 0,
            creg: [0; 4],
            mirr: 0,
            sun_toggle: 0,
            irq_a: 0,
            irq_count: 0,
            irq_latch: 0,
            irq_asserted: false,
        };
        board.update_mirror(cart);
        board
    }

    fn update_mirror(&self, cart: &mut CartData) {
        cart.mirroring = match self.mirr {
            0 => Mirroring::Vertical,
            1 => Mirroring::Horizontal,
            2 => Mirroring::SingleLow,
            _ => Mirroring::SingleHigh,
        };
    }
}

impl Mapper for Mapper067 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 16384);
        let b = if addr < 0xC000 {
            i32::from(self.preg) % banks
        } else {
            banks - 1 // ~0 -> last 16 KiB bank
        };
        cart.prg
            .get((b * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 16384);
        let b = if addr < 0xC000 {
            i32::from(self.preg) % banks
        } else {
            banks - 1
        };
        cart.prg
            .get((b * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr & 0xF800 {
            0x8800 => self.creg[0] = value,
            0x9800 => self.creg[1] = value,
            0xA800 => self.creg[2] = value,
            0xB800 => self.creg[3] = value,
            0xC000 | 0xC800 => {
                let shift = (self.sun_toggle ^ 1) << 3;
                let mask = 0xFFi32 << (self.sun_toggle << 3);
                self.irq_count =
                    (i32::from(self.irq_count) & mask | (i32::from(value) << shift)) as i16;
                self.sun_toggle ^= 1;
            }
            0xD800 => {
                self.sun_toggle = 0;
                self.irq_a = value & 0x10;
                self.irq_asserted = false;
            }
            0xE800 => {
                self.mirr = value & 3;
                self.update_mirror(cart);
            }
            0xF800 => self.preg = value,
            _ => {}
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 2048);
        let b = i32::from(self.creg[usize::from(addr >> 11)]).rem_euclid(banks);
        cart.chr
            .get((b * 2048) as usize | usize::from(addr & 0x7FF))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if cart.chr_is_ram {
            let index = usize::from(addr & 0x1FFF);
            if index < cart.chr.len() {
                cart.chr[index] = value;
            }
        }
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.irq_a == 0 {
            return;
        }
        self.irq_count = self.irq_count.wrapping_sub(1);
        if self.irq_count <= 0 {
            self.irq_asserted = true;
            self.irq_a = 0;
            self.irq_count = -1; // unchecked((short)0xFFFF)
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.preg);
        w.write_u8(self.sun_toggle);
        w.write_bytes(&self.creg);
        w.write_u8(self.mirr);
        w.write_u8(self.irq_a);
        w.write_i16(self.irq_count);
        w.write_i16(self.irq_latch);
        w.write_bool(self.irq_asserted);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.preg = r.read_u8()?;
        self.sun_toggle = r.read_u8()?;
        r.read_into(&mut self.creg)?;
        self.mirr = r.read_u8()?;
        self.irq_a = r.read_u8()?;
        self.irq_count = r.read_i16()?;
        self.irq_latch = r.read_i16()?;
        self.irq_asserted = r.read_bool()?;
        self.update_mirror(cart);
        Ok(())
    }
}
