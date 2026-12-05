//! Mapper 398 — YY840820C VRC4 derivative.

use crate::error::EmuResult;
use crate::mappers::common::nes2_vrc24::{ChrSlot, Nes2Vrc24Core};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper398 {
    core: Nes2Vrc24Core,
    reg: u8,
}

impl Mapper398 {
    pub fn new(cart: &mut CartData) -> Mapper398 {
        let mut mapper = Mapper398 {
            core: Nes2Vrc24Core::new(true, true, 0x01, 0x02),
            reg: 0xC0,
        };
        mapper.power_on(cart);
        mapper
    }

    fn sync(&mut self, cart: &mut CartData) {
        if self.reg & 0x80 != 0 {
            let prg = i32::from(self.reg >> 5 & 6) | (self.core.vrc_chr_bank(0) >> 2 & 1);
            for slot in 0..4 {
                self.core.prg8[slot] = prg * 4 + slot as i32;
            }
            let chr = 0x40 | i32::from(self.reg >> 3 & 8) | (self.core.vrc_chr_bank(0) & 7);
            for slot in 0..8 {
                self.core.chr_slot[slot] = ChrSlot::Chip(chr * 8 + slot as i32);
            }
        } else {
            self.core.sync_prg(0x0F, 0);
            self.core.sync_chr(0x1FF, 0);
        }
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

impl Mapper for Mapper398 {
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
        self.reg = 0xC0;
        self.core.clear();
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg = 0xC0;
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
            self.reg = (addr & 0xFF) as u8;
            self.write_reg(cart, addr, value);
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        (addr >> 8) as u8
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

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
