//! NES 2.0 mapper 614: New Star 9135.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{pow2_ceil, PageTable};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper614 {
    pages: PageTable,
    reg: [u8; 3],
}

impl Mapper614 {
    pub fn new(cart: &mut CartData) -> Mapper614 {
        let mut mapper = Mapper614 {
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
        let prg = i32::from((self.reg[0] & 0x30) | ((self.reg[1] << 3) & 0x08));
        if self.reg[0] & 0x08 != 0 {
            if self.reg[0] & 0x40 != 0 {
                self.pages.set_prg32(
                    0x8000,
                    (prg >> 1 & 0x1C) | (i32::from(self.reg[0] >> 1) & 0x03),
                );
            } else {
                let bank = (prg & 0x38) | i32::from(self.reg[2] & 0x07);
                self.pages.set_prg16(0x8000, bank);
                self.pages.set_prg16(0xC000, bank);
            }
        } else {
            self.pages.set_prg16(
                0x8000,
                (prg & 0x38) | i32::from(self.reg[2] & 0x07),
            );
            self.pages.set_prg16(0xC000, (prg & 0x38) | 0x07);
        }
        self.pages.set_chr8(0);
        self.pages
            .set_mirror_code(if self.reg[0] & 0x80 != 0 { 0 } else { 1 });
        self.pages.apply_mirror(cart);
    }
}

impl Mapper for Mapper614 {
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
        if addr >= 0x8000 {
            self.reg[usize::from((addr >> 13) & 2)] = value;
            if addr & 0x4000 == 0 {
                self.reg[1] = (addr & 0xFF) as u8;
            }
            self.sync(cart);
        }
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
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
