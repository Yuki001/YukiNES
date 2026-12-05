//! Mapper 314 — BMC 64-in-1 no-repeat (`bmc64in1nr.c`).
//!
//! Split out of `mappers/nes2_w6a.rs`; the four registers (three at
//! `$5000-$5FFF` for CHR-RAM boards, one at `$8000-$FFFF`), the solder-pad
//! readback, the reset that advances the pad, the CNROM/NROM/UNROM layouts and
//! the save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 314.
pub struct Mapper314 {
    pages: PageTable,
    reg: [u8; 4],
    /// Solder pad read back at `$5000-$5FFF` and advanced by the reset button.
    pad: u8,
}

impl Mapper314 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper314 {
        let mut pages = PageTable::new(cart);
        // Reads past the padded CHR tail stay `$FF`; the reference read path
        // never wraps inside a smaller CHR RAM chip.
        pages.chr_chip_ram = false;
        Mapper314 {
            pages,
            reg: [0; 4],
            pad: 0,
        }
    }

    /// `setchr8r(0, V)`; writes stay gated by the CHR chip type.
    fn map_chr8(&mut self, bank: i32) {
        self.pages.set_chr_with_writable(0, bank, 8192, true);
        self.pages.chr_writable = self.pages.chr_units == 0;
    }

    /// `bmc64in1nr.c`'s `Sync()`.
    fn sync(&mut self, cart: &mut CartData) {
        let prg = (u32::from(self.reg[0]) << 7) & 0x80
            | (u32::from(self.reg[1]) << 1) & 0x7E
            | (u32::from(self.reg[1]) >> 6) & 0x01;
        if (self.reg[0] & 0x80) != 0 {
            if (self.reg[1] & 0x80) != 0 {
                self.pages.set_prg32(0x8000, (prg >> 1) as i32);
            } else {
                self.pages.set_prg16(0x8000, prg as i32);
                self.pages.set_prg16(0xC000, prg as i32);
            }
        } else {
            self.pages
                .set_prg16(0x8000, ((prg & !7) | u32::from(self.reg[3]) & 7) as i32);
            self.pages.set_prg16(0xC000, (prg | 7) as i32);
        }
        self.pages
            .set_mirror_code(if (self.reg[0] & 0x20) != 0 { 0 } else { 1 });
        self.map_chr8((i32::from(self.reg[2]) << 2) | (i32::from(self.reg[0]) >> 1) & 3);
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

impl Mapper for Mapper314 {
    fn has_exp_reads(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pad = 0;
        self.reg[0] = 0x80;
        self.reg[1] = 0x43;
        self.reg[2] = 0;
        self.reg[3] = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg[0] = 0x80;
        self.reg[1] = 0x43;
        self.reg[2] = 0;
        self.reg[3] = 0;
        self.pad = self.pad.wrapping_add(1);
        self.sync(cart);
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.pad = value;
        self.sync(cart);
        true
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.read_exp(addr, ctx.open_bus);
        }
        if addr < 0x8000 {
            // `$6000-$7FFF` is not decoded and floats.
            return ctx.open_bus;
        }
        self.pages.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.read_exp(addr, ctx.open_bus);
        }
        if addr < 0x8000 {
            return ctx.open_bus;
        }
        self.pages.read_prg(cart, addr)
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_exp(addr, ctx.open_bus)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            self.cpu_write_exp(cart, addr, value, ctx);
            return;
        }
        if addr < 0x8000 {
            return;
        }
        self.reg[3] = value;
        self.sync(cart);
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (0x5000..0x6000).contains(&addr) {
            // Only two registers exist on CHR-RAM boards.
            let mask = if self.pages.chr_units > 0 { 3u16 } else { 1 };
            self.reg[usize::from(addr & mask)] = value;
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
        self.pad = r.read_u8()?;
        Ok(())
    }
}
