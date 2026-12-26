//! K-3011 MMC1 multicarts (498 and 737).

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc1::Nes2Mmc1Core;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper498 {
    core: Nes2Mmc1Core,
    reg_addr: u8,
}

impl Mapper498 {
    pub fn new(cart: &mut CartData) -> Mapper498 {
        let mut board = Mapper498 {
            core: Nes2Mmc1Core::new(true, cart.mapper_number != 737),
            reg_addr: 0,
        };
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.core.chr_writable = true;
        self.core.sync_mirror(cart);
        // The 737 wiring uses A2 alone for NROM width. A6 does not feed
        // either chip's outer MMC bank lines.
        let legacy = cart.mapper_number == 737;
        let extra = if legacy {
            0
        } else {
            i32::from(self.reg_addr & 0x40)
        };
        let width_mask = if legacy { 0x04 } else { 0x05 };
        if self.reg_addr & 0x20 != 0 {
            let prg_or = (extra >> 1) | i32::from(self.reg_addr & 0x18);
            self.core.sync_prg(cart, 0x07, prg_or);
        } else if self.reg_addr & width_mask != 0 {
            self.core.set_prg32(cart, i32::from(self.reg_addr >> 1));
        } else {
            let bank = i32::from(self.reg_addr);
            self.core.set_prg16(cart, false, bank);
            self.core.set_prg16(cart, true, bank);
        }
        let chr_or = (extra << 1) | (i32::from(self.reg_addr) << 2 & 0x60);
        self.core.sync_chr(cart, 0x1F, chr_or);
    }

    fn write_mmc1(&mut self, cart: &mut CartData, cycle: i64, addr: u16, value: u8) {
        if self.core.write(cycle, addr, value) {
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper498 {
    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.core.clear();
        if cart.mapper_number == 737 {
            self.core.reg[0] = 0x1F;
        }
        self.reg_addr = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.power_on(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.core.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.core.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            self.write_mmc1(cart, ctx.cpu_cycle, addr, value);
        }
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.core.cpu_tick();
    }

    fn peek_cpu_wram(&self, cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        if cart.mapper_number == 737 {
            ctx.open_bus
        } else {
            0
        }
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        if cart.mapper_number == 737 || self.core.wram_enabled() {
            self.reg_addr = (addr & 0xFF) as u8;
            self.sync(cart);
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_u8(self.reg_addr);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(r)?;
        self.reg_addr = r.read_u8()?;
        self.sync(cart);
        Ok(())
    }
}
