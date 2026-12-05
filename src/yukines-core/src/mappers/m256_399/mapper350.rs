//! Mapper 350 — BMC 891227 (`bmcgamecard.c`).
//!
//! Split out of `mappers/nes2_w6a.rs`; this Game Card variant shares the mapper
//! 337 driver but reads `D5-D6` as the PRG mode, `D7` as the mirroring bit and
//! enables the extra 32-bank outer base only in mode 3 (`D6`), where `D5`
//! selects it. The always-visible PRG bank 1 at `$6000-$7FFF` and the
//! save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 350.
pub struct Mapper350 {
    pages: PageTable,
    /// `latche`: `D7` mirroring, `D6-D5` PRG mode, `D4-D0` inner bank.
    latche: u8,
}

impl Mapper350 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper350 {
        let mut pages = PageTable::new(cart);
        // Reads past the padded CHR tail stay `$FF`; the reference read path
        // never wraps inside a smaller CHR RAM chip.
        pages.chr_chip_ram = false;
        Mapper350 { pages, latche: 0 }
    }

    /// `setchr8r(0, V)`; writes stay gated by the CHR chip type.
    fn map_chr8(&mut self, bank: i32) {
        self.pages.set_chr_with_writable(0, bank, 8192, true);
        self.pages.chr_writable = self.pages.chr_units == 0;
    }

    /// `bmcgamecard.c`'s `Sync()` with the 891227 bit assignment.
    fn sync(&mut self, cart: &mut CartData) {
        let mirroring = (self.latche >> 7) & 1;
        let mode = (self.latche >> 5) & 0x03;
        let base = if (self.latche & 0x40) != 0 {
            self.latche & 0x20
        } else {
            0
        };
        self.map_chr8(0);
        self.pages.set_prg8(0x6000, 1);
        self.pages
            .set_prg16(0x8000, i32::from(base | (self.latche & 0x1F)));
        let low = if (mode & 2) != 0 { 0x07 } else { mode & 1 };
        self.pages
            .set_prg16(0xC000, i32::from(base | ((self.latche & 0x1F) | low)));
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

impl Mapper for Mapper350 {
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
