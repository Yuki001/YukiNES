//! Mapper 319 — HP898F (`319.c`).
//!
//! Split out of `mappers/nes2_w6a.rs`; the two registers (`$6000-$7FFF` by
//! `A2`, `$8000-$FFFF` into a latch), the shipped-outer latch that replaces the
//! CHR bank bit, the solder-pad readback with its `$40` reset flip, the
//! `$6000-$7FFF` ROM window policy, the NROM/UNROM layouts and the save-state
//! round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 319.
pub struct Mapper319 {
    pages: PageTable,
    reg: [u8; 2],
    /// `latch`: written at `$8000-$FFFF`, supplies the inner CHR bit.
    latch: u8,
    /// Solder pad read back at `$5000-$5FFF` (`D6` flips on reset).
    pad: u8,
}

impl Mapper319 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper319 {
        let mut pages = PageTable::new(cart);
        // Reads past the padded CHR tail stay `$FF`; the reference read path
        // never wraps inside a smaller CHR RAM chip.
        pages.chr_chip_ram = false;
        Mapper319 {
            pages,
            reg: [0; 2],
            latch: 0,
            pad: 0,
        }
    }

    /// `setchr8r(0, V)`; writes stay gated by the CHR chip type.
    fn map_chr8(&mut self, bank: i32) {
        self.pages.set_chr_with_writable(0, bank, 8192, true);
        self.pages.chr_writable = self.pages.chr_units == 0;
    }

    /// `319.c`'s `M319Sync()`.
    fn sync(&mut self, cart: &mut CartData) {
        if (self.reg[1] & 0x40) != 0 {
            self.pages
                .set_prg32(0x8000, i32::from((self.reg[1] >> 3) & 3));
        } else {
            let bank = i32::from(((self.reg[1] >> 2) & 6) | ((self.reg[1] >> 5) & 1));
            self.pages.set_prg16(0x8000, bank);
            self.pages.set_prg16(0xC000, bank);
        }
        let reg0 = u32::from(self.reg[0]);
        let inner = (reg0 << 2) & 4;
        let chr = (reg0 >> 4) & !inner | (u32::from(self.latch) << 2) & inner;
        self.map_chr8(chr as i32);
        self.pages.set_mirror_code(self.reg[1] >> 7);
        self.pages.apply_mirror(cart);
    }

    /// `$5000-$5FFF` read: the solder pad.
    fn read_exp(&self, addr: u16, open_bus: u8) -> u8 {
        if (0x5000..0x6000).contains(&addr) {
            self.pad
        } else {
            open_bus
        }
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

impl Mapper for Mapper319 {
    fn has_exp_reads(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.reg = [0; 2];
        self.latch = 0;
        self.pad = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg[0] = 0;
        self.reg[1] = 0;
        self.latch = 0;
        self.pad ^= 0x40;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.read_exp(addr, ctx.open_bus);
        }
        // `$6000-$7FFF` reads the page table (`CartBR`), holes included.
        self.pages.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.read_exp(addr, ctx.open_bus);
        }
        self.pages.read_prg(cart, addr)
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_exp(addr, ctx.open_bus)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            return;
        }
        if addr < 0x8000 {
            self.cpu_write_wram(cart, addr, value, ctx);
            return;
        }
        self.latch = value;
        self.sync(cart);
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        // `$6000-$7FFF`: `A2` selects the register.
        self.reg[usize::from((addr >> 2) & 1)] = value;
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
        w.write_bytes(&self.reg);
        w.write_u8(self.latch);
        w.write_u8(self.pad);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        r.read_into(&mut self.reg)?;
        self.latch = r.read_u8()?;
        self.pad = r.read_u8()?;
        Ok(())
    }
}
