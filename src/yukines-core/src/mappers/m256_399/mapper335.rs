//! Mapper 335 — BMC CTC-09 (`bmcctc09.c`).
//!
//! Split out of `mappers/nes2_w6a.rs`; the `$8000-$BFFF`/`$C000-$FFFF` register
//! split, the two NROM/UNROM layouts, the `reg[0]` bit-6 write lock, the
//! mirroring bit and the save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 335.
pub struct Mapper335 {
    pages: PageTable,
    /// `reg[0]` (PRG/mirroring/lock) and `reg[1]` (CHR bank).
    reg: [u8; 2],
}

impl Mapper335 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper335 {
        let mut pages = PageTable::new(cart);
        // Reads past the padded CHR tail stay `$FF`; the reference read path
        // never wraps inside a smaller CHR RAM chip.
        pages.chr_chip_ram = false;
        Mapper335 { pages, reg: [0; 2] }
    }

    /// `setchr8r(0, V)`; writes stay gated by the CHR chip type.
    fn map_chr8(&mut self, bank: i32) {
        self.pages.set_chr_with_writable(0, bank, 8192, true);
        self.pages.chr_writable = self.pages.chr_units == 0;
    }

    /// `bmcctc09.c`'s `Sync()`.
    fn sync(&mut self, cart: &mut CartData) {
        if (self.reg[0] & 0x10) != 0 {
            let bank = i32::from(((self.reg[0] & 0x07) << 1) | ((self.reg[0] >> 3) & 1));
            self.pages.set_prg16(0x8000, bank);
            self.pages.set_prg16(0xC000, bank);
        } else {
            self.pages.set_prg32(0x8000, i32::from(self.reg[0] & 0x07));
        }
        self.map_chr8(i32::from(self.reg[1] & 0x0F));
        self.pages.set_mirror_code(((self.reg[0] >> 5) & 1) ^ 1);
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

impl Mapper for Mapper335 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.reg = [0; 2];
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg[0] = 0;
        self.reg[1] = 0;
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
        // `reg[0]` bit 6 freezes the register pair.
        if (self.reg[0] & 0x40) == 0 {
            if addr < 0xC000 {
                self.reg[1] = value;
            } else {
                self.reg[0] = value;
            }
            self.sync(cart);
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.store_chr(cart, addr, value);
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
