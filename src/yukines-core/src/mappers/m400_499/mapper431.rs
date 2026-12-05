//! Mapper 431 — Realtek GN-91B (`431.c`).
//!
//! Split out of `mappers/nes2_w6b.rs`. `$8000-$BFFF` writes latch the 8-bank
//! base (`reg[1]`), `$C000-$FFFF` writes the low three bits of the `$8000`
//! window (`reg[0]`); `$C000` always ends on the last bank of the base and
//! `$6000-$7FFF` floats (open bus). CHR is a fixed 8 KiB.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{code_from_mirroring, ChrPage, PageTable, PrgPage};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 431.
pub struct Mapper431 {
    pages: PageTable,
    /// `reg[0]` (low bits of the `$8000` window, written at `$C000-$FFFF`) and
    /// `reg[1]` (8-bank base, written at `$8000-$BFFF`).
    reg: [u8; 2],
}

impl Mapper431 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper431 {
        let mut board = Mapper431 {
            pages: PageTable::new(cart),
            reg: [0; 2],
        };
        board.power_on(cart);
        board
    }

    /// Clears the register file and the page table.
    fn clear_state(&mut self) {
        self.pages.prg = [PrgPage::ZERO; 64];
        self.pages.chr = [ChrPage::ZERO; 8];
        self.reg = [0; 2];
    }

    /// `Mapper431_Init` / `Sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let base = i32::from((self.reg[1] >> 2) & !7u8);
        self.pages
            .set_prg16(0x8000, base | i32::from(self.reg[0] & 7));
        self.pages.set_prg16(0xC000, base | 7);
        self.pages.set_chr8(0);
        self.pages.set_mirror_code((self.reg[1] & 1) ^ 1);
        self.pages.apply_mirror(cart);
    }
}

impl Mapper for Mapper431 {
    // `$6000-$7FFF` is open bus.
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

    // `431.c` registers no `info->Reset`: every register survives.
    fn reset(&mut self, _cart: &mut CartData) {
        self.pages.chr_writable = self.pages.chr_chip_ram;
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

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        if addr < 0xC000 {
            self.reg[1] = val;
        } else {
            self.reg[0] = val;
        }
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &PpuBusCtx) {
        self.pages.write_chr(cart, addr, val);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_bytes(&self.reg);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        r.read_into(&mut self.reg)?;
        Ok(())
    }
}
