//! Mapper 324 — FARID UNROM 8-in-1 (`faridunrom.c`).
//!
//! Split out of `mappers/nes2_w6a.rs`; the bus-conflict AND against the ROM
//! byte, the edge-triggered outer-bit lock, the partial `$78`-masked reset, the
//! NROM/UNROM layouts and the save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 324.
pub struct Mapper324 {
    pages: PageTable,
    /// `latch`: `D7-D4` outer bank, `D3` lock edge, `D2-D0` inner bank.
    latch: u8,
}

impl Mapper324 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper324 {
        let mut pages = PageTable::new(cart);
        // Reads past the padded CHR tail stay `$FF`; the reference read path
        // never wraps inside a smaller CHR RAM chip.
        pages.chr_chip_ram = false;
        Mapper324 { pages, latch: 0 }
    }

    /// `setchr8r(0, V)`; writes stay gated by the CHR chip type.
    fn map_chr8(&mut self, bank: i32) {
        self.pages.set_chr_with_writable(0, bank, 8192, true);
        self.pages.chr_writable = self.pages.chr_units == 0;
    }

    /// `faridunrom.c`'s `Sync()`.
    fn sync(&mut self, cart: &mut CartData) {
        self.map_chr8(0);
        self.pages.set_prg16(
            0x8000,
            i32::from(((self.latch & 0x70) >> 1) | (self.latch & 0x07)),
        );
        self.pages
            .set_prg16(0xC000, i32::from(((self.latch & 0x70) >> 1) | 0x07));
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

impl Mapper for Mapper324 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.latch = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        // The reset handler only clears the outer bank bits.
        self.latch &= !0x78;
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
        // Bus conflict: the data byte is ANDed with the ROM byte the CPU sees.
        let value = value & self.pages.read_prg(cart, addr);
        if (value & 0x80) != 0 && (self.latch & 0x80) == 0 && (self.latch & 0x08) == 0 {
            self.latch = (self.latch & 0x87) | (value & 0x78);
        }
        self.latch = (self.latch & 0x78) | (value & 0x87);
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
        w.write_u8(self.latch);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        self.latch = r.read_u8()?;
        Ok(())
    }
}
