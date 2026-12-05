//! Mapper 280 — K-3017 (`280.c`).

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper280 {
    pages: PageTable,
    submapper: u8,
    latch: u8,
    latch_addr: u16,
    mode: u8,
}

impl Mapper280 {
    pub fn new(cart: &mut CartData) -> Mapper280 {
        let mut board = Mapper280 {
            pages: PageTable::new(cart),
            submapper: cart.submapper,
            latch: 0,
            latch_addr: 0,
            mode: 0,
        };
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        if (self.mode & 1) != 0 {
            if self.submapper == 1 {
                let bank = ((self.latch_addr >> 2) & 7) | 0x20;
                self.pages.set_prg16(0x8000, i32::from(bank));
            } else {
                self.pages
                    .set_prg16(0x8000, 0x20 | i32::from(self.latch & 7));
            }
            self.pages.set_prg16(0xC000, 0x27);
            self.pages.set_mirror_code(1);
        } else {
            if (self.latch_addr & 0x01) != 0 {
                let bank = ((self.latch_addr >> 3) & 0x0F) as i32;
                self.pages.set_prg32(0x8000, bank);
            } else {
                let bank = ((self.latch_addr >> 2) & 0x1F) as i32;
                self.pages.set_prg16(0x8000, bank);
                self.pages.set_prg16(0xC000, bank);
            }
            if (self.latch_addr & 0x80) == 0 {
                self.pages.set_prg16(0xC000, 0);
            }
            self.pages
                .set_mirror_code(if (self.latch_addr & 0x02) != 0 { 0 } else { 1 });
        }
        let writable = (self.mode & 1) != 0 || (self.latch_addr & 0x80) == 0;
        self.pages.chr_chip_ram = writable;
        self.pages.chr_writable = writable;
        self.pages.set_chr8(0);
        self.pages.apply_mirror(cart);
    }
}

impl Mapper for Mapper280 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = PageTable::new(cart);
        self.pages.chr_chip_ram = self.pages.chr_units == 0;
        self.pages.chr_writable = self.pages.chr_chip_ram;
        self.latch = 0;
        self.latch_addr = 0;
        self.mode = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        if self.pages.prg_units > 32 {
            self.mode ^= 1;
        }
        self.latch_addr = 0;
        self.latch = 0;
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

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        self.latch_addr = addr;
        self.latch = value;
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
        w.write_bool(self.pages.chr_chip_ram);
        w.write_u8(self.latch);
        w.write_u16(self.latch_addr);
        w.write_u8(self.mode);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        self.pages.chr_chip_ram = r.read_bool()?;
        self.latch = r.read_u8()?;
        self.latch_addr = r.read_u16()?;
        self.mode = r.read_u8()?;
        Ok(())
    }
}
