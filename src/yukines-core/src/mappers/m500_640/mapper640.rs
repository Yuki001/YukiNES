//! NES 2.0 mapper 640: N6-H/D+RAM.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{pow2_ceil, PageTable};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper640 {
    pages: PageTable,
    reg: [u8; 2],
    scratch: [u8; 4],
}

impl Mapper640 {
    pub fn new(cart: &mut CartData) -> Mapper640 {
        let mut mapper = Mapper640 {
            pages: Self::new_pages(cart),
            reg: [0; 2],
            scratch: [0; 4],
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
        if self.reg[1] & 0x08 != 0 {
            if self.reg[1] & 0x04 != 0 {
                self.pages.set_prg16(0x8000, i32::from(self.reg[0]));
                self.pages.set_prg16(0xC000, i32::from(self.reg[0]));
            } else {
                self.pages
                    .set_prg32(0x8000, i32::from(self.reg[0] >> 1));
            }
        } else {
            self.pages.set_prg16(0x8000, i32::from(self.reg[0]));
            self.pages
                .set_prg16(0xC000, i32::from(self.reg[0] | 0x07));
        }
        self.pages.set_chr8(0);
        self.pages
            .set_mirror_code(if self.reg[1] & 0x01 != 0 { 0 } else { 1 });
        self.pages.apply_mirror(cart);
    }

    fn write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if addr & 0x4000 != 0 {
            self.reg[0] = (self.reg[0] & !0x07) | (value & 0x07);
        } else {
            self.reg[usize::from((addr >> 8) & 1)] = value;
        }
        self.sync(cart);
    }

    fn read_exp(&self, addr: u16, open_bus: u8) -> u8 {
        if (0x5000..=0x5FFF).contains(&addr) {
            self.scratch[usize::from(addr & 3)]
        } else {
            open_bus
        }
    }

    fn write_exp(&mut self, addr: u16, value: u8) {
        if (0x5000..=0x5FFF).contains(&addr) {
            self.scratch[usize::from(addr & 3)] = value;
        }
    }
}

impl Mapper for Mapper640 {
    fn has_exp_reads(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = Self::new_pages(cart);
        self.reg = [0; 2];
        self.scratch = [0; 4];
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg = [0; 2];
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x4020..=0x5FFF => self.read_exp(addr, ctx.open_bus),
            0x6000..=0xFFFF => self.pages.read_prg(cart, addr),
            _ => ctx.open_bus,
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr {
            0x4020..=0x5FFF => self.write_exp(addr, value),
            0x6000..=0xFFFF => self.write_reg(cart, addr, value),
            _ => {}
        }
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_exp(addr, ctx.open_bus)
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_exp(addr, value);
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
        w.write_bytes(&self.scratch);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        r.read_into(&mut self.reg)?;
        r.read_into(&mut self.scratch)
    }
}
