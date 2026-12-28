//! Mapper 326 — Contra / Gryzor bootleg (`326.c`).
//!
//! Split out of `mappers/nes2_w6a.rs`; the three PRG latches, the eight CHR
//! latches, the four independently routed nametables (`handles_nametables`),
//! the fixed last PRG bank and the save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 326.
pub struct Mapper326 {
    pages: PageTable,
    prg_latch: [u8; 3],
    chr_latch: [u8; 8],
}

impl Mapper326 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper326 {
        let mut pages = PageTable::new(cart);
        // Reads past the padded CHR tail stay `$FF`; the reference read path
        // never wraps inside a smaller CHR RAM chip.
        pages.chr_chip_ram = false;
        Mapper326 {
            pages,
            prg_latch: [0; 3],
            chr_latch: [0; 8],
        }
    }

    /// `setchr1r(0, A, V)`; writes stay gated by the CHR chip type.
    fn map_chr1(&mut self, at: u16, bank: i32) {
        self.pages.set_chr_with_writable(at, bank, 1024, true);
        self.pages.chr_writable = self.pages.chr_units == 0;
    }

    /// `326.c`'s `SyncPRG()`.
    fn sync_prg(&mut self) {
        self.pages.set_prg8(0x8000, i32::from(self.prg_latch[0]));
        self.pages.set_prg8(0xA000, i32::from(self.prg_latch[1]));
        self.pages.set_prg8(0xC000, i32::from(self.prg_latch[2]));
        self.pages.set_prg8(0xE000, !0);
    }

    /// `326.c`'s `Sync()` plus the CHR and nametable fix-ups.
    fn sync(&mut self, cart: &mut CartData) {
        self.sync_prg();
        for slot in 0..8u16 {
            let bank = i32::from(self.chr_latch[usize::from(slot)]);
            self.map_chr1(slot << 10, bank);
        }
        let pages = self.pages.nt_page;
        self.pages.set_mirror_pages(pages);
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

impl Mapper for Mapper326 {
    fn handles_nametables(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages.nt_ram.fill(0);
        self.prg_latch = [0; 3];
        self.chr_latch = [0; 8];
        self.pages.set_mirror_pages([0; 4]);
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            // No expansion handler and no `$6000-$7FFF` window.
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
        match addr & 0xE010 {
            0x8000 => {
                self.prg_latch[0] = value;
                self.sync_prg();
            }
            0xA000 => {
                self.prg_latch[1] = value;
                self.sync_prg();
            }
            0xC000 => {
                self.prg_latch[2] = value;
                self.sync_prg();
            }
            _ => {}
        }
        let a = addr & 0x801F;
        if (0x8010..=0x8017).contains(&a) {
            let slot = usize::from(a - 0x8010);
            self.chr_latch[slot] = value;
            self.map_chr1((slot as u16) << 10, i32::from(value));
        } else if (0x8018..=0x801B).contains(&a) {
            let page = usize::from(a - 0x8018);
            let mut pages = self.pages.nt_page;
            pages[page] = value & 1;
            self.pages.set_mirror_pages(pages);
            self.pages.apply_mirror(cart);
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.store_chr(cart, addr, value);
    }

    fn peek_nt(&self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_nt(addr)
    }

    fn write_nt(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        self.pages.write_nt(addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, true);
        w.write_bytes(&self.prg_latch);
        w.write_bytes(&self.chr_latch);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, true)?;
        r.read_into(&mut self.prg_latch)?;
        r.read_into(&mut self.chr_latch)?;
        Ok(())
    }
}
