//! Mapper 570 — 9052 VRC4 multicart with an expansion outer register.

use crate::error::EmuResult;
use crate::mappers::common::nes2_vrc24::Nes2Vrc24Core;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper570 {
    core: Nes2Vrc24Core,
    reg: u8,
}

impl Mapper570 {
    pub fn new(cart: &mut CartData) -> Mapper570 {
        let mut mapper = Mapper570 {
            core: Nes2Vrc24Core::new(true, true, 0x01, 0x02),
            reg: 0,
        };
        mapper.power_on(cart);
        mapper
    }

    fn sync(&mut self, cart: &mut CartData) {
        let chr_and = if self.reg & 0x03 != 0 { 0xFF } else { 0x1FF };
        let prg_or = i32::from(self.reg) << 4;
        let chr_or = if self.reg & 0x03 != 0 { 0x200 } else { 0 }
            + if self.reg & 0x02 != 0 { 0x100 } else { 0 };
        self.core.sync_prg(0x0F, prg_or & !0x0F);
        self.core.sync_chr(chr_and, chr_or & !chr_and);
        self.core.sync_mirror(cart);
    }

    fn write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let decoded = self.core.decode_reg(addr);
        if decoded & 0xF000 == 0x9000 && decoded & 1 != 0 {
            return;
        }
        if self.core.write_reg(addr, value) {
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper570 {
    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.reg = 0;
        self.core.clear();
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg = 0;
        self.core.clear();
        self.sync(cart);
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            (addr >> 8) as u8
        } else {
            self.core.read_prg(cart, addr)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            self.write_reg(cart, addr, value);
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        (addr >> 8) as u8
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x5000 {
            self.reg = (addr & 0xFF) as u8;
            self.sync(cart);
        }
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.core.tick_vrc4_irq();
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &[], &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut [], &mut [], addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_u8(self.reg);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(r)?;
        self.reg = r.read_u8()?;
        self.core.sync_mirror(cart);
        Ok(())
    }
}
