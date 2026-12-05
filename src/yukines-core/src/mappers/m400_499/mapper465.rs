//! Mapper 465 — ET-120 (`465.c`).
//!
//! Split out of `mappers/nes2_w6b.rs`. While the latch's bit 9 is set every
//! `$8000-$FFFF` write only refreshes the data byte; otherwise the address is
//! latched. The PRG bank is `(latch.addr >> 2) & 0x1F | (latch.addr >> 5) &
//! 0x20`, with modes keyed off `latch.addr` bits 9 and 0.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{code_from_mirroring, ChrPage, PageTable, PrgPage};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 465.
pub struct Mapper465 {
    pages: PageTable,
    /// `latch.addr`.
    latch_addr: u16,
    /// `latch.data`.
    latch_data: u8,
}

impl Mapper465 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper465 {
        let mut board = Mapper465 {
            pages: PageTable::new(cart),
            latch_addr: 0,
            latch_data: 0,
        };
        board.power_on(cart);
        board
    }

    /// Clears the latch and the page table.
    fn clear_state(&mut self) {
        self.pages.prg = [PrgPage::ZERO; 64];
        self.pages.chr = [ChrPage::ZERO; 8];
        self.latch_addr = 0;
        self.latch_data = 0;
    }

    /// `Mapper465_Init` / `Mapper465_Sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let addr = self.latch_addr;
        let data = self.latch_data;
        let prg = i32::from((addr >> 2) & 0x1F) | (i32::from(addr >> 5) & 0x20);
        if (addr & 0x200) != 0 {
            self.pages
                .set_prg16(0x8000, (prg & !7) | i32::from(data & 7));
            self.pages.set_prg16(0xC000, prg | 7);
        } else if (addr & 0x001) != 0 {
            self.pages.set_prg32(0x8000, prg >> 1);
        } else {
            self.pages.set_prg16(0x8000, prg);
            self.pages.set_prg16(0xC000, prg);
        }
        self.pages.set_chr8(0);
        self.pages
            .set_mirror_code(if (addr & 0x002) != 0 { 0 } else { 1 });
        self.pages.apply_mirror(cart);
    }
}

impl Mapper for Mapper465 {
    // `$6000-$7FFF` is read through the page table without a write handler.
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.clear_state();
        self.pages.mirror = cart.mirroring;
        self.pages.mirror_code = code_from_mirroring(cart.mirroring);
        self.pages.chr_writable = self.pages.chr_chip_ram;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.pages.chr_writable = self.pages.chr_chip_ram;
        self.latch_addr = 0;
        self.latch_data = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        self.pages.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        if (self.latch_addr & 0x200) != 0 {
            self.latch_data = val;
        } else {
            self.latch_addr = addr;
        }
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &PpuBusCtx) {
        self.pages.write_chr(cart, addr, val);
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
