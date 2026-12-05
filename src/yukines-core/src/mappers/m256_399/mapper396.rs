//! Mapper 396 — YY850437C (`396.c`).

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper396 {
    pages: PageTable,
    submapper: u8,
    reg: [u8; 2],
}

impl Mapper396 {
    pub fn new(cart: &mut CartData) -> Mapper396 {
        let mut board = Mapper396 {
            pages: PageTable::new(cart),
            submapper: cart.submapper,
            reg: [0; 2],
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.pages.chr_writable = self.pages.chr_chip_ram;
        self.pages.set_prg16(
            0x8000,
            (i32::from(self.reg[0]) << 3) | i32::from(self.reg[1] & 7),
        );
        self.pages
            .set_prg16(0xC000, (i32::from(self.reg[0]) << 3) | 7);
        self.pages.set_chr8(0);
        let bit = match self.submapper {
            1 => 0x40,
            2 | 3 => 0x20,
            _ => 0x60,
        };
        self.pages
            .set_mirror_code(if (self.reg[0] & bit) != 0 { 0 } else { 1 });
        self.pages.apply_mirror(cart);
    }
}

impl Mapper for Mapper396 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = PageTable::new(cart);
        self.reg = [0; 2];
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        if self.submapper != 3 {
            self.reg = [0; 2];
        }
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            ctx.open_bus
        } else {
            self.pages.read_prg(cart, addr)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        let index = if self.submapper == 3 {
            usize::from((addr >> 14) & 1)
        } else if (addr & 0xE000) == 0xA000 {
            0
        } else {
            1
        };
        self.reg[index] = value;
        self.sync(cart);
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
        r.read_into(&mut self.reg)?;
        Ok(())
    }
}
