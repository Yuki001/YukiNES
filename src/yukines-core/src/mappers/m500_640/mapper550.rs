//! NES 2.0 mapper 550: 7-in-1 1993 Chess Series.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc1::Nes2Mmc1Core;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper550 {
    core: Nes2Mmc1Core,
    submapper: u8,
    outer: u8,
    latch: u8,
}

impl Mapper550 {
    pub fn new(cart: &mut CartData) -> Mapper550 {
        let mut board = Mapper550 {
            core: Nes2Mmc1Core::new(false, false),
            submapper: cart.submapper,
            outer: 0,
            latch: 0,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.core.chr_writable = true;
        if self.submapper != 7 {
            self.core.sync_mirror(cart);
        }
        if self.outer & 0x06 == 0x06 {
            let prg_base = i32::from(self.outer) << 2;
            let bank = i32::from(self.core.reg[3]);
            let low = (bank & 0x07) | prg_base;
            let high = ((bank & !1) + 1) & 0x07 | prg_base;
            match self.core.reg[0] & 0x0C {
                0x0C => {
                    self.core.set_prg16(cart, false, low);
                    self.core.set_prg16(cart, true, (0x0F & 0x07) | prg_base);
                }
                0x08 => {
                    self.core.set_prg16(cart, true, low);
                    self.core.set_prg16(cart, false, prg_base);
                }
                _ => {
                    self.core
                        .set_prg16(cart, false, ((bank & !1) & 0x07) | prg_base);
                    self.core.set_prg16(cart, true, high);
                }
            }

            let chr_base = (i32::from(self.outer) << 2) & 0x18;
            if self.core.reg[0] & 0x10 != 0 {
                self.core
                    .set_chr4(cart, false, (i32::from(self.core.reg[1]) & 0x07) | chr_base);
                self.core
                    .set_chr4(cart, true, (i32::from(self.core.reg[2]) & 0x07) | chr_base);
            } else {
                let bank = (i32::from(self.core.reg[1]) >> 1) & 0x07;
                self.core.set_chr8(cart, bank | (chr_base >> 1));
            }
        } else {
            self.core.set_prg32(
                cart,
                (i32::from(self.latch) >> 4) | (i32::from(self.outer) << 1),
            );
            self.core.set_chr8(
                cart,
                i32::from(self.latch & 0x03) | ((i32::from(self.outer) << 1) & 0x0C),
            );
        }
    }

    fn write_mmc1(&mut self, cart: &mut CartData, cycle: i64, addr: u16, value: u8) {
        if self.core.write(cycle, addr, value) {
            self.sync(cart);
        }
    }

    fn wram_bytes(cart: &CartData) -> usize {
        8192usize.min(cart.wram.len().max(1))
    }
}

impl Mapper for Mapper550 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.core.clear();
        self.outer = 0;
        self.latch = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.core.clear();
        self.outer = 0;
        self.latch = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.core.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.core.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        self.latch = value;
        if self.outer & 0x06 == 0x06 {
            self.write_mmc1(cart, ctx.cpu_cycle, addr, value);
        }
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if !self.core.wram_enabled() {
            return ctx.open_bus;
        }
        let index = usize::from(addr & 0x1FFF) % Self::wram_bytes(cart);
        cart.wram.get(index).copied().unwrap_or(0)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (0x7000..=0x7FFF).contains(&addr) {
            if self.outer & 0x08 == 0 {
                self.outer = (addr & 0x0F) as u8;
                self.sync(cart);
            }
            return;
        }
        let size = Self::wram_bytes(cart);
        if size == 0 || !self.core.wram_enabled() {
            return;
        }
        let index = usize::from(addr & 0x1FFF) % size;
        if let Some(slot) = cart.wram.get_mut(index) {
            *slot = value;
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
        w.write_u8(self.latch);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(r)?;
        self.outer = r.read_u8()?;
        self.latch = r.read_u8()?;
        self.sync(cart);
        Ok(())
    }
}
