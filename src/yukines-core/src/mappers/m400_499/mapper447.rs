//! Mapper 447 — KL-06/GC007/KL-07 VRC4 multicart.

use crate::error::EmuResult;
use crate::mappers::common::nes2_vrc24::Nes2Vrc24Core;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper447 {
    core: Nes2Vrc24Core,
    submapper: u8,
    reg: u8,
    pad: u8,
    wram_size: usize,
}

impl Mapper447 {
    pub fn new(cart: &mut CartData) -> Mapper447 {
        let submapper = cart.submapper;
        let (a0, a1) = if submapper == 2 {
            (0x02, 0x04)
        } else {
            (0x04, 0x08)
        };
        let wram_size = if cart.nes2 {
            cart.prg_ram_size + cart.prg_ram_save_size
        } else {
            2048
        };
        let mut mapper = Mapper447 {
            core: Nes2Vrc24Core::new(true, false, a0, a1),
            submapper,
            reg: 0,
            pad: 0,
            wram_size,
        };
        mapper.power_on(cart);
        mapper
    }

    fn sync(&mut self, cart: &mut CartData) {
        let (prg_and, prg_or, chr_and, chr_or) = if self.submapper == 2 {
            (
                0x1F,
                i32::from(self.reg) << 4 & !0x1F,
                0x7F,
                i32::from(self.reg) << 6 & !0x7F,
            )
        } else {
            (
                0x0F,
                i32::from(self.reg) << 4,
                0x7F,
                i32::from(self.reg) << 7,
            )
        };
        for slot in 0..4u8 {
            let bank = if self.reg & 0x04 != 0 {
                let selector = if self.submapper == 0 { 0x02 } else { 0x08 };
                let mask = if self.reg & selector != 0 { 1 } else { 3 };
                (self.core.vrc_prg_bank(slot & 1) & !mask) | (i32::from(slot) & mask)
            } else {
                self.core.vrc_prg_bank(slot)
            };
            self.core.prg8[usize::from(slot)] = (bank & prg_and) | prg_or;
        }
        self.core.sync_chr(chr_and, chr_or);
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

    fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        let addr = if self.submapper != 1 && self.reg & 0x08 != 0 && self.reg & 0x04 == 0 {
            (addr & !0x03) | u16::from(self.pad & 0x03)
        } else {
            addr
        };
        self.core.read_prg(cart, addr)
    }
}

impl Mapper for Mapper447 {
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
        self.pad = 0;
        self.core.clear();
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg = 0;
        self.pad = self.pad.wrapping_add(1);
        self.core.clear();
        self.sync(cart);
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        if self.submapper != 0 {
            return false;
        }
        self.pad = value;
        self.sync(cart);
        true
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
            self.read_prg(cart, addr)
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
        w.write_u8(self.pad);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(r)?;
        self.reg = r.read_u8()?;
        self.pad = r.read_u8()?;
        self.core.sync_mirror(cart);
        Ok(())
    }
}
