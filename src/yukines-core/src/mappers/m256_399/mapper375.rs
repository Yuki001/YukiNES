//! Mapper 375 — 135-in-1 (`375.c`).

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper375 {
    pages: PageTable,
    latch_addr: u16,
    reg: u8,
}

impl Mapper375 {
    pub fn new(cart: &mut CartData) -> Mapper375 {
        let mut board = Mapper375 {
            pages: PageTable::new(cart),
            latch_addr: 0,
            reg: 0,
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.pages.chr_writable = self.pages.chr_chip_ram;
        let addr = self.latch_addr;
        let data = self.reg;
        let bank32 = addr & 1;
        let p = ((addr >> 2) & 0x1F) + ((addr & 0x100) >> 3) + ((addr & 0x400) >> 4);
        let low = (addr >> 9) & 1;
        let mut p_8000 = p;
        if ((addr >> 11) & 1) != 0 {
            p_8000 = (p & 0x7E) | u16::from(data & 7);
        }
        if ((addr >> 7) & 1) != 0 {
            if bank32 != 0 {
                self.pages.set_prg32(0x8000, i32::from(p >> 1));
            } else {
                self.pages.set_prg16(0x8000, i32::from(p_8000));
                self.pages.set_prg16(0xC000, i32::from(p));
            }
        } else if bank32 != 0 {
            self.pages.set_prg16(0x8000, i32::from(p_8000 & 0x7E));
            self.pages
                .set_prg16(0xC000, i32::from(if low != 0 { p | 7 } else { p & 0x78 }));
        } else {
            self.pages.set_prg16(0x8000, i32::from(p_8000));
            self.pages
                .set_prg16(0xC000, i32::from(if low != 0 { p | 7 } else { p & 0x78 }));
        }
        let writable = (addr & 0x80) != 0x80;
        self.pages.chr_writable = writable;
        self.pages.set_chr_with_writable(0, 0, 8192, writable);
        self.pages.set_mirror_code(((addr >> 1) & 1) as u8 ^ 1);
        self.pages.set_prg_ram(0x6000, 0, 8192);
        self.pages.apply_mirror(cart);
    }
}

impl Mapper for Mapper375 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = PageTable::new(cart);
        self.latch_addr = 0;
        self.reg = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.latch_addr = 0;
        self.reg = 0;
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
        if (0x6000..=0x7FFF).contains(&addr) {
            self.pages.write_prg_wram(cart, addr, value);
        } else if addr >= 0x8000 {
            if (self.latch_addr & 0x800) != 0 {
                self.reg = value;
            } else {
                self.latch_addr = addr;
                self.reg = value;
            }
            self.sync(cart);
        }
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.pages.write_prg_wram(cart, addr, value);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.pages.write_chr(cart, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_u16(self.latch_addr);
        w.write_u8(self.reg);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        self.latch_addr = r.read_u16()?;
        self.reg = r.read_u8()?;
        Ok(())
    }
}
