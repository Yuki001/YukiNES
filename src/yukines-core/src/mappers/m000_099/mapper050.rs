//! Mapper 50 — SMB2j FDS conversion (expanded).
//!
//! `$4020` scrambles the
//! 8 KiB PRG select, `$4120` arms the one-shot 4096-cycle IRQ, and the board
//! decodes `$4020-$5FFF` itself.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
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

/// Mapper 50.
pub struct Mapper050 {
    reg: u8,
    irq_enabled: bool,
    irq_count: i32,
    irq_asserted: bool,
}

impl Mapper050 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper050 {
        Mapper050 {
            reg: 0,
            irq_enabled: false,
            irq_count: 0,
            irq_asserted: false,
        }
    }
}

impl Mapper for Mapper050 {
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

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg_page(cart, 0xF, 8192, addr)
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    // M50Write is installed over $4020-$5FFF
    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        self.cpu_write(cart, addr, value, ctx);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = match addr {
            a if a < 0xA000 => 0x8,
            a if a < 0xC000 => 0x9,
            a if a < 0xE000 => i32::from(self.reg),
            _ => 0xB,
        };
        prg_page(cart, bank, 8192, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = match addr {
            a if a < 0xA000 => 0x8,
            a if a < 0xC000 => 0x9,
            a if a < 0xE000 => i32::from(self.reg),
            _ => 0xB,
        };
        prg_page(cart, bank, 8192, addr)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr & 0xD160 {
            0x4120 => {
                self.irq_enabled = (value & 1) != 0;
                if !self.irq_enabled {
                    self.irq_count = 0;
                }
                self.irq_asserted = false;
            }
            0x4020 => {
                self.reg =
                    ((value & 1) << 2) | ((value & 2) >> 1) | ((value & 4) >> 1) | (value & 8);
            }
            _ => {}
        }
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.irq_enabled {
            self.irq_count += 1;
            if self.irq_count >= 4096 {
                self.irq_asserted = true;
                self.irq_enabled = false;
            }
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr_page(cart, 0, 8192, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        write_chr(cart, usize::from(addr & 0x1FFF), value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.reg);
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
        self.irq_enabled = r.read_bool()?;
        self.irq_count = r.read_i32()?;
        self.irq_asserted = r.read_bool()?;
        Ok(())
    }
}
