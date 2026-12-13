//! Mapper 91 — HK-SF3 (protected Chinese fighting-game chip).
//!
//! `$6000-$6FFF` writes
//! program the 2 KiB CHR registers, `$7000-$7FFF` the PRG pages and the IRQ
//! enable, and `$8000-$9FFF` selects the outer bank from the address itself.
//!
//! The IRQ hook runs once per rendered scanline at dot 320 and fires after 8
//! lines. Mirroring is only reprogrammed on submapper 1.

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

fn write_chr(cart: &mut CartData, index: usize, value: u8) {
    if cart.chr_is_ram && index < cart.chr.len() {
        cart.chr[index] = value;
    }
}

/// Mapper 91.
pub struct Mapper091 {
    cregs: [u8; 4],
    pregs: [u8; 2],
    outerbank: u8,
    mirr: u8,
    irq_enabled: bool,
    irq_count: u8,
    irq_asserted: bool,
    submapper: u8,
}

impl Mapper091 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper091 {
        Mapper091 {
            cregs: [0; 4],
            pregs: [0; 2],
            outerbank: 0,
            mirr: 0,
            irq_enabled: false,
            irq_count: 0,
            irq_asserted: false,
            submapper: cart.submapper,
        }
    }

    fn update_mirror(&self, cart: &mut CartData) {
        // setmirror(mirr ^ 1) — submapper 1 only
        if self.submapper == 1 {
            cart.mirroring = if (self.mirr & 1) != 0 {
                Mirroring::Horizontal
            } else {
                Mirroring::Vertical
            };
        }
    }

    // M91Write0 ($6000-$6FFF)
    fn write_cregs(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        match addr & 7 {
            0..=3 => self.cregs[usize::from(addr & 3)] = value,
            4 | 5 => {
                self.mirr = value & 1;
                self.update_mirror(cart);
            }
            _ => {}
        }
    }

    // M91Write1 ($7000-$7FFF)
    fn write_prgs(&mut self, addr: u16, value: u8) {
        match addr & 3 {
            0 | 1 => self.pregs[usize::from(addr & 1)] = value,
            2 => {
                self.irq_enabled = false;
                self.irq_count = 0;
                self.irq_asserted = false;
            }
            _ => {
                self.irq_enabled = true;
                self.irq_asserted = false;
            }
        }
    }
}

impl Mapper for Mapper091 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    // the board has no WRAM; $6000-$7FFF reads are open bus
    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0xFF
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x7000 {
            self.write_cregs(cart, addr, value);
        } else {
            self.write_prgs(addr, value);
        }
    }

    // M91Write2 ($8000-$9FFF): outer bank comes from the ADDRESS
    fn cpu_write(&mut self, _cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        if addr < 0xA000 {
            self.outerbank = (addr & 7) as u8;
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let ob = i32::from(self.outerbank & 6) << 3;
        let bank = match addr {
            a if a < 0xA000 => i32::from(self.pregs[0]) | ob,
            a if a < 0xC000 => i32::from(self.pregs[1]) | ob,
            a if a < 0xE000 => 0xE | ob,
            _ => 0xF | ob,
        };
        prg_page(cart, bank, 8192, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let ob = i32::from(self.outerbank & 6) << 3;
        let bank = match addr {
            a if a < 0xA000 => i32::from(self.pregs[0]) | ob,
            a if a < 0xC000 => i32::from(self.pregs[1]) | ob,
            a if a < 0xE000 => 0xE | ob,
            _ => 0xF | ob,
        };
        prg_page(cart, bank, 8192, addr)
    }

    // M91IRQHook: one clock per rendered scanline, fire at 8
    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if ctx.dot != 320 {
            return;
        }
        if self.irq_count < 8 && self.irq_enabled {
            self.irq_count += 1;
            if self.irq_count >= 8 {
                self.irq_asserted = true;
            }
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks2 = i32::max(1, cart.chr.len() as i32 / 2048);
        let bank = i32::from(self.cregs[usize::from((addr >> 11) & 3)])
            | (i32::from(self.outerbank & 1) << 8);
        let v = bank.rem_euclid(banks2) * 2 + i32::from((addr >> 10) & 1);
        let index = (v * 1024) as usize | usize::from(addr & 0x3FF);
        cart.chr.get(index).copied().unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        write_chr(cart, usize::from(addr & 0x1FFF), value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.cregs);
        w.write_bytes(&self.pregs);
        w.write_u8(self.outerbank);
        w.write_u8(self.mirr);
        w.write_bool(self.irq_enabled);
        w.write_u8(self.irq_count);
        w.write_bool(self.irq_asserted);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.cregs)?;
        r.read_into(&mut self.pregs)?;
        self.outerbank = r.read_u8()?;
        self.mirr = r.read_u8()?;
        self.irq_enabled = r.read_bool()?;
        self.irq_count = r.read_u8()?;
        self.irq_asserted = r.read_bool()?;
        self.update_mirror(cart);
        Ok(())
    }
}
