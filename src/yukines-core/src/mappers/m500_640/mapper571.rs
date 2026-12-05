//! Mapper 571 — JC-011 VRC4 multicart.

use crate::error::EmuResult;
use crate::mappers::common::nes2_vrc24::Nes2Vrc24Core;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper571 {
    core: Nes2Vrc24Core,
    submapper: u8,
    reg: u8,
    wram_size: usize,
}

impl Mapper571 {
    pub fn new(cart: &mut CartData) -> Mapper571 {
        let wram_size = if cart.nes2 {
            cart.prg_ram_size + cart.prg_ram_save_size
        } else {
            2048
        };
        let mut mapper = Mapper571 {
            core: Nes2Vrc24Core::new(true, true, 0x04, 0x08),
            submapper: cart.submapper,
            reg: 0,
            wram_size,
        };
        mapper.power_on(cart);
        mapper
    }

    fn sync(&mut self, cart: &mut CartData) {
        let prg_and = if self.reg & 0x10 != 0 { 0x1F } else { 0x0F };
        let chr_and = if self.reg & 0x10 != 0 { 0xFF } else { 0x7F };
        let prg_or = i32::from(self.reg) << 1;
        let chr_or = i32::from(self.reg) << 4;
        let nrom = match self.submapper {
            0 => self.reg & 0x06 != 0,
            1 => self.reg & 0x02 != 0 && self.reg & 0x04 != 0,
            _ => true,
        };
        if self.reg & 0x20 != 0 {
            self.core.sync_prg(prg_and, prg_or & !prg_and);
        } else if nrom {
            let bank = i32::from(self.reg >> 1);
            for slot in 0..4 {
                self.core.prg8[slot] = bank * 4 + slot as i32;
            }
        } else {
            let bank = i32::from(self.reg);
            for offset in 0..2 {
                self.core.prg8[offset] = bank * 2 + offset as i32;
                self.core.prg8[offset + 2] = bank * 2 + offset as i32;
            }
        }
        self.core.sync_chr(chr_and, chr_or & !chr_and);
        self.core.sync_mirror(cart);
        if self.reg & 0x10 != 0 {
            self.core.a0 = 0x08;
            self.core.a1 = 0x04;
        } else {
            self.core.a0 = 0x04;
            self.core.a1 = 0x08;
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
        if self.submapper == 2 && addr >= 0x7000 {
            self.reg = (addr & 0xFF) as u8;
            self.sync(cart);
            return;
        }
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
        if self.submapper != 2 && self.reg & 0x01 == 0 {
            self.reg = (addr & 0xFF) as u8;
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper571 {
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
