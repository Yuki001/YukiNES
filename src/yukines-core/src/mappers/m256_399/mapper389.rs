//! Mapper 389 — Caltron 9-in-1 (`389.c`).

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper389 {
    pages: PageTable,
    reg: [u8; 3],
}

impl Mapper389 {
    pub fn new(cart: &mut CartData) -> Mapper389 {
        let mut board = Mapper389 {
            pages: PageTable::new(cart),
            reg: [0; 3],
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.pages.chr_writable = self.pages.chr_chip_ram;
        if (self.reg[1] & 2) != 0 {
            self.pages.set_prg16(
                0x8000,
                i32::from((self.reg[0] >> 2) | ((self.reg[2] >> 2) & 3)),
            );
            self.pages
                .set_prg16(0xC000, i32::from((self.reg[0] >> 2) | 3));
        } else {
            self.pages.set_prg32(0x8000, i32::from(self.reg[0] >> 3));
        }
        self.pages
            .set_chr8(i32::from(((self.reg[1] >> 1) & 0x1C) | (self.reg[2] & 3)));
        self.pages.set_mirror_code((self.reg[0] & 1) ^ 1);
        self.pages.apply_mirror(cart);
    }
}

impl Mapper for Mapper389 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = PageTable::new(cart);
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
        if addr < 0x8000 {
            ctx.open_bus
        } else {
            self.pages.read_prg(cart, addr)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        let index = match addr & 0xF000 {
            0x8000 => 0,
            0x9000 => 1,
            _ => 2,
        };
        self.reg[index] = (addr & 0xFF) as u8;
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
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
        r.read_into(&mut self.reg)?;
        Ok(())
    }
}
