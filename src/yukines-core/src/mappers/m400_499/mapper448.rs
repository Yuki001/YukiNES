//! Mapper 448 — 830768C VRC4/AOROM multicart.

use crate::error::EmuResult;
use crate::mappers::common::nes2_vrc24::{ChrSlot, Nes2Vrc24Core};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper448 {
    core: Nes2Vrc24Core,
    reg: u8,
}

impl Mapper448 {
    pub fn new(cart: &mut CartData) -> Mapper448 {
        let mut mapper = Mapper448 {
            core: Nes2Vrc24Core::new(true, false, 0x04, 0x08),
            reg: 0,
        };
        mapper.power_on(cart);
        mapper
    }

    fn sync(&mut self, cart: &mut CartData) {
        let bank = self.core.vrc_prg_bank(0);
        if self.reg & 8 != 0 {
            let prg = (bank & 0x07) | (i32::from(self.reg) << 2 & !0x07);
            for slot in 0..4 {
                self.core.prg8[slot] = prg * 4 + slot as i32;
            }
            cart.mirroring = if bank & 0x10 != 0 {
                Mirroring::SingleHigh
            } else {
                Mirroring::SingleLow
            };
        } else {
            let and = if self.reg & 4 != 0 { 0xF } else { 0x7 };
            let or = i32::from(self.reg) << 3;
            for offset in 0..2 {
                self.core.prg8[offset] = ((bank & and) | (or & !and)) * 2 + offset as i32;
                self.core.prg8[offset + 2] = (and | (or & !and)) * 2 + offset as i32;
            }
            self.core.sync_mirror(cart);
        }
        for slot in 0..8 {
            self.core.chr_slot[slot] = ChrSlot::Chip(slot as i32);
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

    fn low_enabled(&self, cart: &CartData) -> bool {
        self.core.misc & 1 != 0 || cart.prg_ram_size + cart.prg_ram_save_size >= 8192
    }

    fn write_low(&mut self, cart: &mut CartData, addr: u16, _value: u8) {
        if self.low_enabled(cart) {
            self.reg = (addr & 0xFF) as u8;
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper448 {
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
        if addr >= 0x8000 {
            self.core.read_prg(cart, addr)
        } else if self.low_enabled(cart) {
            0
        } else {
            (addr >> 8) as u8
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            self.write_low(cart, addr, value);
        } else if self.reg & 8 != 0 {
            self.write_reg(cart, 0x8000, value);
        } else {
            self.write_reg(cart, addr, value);
        }
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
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
