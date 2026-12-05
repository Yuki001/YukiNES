//! Mapper 320 — BMC 830425C-4391T (`bmc830425C4391t.c`).
//!
//! Split out of `mappers/nes2_w6a.rs`; the exact `$F0E0` outer-bank page
//! selector, the two inner masks, the mirroring bit taken from the outer bank
//! and the save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 320.
pub struct Mapper320 {
    pages: PageTable,
    outer_bank: u8,
    inner_bank: u8,
    bank_size: u8,
}

impl Mapper320 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper320 {
        let mut pages = PageTable::new(cart);
        // Reads past the padded CHR tail stay `$FF`; the reference read path
        // never wraps inside a smaller CHR RAM chip.
        pages.chr_chip_ram = false;
        Mapper320 {
            pages,
            outer_bank: 0,
            inner_bank: 0,
            bank_size: 0x0F,
        }
    }

    /// `setchr8r(0, V)`; writes stay gated by the CHR chip type.
    fn map_chr8(&mut self, bank: i32) {
        self.pages.set_chr_with_writable(0, bank, 8192, true);
        self.pages.chr_writable = self.pages.chr_units == 0;
    }

    /// `bmc830425C4391t.c`'s `Sync()`.
    fn sync(&mut self, cart: &mut CartData) {
        let outer = u32::from(self.outer_bank) << 3;
        let size = u32::from(self.bank_size);
        self.pages
            .set_prg16(0x8000, (outer | (u32::from(self.inner_bank) & size)) as i32);
        self.pages.set_prg16(0xC000, (outer | size) as i32);
        self.map_chr8(0);
        self.pages
            .set_mirror_code(if (self.outer_bank & 0x08) != 0 { 0 } else { 1 });
        self.pages.apply_mirror(cart);
    }

    /// `PPUCHR` write; the chip drops writes past its own unpadded tail.
    fn store_chr(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let page = self.pages.chr[usize::from((addr >> 10) & 7)];
        if page.base + usize::from(addr & 0x3FF) >= cart.chr.len() {
            return;
        }
        self.pages.write_chr(cart, addr, value);
    }
}

impl Mapper for Mapper320 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.outer_bank = 0;
        self.inner_bank = 0;
        self.bank_size = 0x0F;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.inner_bank = 0;
        self.outer_bank = 0;
        self.bank_size = 0x0F;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return ctx.open_bus;
        }
        self.pages.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return ctx.open_bus;
        }
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        // The outer bank is selected by the address, not the data byte.
        if (addr & 0xFFE0) == 0xF0E0 {
            self.outer_bank = (addr & 0x0F) as u8;
            self.bank_size = if (addr & 0x10) != 0 { 0x07 } else { 0x0F };
        }
        self.inner_bank = value & 0x0F;
        self.sync(cart);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.store_chr(cart, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_u8(self.outer_bank);
        w.write_u8(self.inner_bank);
        w.write_u8(self.bank_size);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        self.outer_bank = r.read_u8()?;
        self.inner_bank = r.read_u8()?;
        self.bank_size = r.read_u8()?;
        Ok(())
    }
}
