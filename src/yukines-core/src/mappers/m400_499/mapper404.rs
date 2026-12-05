//! NES 2.0 mapper 404: JY012005 Super HiK 8-in-1.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc1::Nes2Mmc1Core;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper404 {
    core: Nes2Mmc1Core,
    submapper: u8,
    outer: u8,
}

impl Mapper404 {
    pub fn new(cart: &mut CartData) -> Mapper404 {
        let mut board = Mapper404 {
            core: Nes2Mmc1Core::new(false, false),
            submapper: cart.submapper,
            outer: 0,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.core.chr_writable = true;
        if self.submapper != 7 {
            self.core.sync_mirror(cart);
        }

        let mask = if self.outer & 0x40 != 0 { 0x07 } else { 0x0F };
        let base = (i32::from(self.outer) << 3) & !mask;
        let bank = i32::from(self.core.reg[3]);
        let low = (bank & mask) | base;
        let high = match self.core.reg[0] & 0x0C {
            0x0C => (0x0F & mask) | base,
            0x08 => base,
            _ => ((bank & !1) + 1) & mask | base,
        };
        match self.core.reg[0] & 0x0C {
            0x0C => {
                self.core.set_prg16(cart, false, low);
                self.core.set_prg16(cart, true, high);
            }
            0x08 => {
                self.core.set_prg16(cart, true, low);
                self.core.set_prg16(cart, false, high);
            }
            _ => {
                self.core
                    .set_prg16(cart, false, ((bank & !1) & mask) | base);
                self.core
                    .set_prg16(cart, true, (((bank & !1) + 1) & mask) | base);
            }
        }

        let chr_base = i32::from(self.outer) << 5;
        if self.core.reg[0] & 0x10 != 0 {
            self.core
                .set_chr4(cart, false, (i32::from(self.core.reg[1]) & 0x1F) | chr_base);
            self.core
                .set_chr4(cart, true, (i32::from(self.core.reg[2]) & 0x1F) | chr_base);
        } else {
            let bank = (i32::from(self.core.reg[1]) >> 1) & 0x1F;
            self.core.set_chr8(cart, bank | (chr_base >> 1));
        }
    }

    fn write_mmc1(&mut self, cart: &mut CartData, cycle: i64, addr: u16, value: u8) {
        if self.core.write(cycle, addr, value) {
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper404 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.core.clear();
        self.outer = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.core.clear();
        self.outer = 0;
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

    fn cpu_write_wram(&mut self, cart: &mut CartData, _addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if self.outer & 0x80 == 0 {
            self.outer = value;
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
        w.write_u8(self.outer);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(r)?;
        self.outer = r.read_u8()?;
        self.sync(cart);
        Ok(())
    }
}
