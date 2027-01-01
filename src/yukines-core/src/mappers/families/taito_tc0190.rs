//! Taito TC0190 / TC0350 family — mappers 33 and 48.
//!
//! Mapper 48's
//! scanline IRQ is clocked from [`Mapper::ppu_clock`] at dot 320.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn prg8(cart: &CartData, bank: i32, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / 8192);
    let b = bank.rem_euclid(banks);
    cart.prg
        .get((b * 8192) as usize | usize::from(addr & 0x1FFF))
        .copied()
        .unwrap_or(0)
}

/// Which TC0190 board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tc0190Kind {
    /// Mapper 33 (TC0190, no IRQ).
    Tc0190,
    /// Mapper 48 (TC0350, scanline IRQ).
    Tc0350,
}

/// Mappers 33 and 48.
pub struct MapperTc0190 {
    kind: Tc0190Kind,
    regs: [u8; 8],
    mirr: u8,
    // mapper 48 IRQ
    irq_a: u8,
    irq_count: i16,
    irq_latch: i16,
    irq_asserted: bool,
    prescaler: i32,
}

impl MapperTc0190 {
    /// Creates the board.
    pub fn new(kind: Tc0190Kind, cart: &mut CartData) -> MapperTc0190 {
        let board = MapperTc0190 {
            kind,
            regs: [0; 8],
            mirr: 0,
            irq_a: 0,
            irq_count: 0,
            irq_latch: 0,
            irq_asserted: false,
            prescaler: 0,
        };
        board.update_mirror(cart);
        board
    }

    fn is48(&self) -> bool {
        self.kind == Tc0190Kind::Tc0350
    }

    /// `setmirror(mirr)`: 0 = horizontal, 1 = vertical.
    fn update_mirror(&self, cart: &mut CartData) {
        cart.mirroring = if (self.mirr & 1) != 0 {
            Mirroring::Vertical
        } else {
            Mirroring::Horizontal
        };
    }

    /// M33Write (shared by mappers 33 and 48 for `$8000-$BFFF`).
    fn write_bank_regs(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        match addr & 0xF003 {
            0x8000 => {
                self.regs[0] = value & 0x3F;
                if !self.is48() {
                    self.mirr = ((value >> 6) & 1) ^ 1;
                    self.update_mirror(cart);
                }
            }
            0x8001 => self.regs[1] = value & 0x3F,
            0x8002 => self.regs[2] = value,
            0x8003 => self.regs[3] = value,
            0xA000 => self.regs[4] = value,
            0xA001 => self.regs[5] = value,
            0xA002 => self.regs[6] = value,
            0xA003 => self.regs[7] = value,
            _ => {}
        }
    }

    fn chr_map(&self, cart: &CartData, addr: u16) -> usize {
        let addr = addr & 0x1FFF;
        let banks2 = i32::max(1, cart.chr.len() as i32 / 2048);
        let banks1 = i32::max(1, cart.chr.len() as i32 / 1024);
        if addr < 0x0800 {
            let b = i32::from(self.regs[2]).rem_euclid(banks2);
            return (b * 2048) as usize | usize::from(addr & 0x7FF);
        }
        if addr < 0x1000 {
            let b = i32::from(self.regs[3]).rem_euclid(banks2);
            return (b * 2048) as usize | usize::from(addr & 0x7FF);
        }
        let i = 4 + usize::from((addr - 0x1000) >> 10);
        let b = i32::from(self.regs[i]).rem_euclid(banks1);
        (b * 1024) as usize | usize::from(addr & 0x3FF)
    }
}

impl Mapper for MapperTc0190 {
    fn observes_ppu_bus(&self) -> bool {
        self.is48()
    }

    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(self.kind, cart);
    }

    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = if addr < 0xA000 {
            i32::from(self.regs[0])
        } else if addr < 0xC000 {
            i32::from(self.regs[1])
        } else if addr < 0xE000 {
            -2 // ~1 -> second-to-last 8 KiB
        } else {
            -1 // ~0 -> last 8 KiB
        };
        prg8(cart, bank, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = if addr < 0xA000 {
            i32::from(self.regs[0])
        } else if addr < 0xC000 {
            i32::from(self.regs[1])
        } else if addr < 0xE000 {
            -2
        } else {
            -1
        };
        prg8(cart, bank, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if !self.is48() || addr < 0xC000 {
            self.write_bank_regs(cart, addr, value);
            return;
        }
        // M48Write
        match addr & 0xF003 {
            0xC000 => self.irq_latch = i16::from(value),
            0xC001 => self.irq_count = self.irq_latch,
            0xC002 => self.irq_a = 1,
            0xC003 => {
                self.irq_a = 0;
                self.irq_asserted = false; // X6502_IRQEnd(FCEU_IQEXT)
            }
            0xE000 => {
                self.mirr = ((value >> 6) & 1) ^ 1;
                self.update_mirror(cart);
            }
            _ => {}
        }
    }

    /// Hardware `M48IRQ` is a `GameHBIRQHook` (once per rendered scanline);
    /// clock it from the PPU at dot 320 like the other scanline IRQs.
    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if !self.is48() || self.irq_a == 0 {
            return;
        }
        if ctx.dot != 320 {
            return;
        }
        if !(ctx.render_enabled && (ctx.scanline < 240 || ctx.is_pre_render_line)) {
            return;
        }
        self.irq_count = self.irq_count.wrapping_add(1);
        if self.irq_count == 0x100 {
            self.irq_asserted = true;
            self.irq_a = 0;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let index = self.chr_map(cart, addr);
        cart.chr.get(index).copied().unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if !cart.chr_is_ram {
            return;
        }
        let index = self.chr_map(cart, addr);
        if index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.regs);
        w.write_u8(self.mirr);
        if self.is48() {
            w.write_u8(self.irq_a);
            w.write_i16(self.irq_count);
            w.write_i16(self.irq_latch);
            w.write_bool(self.irq_asserted);
            w.write_i32(self.prescaler);
        }
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.regs)?;
        self.mirr = r.read_u8()?;
        if self.is48() {
            self.irq_a = r.read_u8()?;
            self.irq_count = r.read_i16()?;
            self.irq_latch = r.read_i16()?;
            self.irq_asserted = r.read_bool()?;
            self.prescaler = r.read_i32()?;
        }
        self.update_mirror(cart);
        Ok(())
    }
}
