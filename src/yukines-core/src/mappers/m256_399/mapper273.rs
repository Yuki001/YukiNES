//! Mapper 273 — VRC2 derivative with a CPU-cycle IRQ.

use crate::error::EmuResult;
use crate::mappers::common::nes2_vrc24::Nes2Vrc24Core;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper273 {
    core: Nes2Vrc24Core,
    irq_enabled: u8,
    irq_counter: u8,
    irq_prescaler: u8,
    irq_mask: u8,
    irq_asserted: bool,
}

impl Mapper273 {
    pub fn new(cart: &mut CartData) -> Mapper273 {
        let mut mapper = Mapper273 {
            core: Nes2Vrc24Core::new(false, true, 0x04, 0x08),
            irq_enabled: 0,
            irq_counter: 0,
            irq_prescaler: 0,
            irq_mask: 0,
            irq_asserted: false,
        };
        mapper.power_on(cart);
        mapper
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.core.sync_prg(0x1F, 0);
        self.core.sync_chr(0x1FF, 0);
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

    fn write_irq(&mut self, addr: u16, value: u8) {
        if addr & 8 == 0 {
            self.irq_counter = value;
            self.irq_asserted = false;
        } else {
            self.irq_enabled = value;
            if self.irq_enabled & 1 == 0 {
                self.irq_prescaler = 0;
                self.irq_mask = 0x7F;
                self.irq_asserted = false;
            }
        }
    }
}

impl Mapper for Mapper273 {
    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.irq_enabled = 0;
        self.irq_counter = 0;
        self.irq_prescaler = 0;
        self.irq_mask = 0;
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
                self.write_irq(addr, value);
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

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.irq_enabled & 1 != 0 {
            self.irq_prescaler = self.irq_prescaler.wrapping_add(1);
            if self.irq_prescaler & self.irq_mask == 0 {
                self.irq_mask = 0xFF;
                self.irq_counter = self.irq_counter.wrapping_add(1);
                self.irq_asserted = self.irq_counter == 0;
            }
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &[], &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut [], &mut [], addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_u8(self.irq_enabled);
        w.write_u8(self.irq_counter);
        w.write_u8(self.irq_prescaler);
        w.write_u8(self.irq_mask);
        w.write_bool(self.irq_asserted);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(r)?;
        self.irq_enabled = r.read_u8()?;
        self.irq_counter = r.read_u8()?;
        self.irq_prescaler = r.read_u8()?;
        self.irq_mask = r.read_u8()?;
        self.irq_asserted = r.read_bool()?;
        self.core.sync_mirror(cart);
        Ok(())
    }
}
