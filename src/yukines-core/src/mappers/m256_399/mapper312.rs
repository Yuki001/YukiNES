//! Mapper 312 — Kaiser KS7013B (`KS7013.c`).
//!
//! Split out of `mappers/nes2_w6a.rs`; the single PRG register written at
//! `$6000-$7FFF`, the fixed last bank at `$C000`, the inverted mirroring
//! register at `$8000-$FFFF` and the save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 312.
pub struct Mapper312 {
    pages: PageTable,
    /// `reg[0]`: the 16 KiB PRG bank at `$8000`.
    reg: u8,
    /// `mirr`: `D0` of the high write inverted.
    mirr: u8,
}

impl Mapper312 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper312 {
        let mut pages = PageTable::new(cart);
        // Reads past the padded CHR tail stay `$FF`; the reference read path
        // never wraps inside a smaller CHR RAM chip.
        pages.chr_chip_ram = false;
        Mapper312 {
            pages,
            reg: 0,
            mirr: 0,
        }
    }

    /// `setchr8r(0, V)`; writes stay gated by the CHR chip type.
    fn map_chr8(&mut self, bank: i32) {
        self.pages.set_chr_with_writable(0, bank, 8192, true);
        self.pages.chr_writable = self.pages.chr_units == 0;
    }

    /// `KS7013.c`'s `Sync()`.
    fn sync(&mut self, cart: &mut CartData) {
        self.pages.set_prg16(0x8000, i32::from(self.reg));
        self.pages.set_prg16(0xC000, !0);
        self.map_chr8(0);
        self.pages.set_mirror_code(self.mirr);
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

impl Mapper for Mapper312 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.reg = 0;
        self.mirr = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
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

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            return;
        }
        if addr < 0x8000 {
            self.cpu_write_wram(cart, addr, value, ctx);
            return;
        }
        self.mirr = (value & 1) ^ 1;
        self.sync(cart);
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, _addr: u16, value: u8, _ctx: &CpuBusCtx) {
        // `$6000-$7FFF` writes the PRG register.
        self.reg = value;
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
        w.write_u8(self.reg);
        w.write_u8(self.mirr);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        self.reg = r.read_u8()?;
        self.mirr = r.read_u8()?;
        Ok(())
    }
}
