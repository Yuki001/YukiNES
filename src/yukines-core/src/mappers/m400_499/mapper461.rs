//! CM-9309 MMC1A multicart (461 and 752).

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc1::Nes2Mmc1Core;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper461 {
    core: Nes2Mmc1Core,
    reg_addr: u8,
}

impl Mapper461 {
    pub fn new(cart: &mut CartData) -> Mapper461 {
        let mut board = Mapper461 {
            core: Nes2Mmc1Core::new(true, true),
            reg_addr: 0,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.core.chr_writable = true;
        self.core.sync_mirror(cart);
        if self.reg_addr & 0x04 != 0 {
            let prg_and = if self.reg_addr & 0x08 != 0 {
                0x07
            } else {
                0x03
            };
            let prg_or = i32::from(self.reg_addr & 0x0C);
            self.core.sync_prg(cart, prg_and, prg_or);
            let chr_or = i32::from(self.reg_addr << 2) & 0x20;
            self.core.sync_chr(cart, 0x1F, chr_or);
        } else {
            let bank = i32::from(self.reg_addr & 0x03);
            self.core.set_prg16(cart, false, bank);
            self.core.set_prg16(cart, true, bank);
            self.core.sync_chr(cart, 0x07, 0x40);
        }
    }

    fn write_mmc1(&mut self, cart: &mut CartData, cycle: i64, addr: u16, value: u8) {
        if self.core.write(cycle, addr, value) {
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper461 {
    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.core.clear();
        self.reg_addr = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.core.clear();
        self.reg_addr = 0;
        self.sync(cart);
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
        if cart.mapper_number == 752 {
            ctx.open_bus
        } else {
            0
        }
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        self.reg_addr = (addr & 0xFF) as u8;
        self.sync(cart);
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
