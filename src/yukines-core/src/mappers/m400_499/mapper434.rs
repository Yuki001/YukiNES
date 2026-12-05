//! Mapper 434 — S-009 (`434.c`).
//!
//! Split out of `mappers/nes2_w6b.rs`. `$6000-$7FFF` writes latch the high
//! bank bits (`latch = (latch & 7) | (DD << 3)`), `$8000-$FFFF` writes the low
//! three bits from `DD & PRG[addr]`; the latch's bit 8 selects the mirroring
//! and `$C000` mirrors the latch with the low bits forced to `7`.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{code_from_mirroring, ChrPage, PageTable, PrgPage};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 434.
pub struct Mapper434 {
    pages: PageTable,
    /// `latch`: 8 bank bits plus the mirroring bit.
    latch: u16,
}

impl Mapper434 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper434 {
        let mut board = Mapper434 {
            pages: PageTable::new(cart),
            latch: 0,
        };
        board.power_on(cart);
        board
    }

    /// Clears the latch and the page table.
    fn clear_state(&mut self) {
        self.pages.prg = [PrgPage::ZERO; 64];
        self.pages.chr = [ChrPage::ZERO; 8];
        self.latch = 0;
    }

    /// `Mapper434_Init` / `Mapper434_Sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let latch = self.latch;
        self.pages.set_prg16(0x8000, i32::from(latch));
        self.pages.set_prg16(0xC000, i32::from(latch | 7));
        self.pages.set_chr8(0);
        self.pages.set_mirror_code(((latch >> 8) & 1) as u8);
        self.pages.apply_mirror(cart);
    }
}

impl Mapper for Mapper434 {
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

    fn reset(&mut self, cart: &mut CartData) {
        self.pages.chr_writable = self.pages.chr_chip_ram;
        self.latch = 0;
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

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            return;
        }
        if addr < 0x8000 {
            self.latch = (self.latch & 7) | (u16::from(val) << 3);
            self.sync(cart);
            return;
        }
        let prg = self.pages.read_prg(cart, addr);
        self.latch = (self.latch & !7) | u16::from(val & prg & 7);
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, _addr: u16, val: u8, _ctx: &CpuBusCtx) {
        self.latch = (self.latch & 7) | (u16::from(val) << 3);
        self.sync(cart);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &PpuBusCtx) {
        self.pages.write_chr(cart, addr, val);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_u16(self.latch);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        self.latch = r.read_u16()?;
        Ok(())
    }
}
