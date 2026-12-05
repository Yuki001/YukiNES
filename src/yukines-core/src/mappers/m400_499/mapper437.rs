//! Mapper 437 — NTDEC TH2348 (`437.c`).
//!
//! Split out of `mappers/nes2_w6b.rs`. The bank lives in `reg[0]`: the low
//! three bits come from `$8000-$FFFF` writes masked with `PRG[addr]`, the
//! upper bits from `$5000-$5FFF` writes; `$C000` mirrors the latch with the
//! low bits forced to `7` and bit 6 selects the mirroring.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{code_from_mirroring, ChrPage, PageTable, PrgPage};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 437.
pub struct Mapper437 {
    pages: PageTable,
    /// `reg[0]`: PRG bank (bits 0-2 from `$8000`, bits 3+ from `$5000`) and
    /// the mirroring bit 6.
    reg: u8,
}

impl Mapper437 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper437 {
        let mut board = Mapper437 {
            pages: PageTable::new(cart),
            reg: 0,
        };
        board.power_on(cart);
        board
    }

    /// Clears the register and the page table.
    fn clear_state(&mut self) {
        self.pages.prg = [PrgPage::ZERO; 64];
        self.pages.chr = [ChrPage::ZERO; 8];
        self.reg = 0;
    }

    /// `Mapper437_Init` / `Mapper437_Sync`.
    fn sync(&mut self, cart: &mut CartData) {
        self.pages.set_prg16(0x8000, i32::from(self.reg));
        self.pages.set_prg16(0xC000, i32::from(self.reg | 7));
        self.pages.set_chr8(0);
        self.pages.set_mirror_code(((self.reg >> 6) & 1) ^ 1);
        self.pages.apply_mirror(cart);
    }
}

impl Mapper for Mapper437 {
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
        self.reg = 0;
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
        if addr < 0x8000 {
            return;
        }
        let prg = self.pages.read_prg(cart, addr);
        self.reg = (self.reg & !7) | (val & prg & 7);
        self.sync(cart);
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        if (0x5000..0x6000).contains(&addr) {
            self.reg = (self.reg & 7) | (val << 3);
            self.sync(cart);
        }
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
        w.write_u8(self.reg);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        self.reg = r.read_u8()?;
        Ok(())
    }
}
