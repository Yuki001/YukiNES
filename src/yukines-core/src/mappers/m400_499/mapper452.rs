//! Mapper 452 — DS-9-27 (`452.c`).
//!
//! Split out of `mappers/nes2_w6b.rs`. The board overlays its WRAM into a
//! selectable `$8000`/`$A000`/`$C000`/`$E000` window, so write handling
//! follows the page table: a write inside the overlay lands in work RAM,
//! everything else latches `(addr, data)` and re-syncs. Sub-mapper 1 is the
//! `$A000`/`$C000`/`$D000`/`$E000`-keyed variant.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{
    code_from_mirroring, ChrPage, PageTable, PrgPage, PrgSrc,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 452.
pub struct Mapper452 {
    pages: PageTable,
    /// `latch.addr`.
    latch_addr: u16,
    /// `latch.data`.
    latch_data: u16,
    /// NES 2.0 sub-mapper (`1` selects the 4 KiB-keyed variant).
    submapper: u8,
}

impl Mapper452 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper452 {
        let mut board = Mapper452 {
            pages: PageTable::new(cart),
            latch_addr: 0,
            latch_data: 0,
            submapper: cart.submapper,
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

    /// `Mapper452_Init` / `Mapper452_Sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let latch0 = self.latch_addr;
        let latch1 = self.latch_data as u8;
        if self.submapper == 1 {
            match latch0 & 0xF000 {
                0xA000 => {
                    self.pages.set_prg16(0x8000, i32::from(latch0 >> 1));
                    self.pages.set_prg8(0xC000, 0);
                    self.pages
                        .set_prg_ram(((latch0 << 4) & 0x6000) | 0x8000, 0, 8192);
                }
                0xC000 => {
                    self.pages.set_prg16(0x8000, i32::from(latch0 >> 1));
                    self.pages.set_prg16(0xC000, i32::from((latch0 >> 1) | 1));
                    self.pages
                        .set_prg_ram(((latch0 << 4) & 0x6000) | 0x8000, 0, 8192);
                }
                0xD000 => {
                    for at in [0x8000u16, 0xA000, 0xC000, 0xE000] {
                        self.pages.set_prg8(at, i32::from(latch0));
                    }
                    let base = ((latch0 << 4) & 0x2000) | 0x8000;
                    self.pages.set_prg_ram(base, 0, 8192);
                    self.pages.set_prg_ram(base | 0x4000, 0, 8192);
                }
                0xE000 => {
                    self.pages.set_prg16(0x8000, i32::from(latch0 >> 1));
                    let high = if (latch0 & 0x100) != 0 {
                        i32::from((latch0 >> 1) | 7)
                    } else {
                        0
                    };
                    self.pages.set_prg16(0xC000, high);
                    self.pages
                        .set_prg_ram(((latch0 << 4) & 0x6000) | 0x8000, 0, 8192);
                }
                _ => {
                    self.pages.set_prg16(0x8000, i32::from(latch0 >> 1));
                    self.pages.set_prg16(0xC000, 0);
                }
            }
            self.pages.set_chr8(0);
            self.pages
                .set_mirror_code(if (latch0 & 0x800) != 0 { 0 } else { 1 });
        } else {
            let wram_bank = ((latch1 >> 3) & 6) | 8;
            if (latch1 & 2) != 0 {
                let bank = i32::from(latch0 >> 1);
                for at in [0x8000u16, 0xA000, 0xC000, 0xE000] {
                    self.pages.set_prg8(at, bank);
                }
                let at = u16::from(wram_bank ^ 4) << 12;
                self.pages.set_prg_ram(at, 0, 8192);
            } else if (latch1 & 8) != 0 {
                let base = (latch0 >> 1) & !1;
                self.pages.set_prg8(0x8000, i32::from(base));
                self.pages.set_prg8(0xA000, i32::from(base | 1));
                self.pages.set_prg8(0xC000, i32::from(base | 2));
                let mut high = base | 3 | u16::from(latch1 & 4);
                if (latch1 & 0x04) != 0 && (latch1 & 0x40) != 0 {
                    high |= 8;
                }
                self.pages.set_prg8(0xE000, i32::from(high));
            } else {
                self.pages.set_prg16(0x8000, i32::from(latch0 >> 2));
                self.pages.set_prg16(0xC000, 0);
            }
            let at = u16::from(wram_bank) << 12;
            self.pages.set_prg_ram(at, 0, 8192);
            self.pages.set_chr8(0);
            self.pages.set_mirror_code((latch1 & 1) ^ 1);
        }
        self.pages.apply_mirror(cart);
    }

    /// `Mapper452_WriteLatch` unless the WRAM overlay owns the page.
    fn write_latch(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if self.pages.prg[usize::from(addr >> 10) & 0x3F].src == PrgSrc::Wram {
            self.pages.write_prg_wram(cart, addr, value);
        } else {
            self.latch_addr = addr;
            self.latch_data = u16::from(value);
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper452 {
    // `$6000-$7FFF` is read through the page table, but the board installs no
    // write handler there.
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
        if addr < 0x6000 {
            return;
        }
        self.write_latch(cart, addr, val);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        self.write_latch(cart, addr, val);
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
        w.write_u16(self.latch_data);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        self.latch_addr = r.read_u16()?;
        self.latch_data = r.read_u16()?;
        Ok(())
    }
}
