//! Mapper 433 — NC-20MB (`433.c`).
//!
//! Split out of `mappers/nes2_w6b.rs`. One `$8000-$FFFF` write register
//! selects the PRG mode (bit 5), the PRG bank and the mirroring (bit 6);
//! `$6000-$7FFF` floats (open bus) and CHR is a fixed 8 KiB.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{code_from_mirroring, ChrPage, PageTable, PrgPage};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 433.
pub struct Mapper433 {
    pages: PageTable,
    /// `reg[0]`: PRG mode (bit 5), bank (bits 0-4), mirroring (bit 6).
    reg: u8,
}

impl Mapper433 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper433 {
        let mut board = Mapper433 {
            pages: PageTable::new(cart),
            reg: 0,
        };
        board.power_on(cart);
        board
    }

    /// Clears the register and the page table (`433.c` powers both to zero).
    fn clear_state(&mut self) {
        self.pages.prg = [PrgPage::ZERO; 64];
        self.pages.chr = [ChrPage::ZERO; 8];
        self.reg = 0;
    }

    /// `Mapper433_Init` / `Sync`.
    fn sync(&mut self, cart: &mut CartData) {
        if (self.reg & 0x20) == 0 {
            self.pages
                .set_prg32(0x8000, i32::from((self.reg & 0x1F) >> 1));
        } else {
            self.pages.set_prg16(0x8000, i32::from(self.reg & 0x1F));
            self.pages.set_prg16(0xC000, i32::from(self.reg & 0x1F));
        }
        self.pages.set_mirror_code(((self.reg >> 6) & 1) ^ 1);
        self.pages.set_chr8(0);
        self.pages.apply_mirror(cart);
    }
}

impl Mapper for Mapper433 {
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
        if addr >= 0x8000 {
            self.reg = val;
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
