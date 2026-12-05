//! Mapper 635 — game-slot VRC4 multicart.

use crate::error::EmuResult;
use crate::mappers::common::nes2_vrc24::{ChrSlot, Nes2Vrc24Core};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper635 {
    core: Nes2Vrc24Core,
    reg: u8,
    wram_size: usize,
}

impl Mapper635 {
    pub fn new(cart: &mut CartData) -> Mapper635 {
        let wram_size = if cart.nes2 {
            cart.prg_ram_size + cart.prg_ram_save_size
        } else {
            8192
        };
        let mut mapper = Mapper635 {
            core: Nes2Vrc24Core::new(true, true, 0x05, 0x0A),
            reg: 0,
            wram_size,
        };
        mapper.power_on(cart);
        mapper
    }

    fn sync(&mut self, cart: &mut CartData) {
        let slots = self.reg & 0x0E;
        let prg_and = if slots == 0x04 { 0x7F } else { 0x0F };
        let chr_and = if slots == 0x00 { 0x3FF } else { 0x7F };
        let reg = i32::from(self.reg);
        for slot in 0..4u8 {
            let bank = self.core.vrc_prg_bank(slot);
            let bank = (bank & 0x0F) | if bank & 0x10 != 0 { 0x70 } else { 0x20 };
            self.core.prg8[usize::from(slot)] = (bank & prg_and) | ((reg << 3) & !prg_and);
        }
        for slot in 0..8u8 {
            let bank = self.core.vrc_chr_bank(slot);
            let bank = (bank & 0x7F) | if bank & 0x80 != 0 { 0x380 } else { 0 };
            self.core.chr_slot[usize::from(slot)] =
                ChrSlot::Chip((bank & chr_and) | ((reg << 6) & !chr_and));
        }
        self.core.sync_mirror(cart);
        if self.reg & 0x20 != 0 && self.reg & 0x10 == 0 {
            self.core.a0 = 0x0A;
            self.core.a1 = 0x05;
        } else {
            self.core.a0 = 0x05;
            self.core.a1 = 0x0A;
        }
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

    fn read_low(&self, cart: &CartData, addr: u16) -> u8 {
        let gated = self.core.misc & 1 != 0 || self.wram_size >= 8192;
        if !gated || self.wram_size == 0 {
            return (addr >> 8) as u8;
        }
        let index = usize::from(addr.wrapping_sub(0x6000)) & (self.wram_size - 1);
        cart.wram.get(index).copied().unwrap_or(0)
    }

    fn write_low(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let gated = self.core.misc & 1 != 0 || self.wram_size >= 8192;
        if !gated {
            return;
        }
        if self.wram_size != 0 {
            let index = usize::from(addr.wrapping_sub(0x6000)) & (self.wram_size - 1);
            if let Some(cell) = cart.wram.get_mut(index) {
                *cell = value;
            }
        }
        if self.reg & 0x01 == 0 {
            self.reg = (addr & 0xFF) as u8;
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper635 {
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
            self.read_low(cart, addr)
        } else {
            self.core.read_prg(cart, addr)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            self.write_low(cart, addr, value);
        } else {
            self.write_reg(cart, addr, value);
        }
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_low(cart, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_low(cart, addr, value);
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
