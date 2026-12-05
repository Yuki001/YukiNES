//! Mapper 563 — J-2020 VRC2 derivative with a scanline IRQ.

use crate::error::EmuResult;
use crate::mappers::common::nes2_vrc24::Nes2Vrc24Core;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper563 {
    core: Nes2Vrc24Core,
    submapper: u8,
    reg: u8,
    irq_enabled: u8,
    irq_counter: u8,
    irq_asserted: bool,
}

impl Mapper563 {
    pub fn new(cart: &mut CartData) -> Mapper563 {
        let mut mapper = Mapper563 {
            core: Nes2Vrc24Core::new(false, true, 0x01, 0x02),
            submapper: cart.submapper,
            reg: 0,
            irq_enabled: 0,
            irq_counter: 0,
            irq_asserted: false,
        };
        mapper.power_on(cart);
        mapper
    }

    fn sync(&mut self, cart: &mut CartData) {
        let wide = self.submapper == 0 || self.reg & 0x02 != 0;
        let prg_and = if wide { 0x1F } else { 0x0F };
        let chr_and = if wide { 0xFF } else { 0x7F };
        let reg = i32::from(self.reg);
        self.core.sync_prg(prg_and, (reg << 4) & !prg_and);
        self.core.sync_chr(chr_and, (reg << 7) & !chr_and);
        self.core.sync_mirror(cart);
    }

    fn write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let decoded = self.core.decode_reg(addr);
        if self.core.write_reg(addr, value) {
            if decoded & 0xF000 == 0x9000 {
                self.core.mirroring = value;
            }
            self.sync(cart);
        }
    }

    fn write_irq(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        self.irq_asserted = false;
        match addr & 0x1C {
            0x0C => self.irq_enabled = 0,
            0x08 => {
                self.irq_enabled = 1;
                self.irq_counter = 0;
            }
            0x18 => {
                self.reg = value;
                self.sync(cart);
            }
            0x1C => self.irq_counter = 0,
            _ => {}
        }
    }
}

impl Mapper for Mapper563 {
    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.reg = 0;
        self.irq_enabled = 0;
        self.irq_counter = 0;
        self.irq_asserted = false;
        self.core.clear();
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg = 0;
        self.irq_enabled = 0;
        self.irq_counter = 0;
        self.irq_asserted = false;
        self.core.clear();
        self.sync(cart);
    }

    fn clear_irq_line(&mut self) {
        self.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr >= 0x8000 {
            self.core.read_prg(cart, addr)
        } else if addr < 0x7000 {
            self.core.pins
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x7000 {
            self.core.pins = value;
            self.sync(cart);
        } else if addr >= 0x8000 {
            if addr >= 0xF000 {
                self.write_irq(cart, addr, value);
            } else {
                self.write_reg(cart, addr, value);
            }
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x7000 {
            self.core.pins
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x7000 {
            self.core.pins = value;
            self.sync(cart);
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &[], &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut [], &mut [], addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if ctx.dot == 266 {
            self.irq_counter = self.irq_counter.wrapping_add(1);
            if self.irq_counter & 1 == 0 && self.irq_enabled != 0 {
                self.irq_asserted = true;
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_u8(self.reg);
        w.write_u8(self.irq_enabled);
        w.write_u8(self.irq_counter);
        w.write_bool(self.irq_asserted);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(r)?;
        self.reg = r.read_u8()?;
        self.irq_enabled = r.read_u8()?;
        self.irq_counter = r.read_u8()?;
        self.irq_asserted = r.read_bool()?;
        self.core.sync_mirror(cart);
        Ok(())
    }
}
