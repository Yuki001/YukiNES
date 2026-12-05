//! Mapper 337 — BMC CTC-12IN1 (`bmcgamecard.c`).
//!
//! Split out of `mappers/nes2_w6a.rs`; the two high write regions that own
//! separate halves of the latch, the four PRG layouts, the always-visible PRG
//! bank 1 at `$6000-$7FFF`, the `D5` mirroring bit and the save-state round-trip
//! are unchanged. Mapper 350 uses the same driver with a different bit
//! assignment and lives in `mapper350.rs`.

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 337.
pub struct Mapper337 {
    pages: PageTable,
    /// `latche`: `D7-D3` outer/PRG-mode/mirroring, `D2-D0` inner bank.
    latche: u8,
}

impl Mapper337 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper337 {
        let mut pages = PageTable::new(cart);
        // Reads past the padded CHR tail stay `$FF`; the reference read path
        // never wraps inside a smaller CHR RAM chip.
        pages.chr_chip_ram = false;
        Mapper337 { pages, latche: 0 }
    }

    /// `setchr8r(0, V)`; writes stay gated by the CHR chip type.
    fn map_chr8(&mut self, bank: i32) {
        self.pages.set_chr_with_writable(0, bank, 8192, true);
        self.pages.chr_writable = self.pages.chr_units == 0;
    }

    /// `bmcgamecard.c`'s `Sync()`.
    fn sync(&mut self, cart: &mut CartData) {
        let mirroring = (self.latche >> 5) & 1;
        let mode = (self.latche >> 6) & 0x03;
        self.map_chr8(0);
        self.pages.set_prg8(0x6000, 1);
        self.pages.set_prg16(0x8000, i32::from(self.latche & 0x1F));
        let low = if (mode & 2) != 0 { 0x07 } else { mode & 1 };
        self.pages
            .set_prg16(0xC000, i32::from((self.latche & 0x1F) | low));
        self.pages.set_mirror_code(mirroring ^ 1);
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

impl Mapper for Mapper337 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.latche = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.latche = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        // `$6000-$7FFF` reads the page table (`CartBR`).
        self.pages.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        if addr < 0xC000 {
            self.latche = (self.latche & 7) | (value & !7);
        } else {
            self.latche = (self.latche & !7) | (value & 7);
        }
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.store_chr(cart, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_u8(self.latche);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        self.latche = r.read_u8()?;
        Ok(())
    }
}
