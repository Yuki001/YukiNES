//! Mapper 354 — FAM250 / 81-01-39-C / SCHI-24 (`354.c`).

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper354 {
    pages: PageTable,
    submapper: u8,
    latch_addr: u16,
    latch_data: u8,
}

impl Mapper354 {
    pub fn new(cart: &mut CartData) -> Mapper354 {
        let mut board = Mapper354 {
            pages: PageTable::new(cart),
            submapper: cart.submapper,
            latch_addr: 0,
            latch_data: 0,
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.pages.chr_writable = self.pages.chr_chip_ram;
        let addr = self.latch_addr;
        let data = self.latch_data;
        let prg = if self.submapper == 1 {
            i32::from(data & 0x3F)
                | ((i32::from(addr) << 2) & 0x40)
                | ((i32::from(addr) >> 5) & 0x80)
        } else {
            i32::from(data & 0x3F) | ((i32::from(addr) << 4) & 0x40)
        };
        match addr & 7 {
            0 | 4 => self.pages.set_prg32(0x8000, prg >> 1),
            1 => {
                self.pages.set_prg16(0x8000, prg);
                self.pages.set_prg16(0xC000, prg | 7);
            }
            2 | 6 => {
                let bank = (prg << 1) | i32::from(data >> 7);
                for at in [0x8000u16, 0xA000, 0xC000, 0xE000] {
                    self.pages.set_prg8(at, bank);
                }
            }
            3 | 7 => {
                self.pages.set_prg16(0x8000, prg);
                self.pages.set_prg16(0xC000, prg);
            }
            5 => {
                self.pages
                    .set_prg8(0x6000, (prg << 1) | i32::from(data >> 7));
                self.pages.set_prg32(0x8000, (prg >> 1) | 3);
            }
            _ => {}
        }
        let writable = (addr & 0x08) == 0;
        self.pages.chr_writable = writable;
        self.pages.set_chr_with_writable(0, 0, 8192, writable);
        self.pages
            .set_mirror_code(if (data & 0x40) != 0 { 0 } else { 1 });
        self.pages.apply_mirror(cart);
    }
}

impl Mapper for Mapper354 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = PageTable::new(cart);
        self.latch_addr = 0;
        self.latch_data = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.latch_addr = 0;
        self.latch_data = 0;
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
        let base = if self.submapper == 1 { 0xE000 } else { 0xF000 };
        if addr >= base {
            self.latch_addr = addr;
            self.latch_data = value;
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
        w.write_u16(self.latch_addr);
        w.write_u8(self.latch_data);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        self.latch_addr = r.read_u16()?;
        self.latch_data = r.read_u8()?;
        Ok(())
    }
}
