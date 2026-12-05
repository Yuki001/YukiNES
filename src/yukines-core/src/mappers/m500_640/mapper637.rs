//! NES 2.0 mapper 637: KL003 MMC1A multicart with DIP-controlled reads.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc1::Nes2Mmc1Core;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper637 {
    core: Nes2Mmc1Core,
    reg_addr: u8,
    pad: u8,
}

impl Mapper637 {
    pub fn new(cart: &mut CartData) -> Mapper637 {
        let mut board = Mapper637 {
            core: Nes2Mmc1Core::new(true, true),
            reg_addr: 0,
            pad: 0,
        };
        board.sync(cart);
        board
    }

    fn prg_bank(&self, bank: u8) -> i32 {
        if self.reg_addr & 0x04 != 0 {
            if self.reg_addr & 0x02 != 0 {
                return self.core.prg_bank(0);
            }
            return (self.core.prg_bank(0) & !1) | i32::from(bank & 1);
        }
        self.core.prg_bank(bank)
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.core.chr_writable = true;
        self.core.sync_mirror(cart);
        let prg_or = i32::from(self.reg_addr) << 3;
        let low = (self.prg_bank(0) & 0x07) | (prg_or & !0x07);
        let high = (self.prg_bank(1) & 0x07) | (prg_or & !0x07);
        self.core.set_prg16(cart, false, low);
        self.core.set_prg16(cart, true, high);
        let chr_or = i32::from(self.reg_addr) << 5;
        self.core.sync_chr(cart, 0x1F, chr_or & !0x1F);
    }

    fn write_mmc1(&mut self, cart: &mut CartData, cycle: i64, addr: u16, value: u8) {
        if self.core.write(cycle, addr, value) {
            self.sync(cart);
        }
    }

    fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        if self.reg_addr & 0x08 != 0 {
            let mangled = (addr & !0x0003) | u16::from(self.pad & 0x03);
            return self.core.read_prg(cart, mangled);
        }
        self.core.read_prg(cart, addr)
    }
}

impl Mapper for Mapper637 {
    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.core.clear();
        self.reg_addr = 0;
        self.pad = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.core.clear();
        self.reg_addr = 0;
        self.pad = self.pad.wrapping_add(1);
        self.sync(cart);
    }

    fn set_dip_switch(&mut self, _cart: &mut CartData, value: u8) -> bool {
        self.pad = value;
        true
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            self.write_mmc1(cart, ctx.cpu_cycle, addr, value);
        }
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.core.cpu_tick();
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        if self.core.wram_enabled() {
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
        w.write_u8(self.pad);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(r)?;
        self.reg_addr = r.read_u8()?;
        self.pad = r.read_u8()?;
        self.sync(cart);
        Ok(())
    }
}
