//! Mapper 310 — Kaiser K-1053 (`310.c`).
//!
//! Split out of `mappers/nes2_w6a.rs`; the two data bytes written through the
//! `$8000-$FFFF` window, the four PRG layouts selected by the low address bits,
//! the CHR-RAM write gate, the fixed 32 KiB CHR registration and the
//! save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 310.
pub struct Mapper310 {
    pages: PageTable,
    /// `reg_data[0]` (bank/mirroring byte) and `reg_data[1]` (CHR bank).
    reg_data: [u8; 2],
    /// `reg_addr`: the low address byte latched by the `$4000`-flagged write.
    reg_addr: u8,
}

impl Mapper310 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper310 {
        let mut pages = PageTable::new(cart);
        // `Mapper310_Init` re-registers the main CHR chip with a fixed 32 KiB
        // size, so `setchr8` masks with four banks even for a smaller chip.
        pages.chr_size = 0x8000;
        // `SetupCartCHRMapping(0, CHRptr[0], 0x8000, ...)` re-registers the page
        // table, not the physical chip: reads past the padded tail stay `$FF`
        // instead of wrapping inside a smaller RAM chip.
        pages.chr_chip_ram = false;
        Mapper310 {
            pages,
            reg_data: [0; 2],
            reg_addr: 0,
        }
    }

    /// `K1053_sync()`.
    fn sync(&mut self, cart: &mut CartData) {
        let mut prg =
            i32::from(self.reg_data[0] & 0x3F) | ((i32::from(self.reg_addr) << 4) & !0x3F);
        let chr_writable;
        match self.reg_addr & 3 {
            0 => {
                self.pages.set_prg32(0x8000, prg >> 1);
                chr_writable = false;
            }
            1 => {
                self.pages.set_prg16(0x8000, prg);
                self.pages.set_prg16(0xC000, prg | 7);
                chr_writable = true;
            }
            2 => {
                prg = (prg << 1) | i32::from(self.reg_data[0] >> 7);
                self.pages.set_prg8(0x8000, prg);
                self.pages.set_prg8(0xA000, prg);
                self.pages.set_prg8(0xC000, prg);
                self.pages.set_prg8(0xE000, prg);
                chr_writable = true;
            }
            _ => {
                self.pages.set_prg16(0x8000, prg);
                self.pages.set_prg16(0xC000, prg);
                chr_writable = false;
            }
        }
        // `SetupCartCHRMapping(0, CHRptr[0], 0x8000, chr_writable)` plus
        // `setchr8(reg_data[1])`, which re-applies the same gate.
        self.pages.chr_writable = chr_writable;
        self.pages
            .set_chr_with_writable(0, i32::from(self.reg_data[1]), 8192, true);
        self.pages
            .set_mirror_code(if (self.reg_data[0] & 0x40) != 0 { 0 } else { 1 });
        self.pages.apply_mirror(cart);
    }

    /// `PPUCHR` write; the chip drops writes past its own unpadded tail (the
    /// forced 32 KiB registration can address bytes the cartridge lacks).
    fn store_chr(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let page = self.pages.chr[usize::from((addr >> 10) & 7)];
        if page.base + usize::from(addr & 0x3FF) >= cart.chr.len() {
            return;
        }
        self.pages.write_chr(cart, addr, value);
    }
}

impl Mapper for Mapper310 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.reg_data = [0; 2];
        self.reg_addr = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg_data = [0; 2];
        self.reg_addr = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            // No expansion handler and no `$6000-$7FFF` window: the bus floats.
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
        // The high bit of the address latches the low address byte, so a
        // `$4000`-flagged write also selects the new PRG mode.
        self.reg_data[usize::from((addr >> 14) & 1)] = value;
        if (addr & 0x4000) != 0 {
            self.reg_addr = (addr & 0xFF) as u8;
        }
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
        w.write_bytes(&self.reg_data);
        w.write_u8(self.reg_addr);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        r.read_into(&mut self.reg_data)?;
        self.reg_addr = r.read_u8()?;
        Ok(())
    }
}
