//! Mapper 332 — WS / Super 40-in-1 (`super40in1.c`).
//!
//! Split out of `mappers/nes2_w6a.rs`; the `$6000-$7FFF` register pair with its
//! `preg` bit-5 write lock, the CNROM latch, the DIP-controlled read blocker,
//! the three-step reset that walks the DIP selector and the save-state
//! round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 332.
pub struct Mapper332 {
    pages: PageTable,
    preg: u8,
    creg: u8,
    /// CNROM-style latch written at `$8000-$FFFF`.
    latch: u8,
    /// Solder-pad selector (`0..3`) advanced by the reset button.
    pad_dip: u8,
}

impl Mapper332 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper332 {
        let mut pages = PageTable::new(cart);
        // Reads past the padded CHR tail stay `$FF`; the reference read path
        // never wraps inside a smaller CHR RAM chip.
        pages.chr_chip_ram = false;
        Mapper332 {
            pages,
            preg: 0,
            creg: 0,
            latch: 0,
            pad_dip: 0,
        }
    }

    /// `setchr8r(0, V)`; writes stay gated by the CHR chip type.
    fn map_chr8(&mut self, bank: i32) {
        self.pages.set_chr_with_writable(0, bank, 8192, true);
        self.pages.chr_writable = self.pages.chr_units == 0;
    }

    /// `super40in1.c`'s `Sync()`.
    fn sync(&mut self, cart: &mut CartData) {
        let prg = (self.preg & 7) | ((self.preg >> 3) & 0x08);
        let chr = (self.creg & 7) | ((self.preg >> 3) & 0x08);
        let mask = if (self.creg & 0x10) != 0 {
            0
        } else if (self.creg & 0x20) != 0 {
            1
        } else {
            3
        };
        if (self.preg & 8) != 0 {
            self.pages.set_prg16(0x8000, i32::from(prg));
            self.pages.set_prg16(0xC000, i32::from(prg));
        } else {
            self.pages.set_prg32(0x8000, i32::from(prg) >> 1);
        }
        self.map_chr8(i32::from((chr & !mask) | (self.latch & mask)));
        self.pages.set_mirror_code(((self.preg >> 4) & 1) ^ 1);
        self.pages.apply_mirror(cart);
    }

    /// True when the DIP selector hides the PRG window.
    fn blocked(&self) -> bool {
        ((self.creg >> 6) & self.pad_dip & 3) != 0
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

impl Mapper for Mapper332 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pad_dip = 0;
        self.preg = 0;
        self.creg = 0;
        self.latch = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        // Each press walks the solder-pad selector, wrapping at three.
        self.pad_dip = self.pad_dip.wrapping_add(1);
        if self.pad_dip == 3 {
            self.pad_dip = 0;
        }
        self.preg = 0;
        self.creg = 0;
        self.latch = 0;
        self.sync(cart);
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.pad_dip = value;
        self.sync(cart);
        true
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return ctx.open_bus;
        }
        if self.blocked() {
            ctx.open_bus
        } else {
            self.pages.read_prg(cart, addr)
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return ctx.open_bus;
        }
        if self.blocked() {
            ctx.open_bus
        } else {
            self.pages.read_prg(cart, addr)
        }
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
        // `preg` bit 5 latches the register pair.
        if (self.preg & 0x20) == 0 {
            if (addr & 1) == 0 {
                self.preg = value;
            } else {
                self.creg = value;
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
        w.write_u8(self.preg);
        w.write_u8(self.creg);
        w.write_u8(self.latch);
        w.write_u8(self.pad_dip);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        self.preg = r.read_u8()?;
        self.creg = r.read_u8()?;
        self.latch = r.read_u8()?;
        self.pad_dip = r.read_u8()?;
        Ok(())
    }
}
