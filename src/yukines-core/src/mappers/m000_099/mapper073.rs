//! Mapper 73 — Konami VRC3 (Salamander), 16-bit CPU-cycle IRQ counter.
//!

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 73.
pub struct MapperVrc3 {
    preg: u8,
    irq_x: u8, // autoenable (bit 0)
    irq_m: u8, // mode: 0 = 16-bit, 1 = 8-bit (bit 2)
    irq_a: u8, // enable (bit 1)
    irq_reload: u16,
    irq_count: u16,
    irq_asserted: bool,
}

impl MapperVrc3 {
    pub(crate) fn switchable_bank(&self) -> u8 {
        self.preg
    }

    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> MapperVrc3 {
        MapperVrc3 {
            preg: 0,
            irq_x: 0,
            irq_m: 0,
            irq_a: 0,
            irq_reload: 0,
            irq_count: 0,
            irq_asserted: false,
        }
    }
}

impl Mapper for MapperVrc3 {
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
        if cart.prg.is_empty() {
            return 0;
        }
        if addr < 0xC000 {
            let banks = i32::max(1, cart.prg.len() as i32 / 16384);
            let b = i32::from(self.preg) % banks;
            return cart.prg[(b * 16384) as usize | usize::from(addr & 0x3FFF)];
        }
        cart.prg[(cart.prg.len() - 16384) | usize::from(addr & 0x3FFF)]
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if cart.prg.is_empty() {
            return 0;
        }
        if addr < 0xC000 {
            let banks = i32::max(1, cart.prg.len() as i32 / 16384);
            let b = i32::from(self.preg) % banks;
            return cart.prg[(b * 16384) as usize | usize::from(addr & 0x3FFF)];
        }
        cart.prg[(cart.prg.len() - 16384) | usize::from(addr & 0x3FFF)]
    }

    fn cpu_write(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr & 0xF000 {
            0x8000 => self.irq_reload = (self.irq_reload & 0xFFF0) | u16::from(value & 0xF),
            0x9000 => self.irq_reload = (self.irq_reload & 0xFF0F) | (u16::from(value & 0xF) << 4),
            0xA000 => self.irq_reload = (self.irq_reload & 0xF0FF) | (u16::from(value & 0xF) << 8),
            0xB000 => self.irq_reload = (self.irq_reload & 0x0FFF) | (u16::from(value & 0xF) << 12),
            0xC000 => {
                self.irq_m = value & 4;
                self.irq_x = value & 1;
                self.irq_a = value & 2;
                if self.irq_a != 0 {
                    if self.irq_m != 0 {
                        self.irq_count = (self.irq_count & 0xFF00) | (self.irq_reload & 0xFF);
                    } else {
                        self.irq_count = self.irq_reload;
                    }
                }
                self.irq_asserted = false;
            }
            0xD000 => {
                self.irq_asserted = false;
                self.irq_a = self.irq_x;
            }
            _ => self.preg = value,
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        // setchr8(0)
        if cart.chr.is_empty() {
            return 0;
        }
        cart.chr[usize::from(addr & 0x1FFF) % cart.chr.len()]
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if cart.chr_is_ram {
            let index = usize::from(addr & 0x1FFF);
            if index < cart.chr.len() {
                cart.chr[index] = value;
            }
        }
    }

    /// `M73IRQHook`: one increment per CPU cycle (8-bit mode counts the low byte only).
    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.irq_a == 0 {
            return;
        }
        if self.irq_m != 0 {
            let temp = self.irq_count & 0xFF;
            self.irq_count &= 0xFF00;
            if temp == 0xFF {
                self.irq_count = self.irq_reload | (self.irq_reload & 0xFF);
                self.irq_asserted = true;
            } else {
                self.irq_count |= temp + 1;
            }
        } else if self.irq_count == 0xFFFF {
            self.irq_count = self.irq_reload;
            self.irq_asserted = true;
        } else {
            self.irq_count += 1;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.preg);
        w.write_u8(self.irq_a);
        w.write_u8(self.irq_x);
        w.write_u8(self.irq_m);
        w.write_u16(self.irq_reload);
        w.write_u16(self.irq_count);
        w.write_bool(self.irq_asserted);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.preg = r.read_u8()?;
        self.irq_a = r.read_u8()?;
        self.irq_x = r.read_u8()?;
        self.irq_m = r.read_u8()?;
        self.irq_reload = r.read_u16()?;
        self.irq_count = r.read_u16()?;
        self.irq_asserted = r.read_bool()?;
        Ok(())
    }
}
