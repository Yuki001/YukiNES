//! Mapper 40 — SMB2j FDS conversion.
//!
//! The outer register
//! only exists on NES 2.0 submapper 1; the IRQ fires once, 4096 CPU cycles after
//! the `$A000` enable.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn prg_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index = (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

fn chr_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.chr.len() as i32 / size as i32);
    let index = (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.chr.get(index).copied().unwrap_or(0)
}

fn write_chr(cart: &mut CartData, index: usize, value: u8) {
    if cart.chr_is_ram && index < cart.chr.len() {
        cart.chr[index] = value;
    }
}

/// Mapper 40.
pub struct Mapper040 {
    reg: u8,
    outer: u8,
    irq_enabled: bool,
    irq_count: i32,
    irq_asserted: bool,
    submapper: u8,
}

impl Mapper040 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper040 {
        Mapper040 {
            reg: 0,
            outer: 0,
            irq_enabled: false,
            irq_count: 0,
            irq_asserted: false,
            submapper: cart.submapper,
        }
    }
}

impl Mapper for Mapper040 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg_page(cart, 6, 8192, addr)
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if (self.outer & 0x08) != 0 {
            if (self.outer & 0x10) != 0 {
                return prg_page(cart, 2 | (i32::from(self.outer) >> 6), 32768, addr);
            }
            return prg_page(cart, 4 | (i32::from(self.outer) >> 5), 16384, addr);
        }
        let bank = match addr {
            a if a < 0xA000 => 4,
            a if a < 0xC000 => 5,
            a if a < 0xE000 => i32::from(self.reg & 7),
            _ => 7,
        };
        prg_page(cart, bank, 8192, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if (self.outer & 0x08) != 0 {
            if (self.outer & 0x10) != 0 {
                return prg_page(cart, 2 | (i32::from(self.outer) >> 6), 32768, addr);
            }
            return prg_page(cart, 4 | (i32::from(self.outer) >> 5), 16384, addr);
        }
        let bank = match addr {
            a if a < 0xA000 => 4,
            a if a < 0xC000 => 5,
            a if a < 0xE000 => i32::from(self.reg & 7),
            _ => 7,
        };
        prg_page(cart, bank, 8192, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr & 0xE000 {
            0x8000 => {
                self.irq_enabled = false;
                self.irq_count = 0;
                self.irq_asserted = false;
            }
            0xA000 => self.irq_enabled = true,
            0xC000 => {
                if self.submapper == 1 {
                    self.outer = addr as u8;
                    cart.mirroring = if (self.outer & 1) != 0 {
                        Mirroring::Horizontal
                    } else {
                        Mirroring::Vertical
                    };
                }
            }
            0xE000 => {
                self.reg = value & 7;
                cart.mirroring = if (self.outer & 1) != 0 {
                    Mirroring::Horizontal
                } else {
                    Mirroring::Vertical
                };
            }
            _ => {}
        }
    }

    // M40IRQHook: fire after 4096 CPU cycles
    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if !self.irq_enabled {
            return;
        }
        if self.irq_count < 4096 {
            self.irq_count += 1;
        } else {
            self.irq_enabled = false;
            self.irq_asserted = true;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr_page(cart, i32::from(self.outer >> 1), 8192, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        write_chr(cart, usize::from(addr & 0x1FFF), value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.reg);
        w.write_u8(self.outer);
        w.write_bool(self.irq_enabled);
        w.write_i32(self.irq_count);
        w.write_bool(self.irq_asserted);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.reg = r.read_u8()?;
        self.outer = r.read_u8()?;
        self.irq_enabled = r.read_bool()?;
        self.irq_count = r.read_i32()?;
        self.irq_asserted = r.read_bool()?;
        Ok(())
    }
}
