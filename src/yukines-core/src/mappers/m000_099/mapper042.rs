//! Mapper 42 — FDS conversions with a banked 8 KiB ROM window at $6000.
//!
//! Mario Baby uses a repeating 15-bit IRQ counter. LH09 instead wires the
//! data window to N118 register 5 and controls mirroring through $4025.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn prg_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index =
        (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

fn chr_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.chr.len() as i32 / size as i32);
    let index =
        (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.chr.get(index).copied().unwrap_or(0)
}

fn write_chr(cart: &mut CartData, index: usize, value: u8) {
    if cart.chr_is_ram && index < cart.chr.len() {
        cart.chr[index] = value;
    }
}

/// Mapper 42.
pub struct Mapper042 {
    lh09: bool,
    preg: u8,
    // LH09 has fixed CHR RAM. It saves its N118 selector in the CHR latch slot.
    creg: u8,
    mirr: i32,
    irq_enabled: bool,
    irq_count: i32,
    irq_asserted: bool,
}

impl Mapper042 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper042 {
        // Older headers omit the submapper. LH09 has a separate 32 KiB
        // program chip after 128 KiB of data, sometimes padded to 256 KiB.
        let lh09 = cart.submapper == 2
            || (cart.submapper == 0 && cart.chr_is_ram && cart.prg.len() > 128 * 1024);
        if lh09 {
            cart.mirroring = Mirroring::Vertical;
        }
        Mapper042 {
            lh09,
            preg: if lh09 { 7 >> 1 } else { 0 },
            creg: 0,
            mirr: i32::from(!lh09),
            irq_enabled: false,
            irq_count: 0,
            irq_asserted: false,
        }
    }

    fn update_mirror(&self, cart: &mut CartData) {
        cart.mirroring = if self.mirr != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
    }
}

impl Mapper for Mapper042 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn irq_line(&self) -> bool {
        !self.lh09 && self.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        !self.lh09
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if self.lh09 && addr == 0x4025 {
            self.mirr = i32::from((value >> 3) & 1);
            self.update_mirror(cart);
        }
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg_page(cart, i32::from(self.preg & 0x0F), 8192, addr)
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg_page(cart, -1, 32768, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg_page(cart, -1, 32768, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if self.lh09 {
            // Only D1-D4 of register 5 reach the 128 KiB data chip.
            match addr & 0xE001 {
                0x8000 => self.creg = value & 7,
                0x8001 if self.creg == 5 => self.preg = (value >> 1) & 0x0F,
                _ => {}
            }
            return;
        }
        match addr & 0xE003 {
            0x8000 => self.creg = value,
            0xE000 => self.preg = value & 0x0F,
            0xE001 => {
                self.mirr = i32::from(((value >> 3) & 1) ^ 1);
                self.update_mirror(cart);
            }
            0xE002 => {
                self.irq_enabled = (value & 2) != 0;
                if !self.irq_enabled {
                    self.irq_count = 0;
                }
                self.irq_asserted = false;
            }
            _ => {}
        }
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.irq_enabled {
            self.irq_count += 1;
            if self.irq_count >= 32768 {
                self.irq_count -= 32768;
            }
            self.irq_asserted = self.irq_count >= 24576;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let bank = if self.lh09 { 0 } else { self.creg };
        chr_page(cart, i32::from(bank), 8192, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        write_chr(cart, usize::from(addr & 0x1FFF), value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.preg);
        w.write_u8(self.creg);
        w.write_i32(self.mirr);
        w.write_bool(self.irq_enabled);
        w.write_i32(self.irq_count);
        w.write_bool(self.irq_asserted);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.preg = r.read_u8()?;
        self.creg = r.read_u8()?;
        self.mirr = r.read_i32()?;
        self.irq_enabled = r.read_bool()?;
        self.irq_count = r.read_i32()?;
        self.irq_asserted = r.read_bool()?;
        if self.lh09 {
            self.update_mirror(cart);
        }
        Ok(())
    }
}
