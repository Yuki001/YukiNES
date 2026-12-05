//! NES 2.0 mapper 615: LB12in1.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{pow2_ceil, PageTable};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper615 {
    pages: PageTable,
    reg: [u8; 3],
}

impl Mapper615 {
    pub fn new(cart: &mut CartData) -> Mapper615 {
        let mut mapper = Mapper615 {
            pages: Self::new_pages(cart),
            reg: [0; 3],
        };
        mapper.power_on(cart);
        mapper
    }

    fn new_pages(cart: &CartData) -> PageTable {
        let mut pages = PageTable::new(cart);
        pages.wram_size = pow2_ceil(cart.wram.len().max(8192));
        pages.chr_size = pow2_ceil(cart.chr.len().max(8192));
        pages
    }

    fn sync(&mut self, cart: &mut CartData) {
        let prg = i32::from((self.reg[0] & 0x34) | ((self.reg[1] << 3) & 0x08));
        if self.reg[0] & 0x08 != 0 {
            if self.reg[0] & 0x20 != 0 && self.reg[1] & 0x01 != 0 {
                self.pages.set_prg16(
                    0x8000,
                    (prg & 0x3C) | i32::from(self.reg[2] & 0x03),
                );
                self.pages.set_prg16(0xC000, (prg & 0x3C) | 0x03);
            } else {
                self.pages.set_prg16(
                    0x8000,
                    (prg & 0x38) | i32::from(self.reg[2] & 0x07),
                );
                self.pages.set_prg16(0xC000, (prg & 0x38) | 0x07);
            }
        } else {
            self.pages.set_prg32(
                0x8000,
                (prg >> 1 & 0x1C) | (i32::from(self.reg[0] >> 1) & 0x03),
            );
        }
        self.pages.set_chr8(0);
        self.pages
            .set_mirror_code(if self.reg[0] & 0x80 != 0 { 0 } else { 1 });
        self.pages.apply_mirror(cart);
    }

    fn write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if addr < 0x8000 {
            self.reg[0] = value;
            self.reg[1] = (addr & 0xFF) as u8;
        } else {
            self.reg[2] = value;
        }
        self.sync(cart);
    }
}

impl Mapper for Mapper615 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = Self::new_pages(cart);
        self.reg = [0; 3];
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg = [0; 3];
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr >= 0x6000 {
            self.pages.read_prg(cart, addr)
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x6000 {
            self.write_reg(cart, addr, value);
        }
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_reg(cart, addr, value);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.pages.write_chr(cart, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_bytes(&self.reg);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        r.read_into(&mut self.reg)
    }
}
